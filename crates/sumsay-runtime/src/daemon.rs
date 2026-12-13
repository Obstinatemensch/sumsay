use std::{net::SocketAddr, path::Path};

use anyhow::{Context, Result};
use tokio::net::TcpListener;
use tracing::info;

use crate::{
    InstanceLock, McpGateway, RuntimeConfig, RuntimePaths, RuntimeToken, ToolExecutor, UiOrigin,
};

/// Prepared developer-only ownership of the one local SumSay runtime data
/// directory.
///
/// Construct this before opening SQLite. The held [`InstanceLock`] guarantees a
/// second process cannot reach the database or overwrite the token file.
#[derive(Debug)]
pub struct LoopbackRuntime {
    config: RuntimeConfig,
    token: RuntimeToken,
    _lock: InstanceLock,
}

impl LoopbackRuntime {
    /// Validates developer-loopback configuration, acquires the singleton
    /// lock, and loads/creates the local bearer token.
    pub fn prepare(config: RuntimeConfig) -> Result<Self> {
        config.validate()?;
        let lock = InstanceLock::acquire(&config.paths.lock_path)?;
        let token = RuntimeToken::load_or_create(&config.paths.token_path)?;
        Ok(Self {
            config,
            token,
            _lock: lock,
        })
    }

    #[must_use]
    pub fn paths(&self) -> &RuntimePaths {
        &self.config.paths
    }

    #[must_use]
    pub fn bind_addr(&self) -> SocketAddr {
        self.config.bind_addr
    }

    #[must_use]
    pub fn token_path(&self) -> &Path {
        &self.config.paths.token_path
    }

    /// Binds the developer-only local MCP HTTP server and serves it until
    /// Ctrl-C/SIGTERM.
    /// The runtime stays locked for the complete server lifetime.
    pub async fn serve<E>(self, executor: E) -> Result<()>
    where
        E: ToolExecutor,
    {
        let listener = TcpListener::bind(self.config.bind_addr)
            .await
            .with_context(|| format!("bind SumSay loopback endpoint {}", self.config.bind_addr))?;
        let actual_addr = listener
            .local_addr()
            .context("read SumSay listener address")?;
        let ui_origin = UiOrigin::from_socket_addr(actual_addr);
        let app = McpGateway::with_ui_origin(self.token, executor, ui_origin.clone()).router();

        info!(
            endpoint = %format!("http://{actual_addr}/mcp"),
            ui = %format!("{}/ui", ui_origin.as_str()),
            token_file = %self.config.paths.token_path.display(),
            "SumSay developer loopback runtime is ready"
        );
        axum::serve(listener, app)
            .with_graceful_shutdown(shutdown_signal())
            .await
            .context("serve SumSay MCP endpoint")
    }
}

async fn shutdown_signal() {
    // `ctrl_c` is available on Windows and Unix; platform service integration
    // can add SIGTERM handling without affecting the local protocol boundary.
    let _ = tokio::signal::ctrl_c().await;
}

#[cfg(test)]
mod tests {
    use std::net::SocketAddr;

    use super::*;
    use axum::Router;
    use serde_json::{Value, json};
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpStream,
        sync::oneshot,
        task::JoinHandle,
    };
    use sumsay_core::TYPED_VALUE_VERSION;
    use sumsay_state::StateStore;

    use crate::{MCP_PROTOCOL_VERSION, McpGateway, RuntimeToken, SumSayExecutor, UiOrigin};

    #[test]
    fn preparation_owns_lock_and_creates_token() {
        let directory = tempfile::tempdir().unwrap();
        let runtime = LoopbackRuntime::prepare(RuntimeConfig {
            paths: RuntimePaths::from_data_dir(directory.path()),
            bind_addr: "127.0.0.1:0".parse::<SocketAddr>().unwrap(),
        })
        .unwrap();
        assert!(runtime.token_path().exists());
        assert!(
            LoopbackRuntime::prepare(RuntimeConfig {
                paths: RuntimePaths::from_data_dir(directory.path()),
                bind_addr: "127.0.0.1:0".parse().unwrap(),
            })
            .is_err()
        );
    }

    #[tokio::test]
    async fn smoke_evaluates_over_http_and_survives_a_runtime_restart() {
        let directory = tempfile::tempdir().unwrap();
        let config = RuntimeConfig {
            paths: RuntimePaths::from_data_dir(directory.path()),
            bind_addr: "127.0.0.1:0".parse().unwrap(),
        };

        let (session_id, notebook_id) = {
            let runtime = LoopbackRuntime::prepare(config.clone()).unwrap();
            let token = read_token(runtime.token_path());
            let store = StateStore::open(runtime.paths().data_dir.clone())
                .await
                .unwrap();
            let (address, shutdown, task) = spawn_gateway(
                RuntimeToken::load_or_create(runtime.token_path()).unwrap(),
                SumSayExecutor::new(store.clone()),
            )
            .await;

            let session = call_tool(address, &token, "session.open", json!({})).await;
            let session_id = session["result"]["structuredContent"]["session"]["id"]
                .as_str()
                .unwrap()
                .to_owned();
            let notebook = call_tool(
                address,
                &token,
                "notebook.create",
                json!({
                    "session_id": session_id,
                    "title": "smoke",
                    "cells": [
                        {"kind": "calculation", "source": "answer = 21\nanswer"},
                        {"kind": "calculation", "source": "answer * 2"}
                    ]
                }),
            )
            .await;
            let notebook_id = notebook["result"]["structuredContent"]["notebook"]["id"]
                .as_str()
                .unwrap()
                .to_owned();
            let evaluated = call_tool(
                address,
                &token,
                "notebook.evaluate",
                json!({"session_id": session_id, "notebook_id": notebook_id}),
            )
            .await;
            assert_eq!(
                evaluated["result"]["structuredContent"]["evaluation"]["cells"][1]["canonical"],
                "42"
            );

            shutdown.send(()).unwrap();
            task.await.unwrap();
            store.shutdown().await.unwrap();
            (session_id, notebook_id)
        };

        let runtime = LoopbackRuntime::prepare(config).unwrap();
        let token = read_token(runtime.token_path());
        let store = StateStore::open(runtime.paths().data_dir.clone())
            .await
            .unwrap();
        let (address, shutdown, task) = spawn_gateway(
            RuntimeToken::load_or_create(runtime.token_path()).unwrap(),
            SumSayExecutor::new(store.clone()),
        )
        .await;
        let notebook = call_tool(
            address,
            &token,
            "notebook.get",
            json!({"session_id": session_id, "notebook_id": notebook_id}),
        )
        .await;
        assert_eq!(
            notebook["result"]["structuredContent"]["notebook"]["revision"],
            1
        );
        let evaluated = call_tool(
            address,
            &token,
            "notebook.evaluate",
            json!({"session_id": session_id, "notebook_id": notebook_id}),
        )
        .await;
        assert_eq!(
            evaluated["result"]["structuredContent"]["evaluation"]["cells"][1]["canonical"],
            "42"
        );
        shutdown.send(()).unwrap();
        task.await.unwrap();
        store.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn bundled_ui_session_evaluates_the_real_calculator_over_loopback() {
        let directory = tempfile::tempdir().unwrap();
        let store = StateStore::open(directory.path()).await.unwrap();
        let token = RuntimeToken::load_or_create(directory.path().join("runtime.token")).unwrap();
        let (address, shutdown, task) =
            spawn_gateway(token, SumSayExecutor::new(store.clone())).await;

        let page = raw_http_request(
            address,
            format!("GET /ui HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\n\r\n"),
        )
        .await;
        assert!(response_headers(&page).starts_with("HTTP/1.1 200"));
        let page = std::str::from_utf8(response_body(&page)).unwrap();
        assert!(page.contains("SumSay Calculator"));
        assert!(page.contains("id=\"expression\""));
        assert!(page.contains("id=\"clear\""));
        assert!(page.contains("id=\"guide\""));
        assert!(page.contains("Guide &amp; examples"));
        assert!(!page.contains("id=\"time-zone\""));
        assert!(!page.contains("Time zone for <code>today</code> and <code>now</code>"));
        assert!(!page.contains("data-example="));
        assert!(!page.contains("Use top-level newlines or semicolons"));

        let cookie = issue_ui_session(address).await;
        let result = call_browser_calculator(address, &cookie, "m/s to km/h").await;
        let output = &result["result"]["structuredContent"];
        assert_eq!(output["display"], "3.6 km/h");
        assert_eq!(output["canonical"], "1");
        assert_eq!(
            output["typed_value_version"].as_u64(),
            Some(u64::from(TYPED_VALUE_VERSION))
        );

        let natural =
            call_browser_calculator(address, &cookie, "how many kg are in 1 pound?").await;
        let output = &natural["result"]["structuredContent"];
        assert_eq!(output["display"], "0.45359237 kg");
        assert_eq!(
            output["input_interpretation"]["template"],
            "how_many_target_is_quantity"
        );
        assert_eq!(
            output["input_interpretation"]["normalized_source"],
            "1 pound in kg"
        );

        let vocabulary = call_browser_calculator(address, &cookie, "20 divided by 4").await;
        let output = &vocabulary["result"]["structuredContent"];
        assert_eq!(output["canonical"], "5");
        assert_eq!(
            output["input_interpretation"]["template"],
            "operator_vocabulary"
        );
        assert_eq!(
            output["input_interpretation"]["normalized_source"],
            "20 / 4"
        );
        assert_eq!(
            output["input_interpretation"]["rules"],
            serde_json::json!(["division_divided_by"])
        );

        shutdown.send(()).unwrap();
        task.await.unwrap();
        store.shutdown().await.unwrap();
    }

    fn read_token(path: &std::path::Path) -> String {
        std::fs::read_to_string(path).unwrap().trim().to_owned()
    }

    async fn spawn_gateway(
        token: RuntimeToken,
        executor: SumSayExecutor,
    ) -> (SocketAddr, oneshot::Sender<()>, JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let app: Router =
            McpGateway::with_ui_origin(token, executor, UiOrigin::from_socket_addr(address))
                .router();
        let (sender, receiver) = oneshot::channel();
        let task = tokio::spawn(async move {
            axum::serve(listener, app)
                .with_graceful_shutdown(async {
                    let _ = receiver.await;
                })
                .await
                .unwrap();
        });
        (address, sender, task)
    }

    async fn call_tool(address: SocketAddr, token: &str, name: &str, arguments: Value) -> Value {
        let body = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {
                "name": name,
                "arguments": arguments,
                "_meta": {
                    "io.modelcontextprotocol/protocolVersion": MCP_PROTOCOL_VERSION,
                    "io.modelcontextprotocol/clientInfo": {"name": "smoke-test", "version": "1"},
                    "io.modelcontextprotocol/clientCapabilities": {}
                }
            }
        })
        .to_string();
        let request = format!(
            "POST /mcp HTTP/1.1\r\nHost: {address}\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nMCP-Protocol-Version: {MCP_PROTOCOL_VERSION}\r\nMcp-Method: tools/call\r\nMcp-Name: {name}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
            body.len(),
        );
        json_response(&raw_http_request(address, request).await)
    }

    async fn issue_ui_session(address: SocketAddr) -> String {
        let request = format!(
            "POST /mcp/ui-session HTTP/1.1\r\nHost: {address}\r\nOrigin: http://{address}\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: 2\r\n\r\n{{}}"
        );
        let response = raw_http_request(address, request).await;
        assert!(response_headers(&response).starts_with("HTTP/1.1 204"));
        response_headers(&response)
            .lines()
            .find_map(|line| {
                let (name, value) = line.split_once(':')?;
                name.eq_ignore_ascii_case("set-cookie")
                    .then(|| value.trim().split(';').next().unwrap().to_owned())
            })
            .expect("UI session response must issue a cookie")
    }

    async fn call_browser_calculator(address: SocketAddr, cookie: &str, source: &str) -> Value {
        let body = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {
                "name": "calculator.evaluate",
                "arguments": {"source": source},
                "_meta": {
                    "io.modelcontextprotocol/protocolVersion": MCP_PROTOCOL_VERSION,
                    "io.modelcontextprotocol/clientInfo": {"name": "browser-smoke", "version": "1"},
                    "io.modelcontextprotocol/clientCapabilities": {}
                }
            }
        })
        .to_string();
        let request = format!(
            "POST /mcp HTTP/1.1\r\nHost: {address}\r\nOrigin: http://{address}\r\nCookie: {cookie}\r\nContent-Type: application/json\r\nMCP-Protocol-Version: {MCP_PROTOCOL_VERSION}\r\nMcp-Method: tools/call\r\nMcp-Name: calculator.evaluate\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
            body.len(),
        );
        json_response(&raw_http_request(address, request).await)
    }

    async fn raw_http_request(address: SocketAddr, request: String) -> Vec<u8> {
        let mut stream = TcpStream::connect(address).await.unwrap();
        stream.write_all(request.as_bytes()).await.unwrap();
        let mut response = Vec::new();
        stream.read_to_end(&mut response).await.unwrap();
        response
    }

    fn response_headers(response: &[u8]) -> &str {
        let marker = b"\r\n\r\n";
        let header_end = response
            .windows(marker.len())
            .position(|window| window == marker)
            .expect("HTTP response must contain a header boundary");
        std::str::from_utf8(&response[..header_end]).expect("HTTP headers must be UTF-8")
    }

    fn response_body(response: &[u8]) -> &[u8] {
        let marker = b"\r\n\r\n";
        let body_start = response
            .windows(marker.len())
            .position(|window| window == marker)
            .expect("HTTP response must contain a header boundary")
            + marker.len();
        &response[body_start..]
    }

    fn json_response(response: &[u8]) -> Value {
        serde_json::from_slice(response_body(response)).unwrap()
    }
}
