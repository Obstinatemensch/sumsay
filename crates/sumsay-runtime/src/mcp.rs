//! A small, stateless MCP `2026-07-28` HTTP adapter.
//!
//! `rmcp` is retained as the SDK dependency for future full-conformance
//! transport integration. Its published `StreamableHttpService` API is still
//! documented around the legacy `initialize` session lifecycle, so this module
//! owns the modern stateless envelope directly. It implements the modern
//! `server/discover`, routing-header validation, JSON tool responses, and
//! explicit application handles needed by SumSay.

use std::{
    fmt,
    net::{IpAddr, SocketAddr},
    sync::Arc,
};

use async_trait::async_trait;
use axum::{
    Router,
    body::Bytes,
    extract::{DefaultBodyLimit, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use subtle::ConstantTimeEq;
use sumsay_core::PROFILE_ID;

use crate::{MCP_PROTOCOL_VERSION, RuntimeToken, SERVER_NAME};

const MAX_MCP_BODY_BYTES: usize = 64 * 1024;
const HEADER_PROTOCOL_VERSION: &str = "mcp-protocol-version";
const HEADER_MCP_METHOD: &str = "mcp-method";
const HEADER_MCP_NAME: &str = "mcp-name";
const MCP_ERROR_HEADER_MISMATCH: i32 = -32020;
const MCP_ERROR_UNSUPPORTED_PROTOCOL_VERSION: i32 = -32022;
const UI_SESSION_COOKIE_NAME: &str = "sumsay_ui_session";
const UI_HTML: &str = include_str!("../assets/ui.html");
const UI_CSS: &str = include_str!("../assets/app.css");
const UI_JAVASCRIPT: &str = include_str!("../assets/app.js");

/// The one canonical browser origin permitted to use SumSay's local test UI.
///
/// The runtime has already validated that its listener is loopback-only. This
/// type preserves the listener's exact loopback address and port, keeping the
/// browser-origin comparison strict and unambiguous.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UiOrigin {
    origin: String,
    host: String,
}

impl UiOrigin {
    /// Derives the canonical HTTP UI origin from the listener's actual bound
    /// address. The port is read after binding so `--port 0` remains secure.
    #[must_use]
    pub fn from_socket_addr(address: SocketAddr) -> Self {
        let port = address.port();
        let host = match address.ip() {
            IpAddr::V4(address) if address.is_loopback() => format!("{address}:{port}"),
            IpAddr::V6(address) if address.is_loopback() => format!("[{address}]:{port}"),
            _ => panic!("SumSay UI origin requires a loopback listener address"),
        };
        Self {
            origin: format!("http://{host}"),
            host,
        }
    }

    /// Returns the exact origin accepted from browser requests.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.origin
    }

    fn matches_host(&self, headers: &HeaderMap) -> bool {
        has_single_exact_header(headers, header::HOST.as_str(), &self.host)
    }

    fn matches_origin(&self, headers: &HeaderMap) -> bool {
        has_single_exact_header(headers, header::ORIGIN.as_str(), &self.origin)
    }
}

impl Default for UiOrigin {
    fn default() -> Self {
        Self::from_socket_addr("127.0.0.1:4317".parse().expect("valid default UI address"))
    }
}

/// An in-memory browser session capability. It is intentionally independent
/// of the persistent bearer token and is regenerated for every runtime.
#[derive(Clone)]
struct BrowserSessionSecret(String);

impl BrowserSessionSecret {
    fn new() -> Self {
        let mut bytes = [0_u8; 32];
        getrandom::fill(&mut bytes)
            .expect("SumSay cannot start a browser UI without OS randomness");
        Self(URL_SAFE_NO_PAD.encode(bytes))
    }

    fn matches_cookie(&self, headers: &HeaderMap) -> bool {
        headers
            .get_all(header::COOKIE)
            .iter()
            .filter_map(|value| value.to_str().ok())
            .flat_map(|cookies| cookies.split(';'))
            .filter_map(|entry| entry.trim().split_once('='))
            .any(|(name, value)| {
                name == UI_SESSION_COOKIE_NAME
                    && self.0.as_bytes().ct_eq(value.trim().as_bytes()).into()
            })
    }

    fn set_cookie_header(&self) -> HeaderValue {
        HeaderValue::try_from(format!(
            "{UI_SESSION_COOKIE_NAME}={}; Path=/mcp; HttpOnly; SameSite=Strict",
            self.0
        ))
        .expect("SumSay browser session cookie is a valid HTTP header")
    }
}

impl fmt::Debug for BrowserSessionSecret {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("BrowserSessionSecret(<redacted>)")
    }
}

/// The operations SumSay exposes to MCP clients.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ToolName {
    CalculatorEvaluate,
    CalculatorReference,
    SessionOpen,
    SessionGet,
    NotebookCreate,
    NotebookGet,
    NotebookReplace,
    NotebookEvaluate,
    NotebookHistory,
}

impl ToolName {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::CalculatorEvaluate => "calculator.evaluate",
            Self::CalculatorReference => "calculator.reference",
            Self::SessionOpen => "session.open",
            Self::SessionGet => "session.get",
            Self::NotebookCreate => "notebook.create",
            Self::NotebookGet => "notebook.get",
            Self::NotebookReplace => "notebook.replace",
            Self::NotebookEvaluate => "notebook.evaluate",
            Self::NotebookHistory => "notebook.history",
        }
    }

    #[must_use]
    pub const fn all() -> &'static [Self] {
        &[
            Self::CalculatorEvaluate,
            Self::CalculatorReference,
            Self::SessionOpen,
            Self::SessionGet,
            Self::NotebookCreate,
            Self::NotebookGet,
            Self::NotebookReplace,
            Self::NotebookEvaluate,
            Self::NotebookHistory,
        ]
    }
}

impl TryFrom<&str> for ToolName {
    type Error = ();

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        match value {
            "calculator.evaluate" => Ok(Self::CalculatorEvaluate),
            "calculator.reference" => Ok(Self::CalculatorReference),
            "session.open" => Ok(Self::SessionOpen),
            "session.get" => Ok(Self::SessionGet),
            "notebook.create" => Ok(Self::NotebookCreate),
            "notebook.get" => Ok(Self::NotebookGet),
            "notebook.replace" => Ok(Self::NotebookReplace),
            "notebook.evaluate" => Ok(Self::NotebookEvaluate),
            "notebook.history" => Ok(Self::NotebookHistory),
            _ => Err(()),
        }
    }
}

impl fmt::Display for ToolName {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// A tool result suitable for MCP's `content` and `structuredContent` fields.
#[derive(Clone, Debug)]
pub struct McpToolOutput {
    pub structured_content: Value,
    pub text: Option<String>,
    pub is_error: bool,
}

/// The local authority context under which a SumSay tool runs.
///
/// Loopback developer requests deliberately use [`Self::Unmanaged`] to retain
/// their legacy state behavior. Managed stdio requests carry a verified local
/// caller; the executor persists and enforces session ownership from it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ToolExecutionContext {
    Unmanaged,
    Managed(ManagedCaller),
}

impl ToolExecutionContext {
    #[must_use]
    pub const fn managed_caller(&self) -> Option<&ManagedCaller> {
        match self {
            Self::Unmanaged => None,
            Self::Managed(caller) => Some(caller),
        }
    }
}

/// Non-secret local identity used to isolate managed durable SumSay sessions.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ManagedCaller {
    pub(crate) user_subject: String,
    pub(crate) device_id: String,
    pub(crate) agent_instance_id: String,
    pub(crate) task_id: String,
}

impl ManagedCaller {
    #[must_use]
    pub fn new(
        user_subject: String,
        device_id: String,
        agent_instance_id: String,
        task_id: String,
    ) -> Self {
        Self {
            user_subject,
            device_id,
            agent_instance_id,
            task_id,
        }
    }
}

impl McpToolOutput {
    #[must_use]
    pub fn success(structured_content: Value) -> Self {
        Self {
            structured_content,
            text: None,
            is_error: false,
        }
    }

    #[must_use]
    pub fn failure(structured_content: Value) -> Self {
        Self {
            structured_content,
            text: None,
            is_error: true,
        }
    }
}

/// Application boundary between the MCP adapter and SumSay's engine/state
/// layer. It intentionally receives every handle explicitly; there is no MCP
/// session state to recover or infer.
#[async_trait]
pub trait ToolExecutor: Send + Sync + 'static {
    async fn execute(&self, tool: ToolName, arguments: Value) -> McpToolOutput;

    /// Executes with a verified local authority context. Implementations that
    /// have no durable state may retain the default behavior; SumSay's
    /// production executor overrides this to enforce persistent ownership.
    async fn execute_with_context(
        &self,
        context: &ToolExecutionContext,
        tool: ToolName,
        arguments: Value,
    ) -> McpToolOutput {
        let _ = context;
        self.execute(tool, arguments).await
    }
}

/// Stateless Streamable HTTP gateway. Clone it to mount in an Axum router.
pub struct McpGateway<E> {
    token: RuntimeToken,
    executor: Arc<E>,
    ready: bool,
    ui_origin: UiOrigin,
    browser_session: BrowserSessionSecret,
}

impl<E> Clone for McpGateway<E> {
    fn clone(&self) -> Self {
        Self {
            token: self.token.clone(),
            executor: Arc::clone(&self.executor),
            ready: self.ready,
            ui_origin: self.ui_origin.clone(),
            browser_session: self.browser_session.clone(),
        }
    }
}

impl<E> fmt::Debug for McpGateway<E> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("McpGateway")
            .field("ready", &self.ready)
            .field("ui_origin", &self.ui_origin)
            .finish_non_exhaustive()
    }
}

impl<E> McpGateway<E>
where
    E: ToolExecutor,
{
    #[must_use]
    pub fn new(token: RuntimeToken, executor: E) -> Self {
        Self::with_ui_origin(token, executor, UiOrigin::default())
    }

    /// Creates a gateway whose browser UI is bound to the supplied canonical
    /// loopback origin. Runtime callers must derive this after binding so the
    /// actual port is part of the browser security boundary.
    #[must_use]
    pub fn with_ui_origin(token: RuntimeToken, executor: E, ui_origin: UiOrigin) -> Self {
        Self::build(token, executor, true, ui_origin)
    }

    fn build(token: RuntimeToken, executor: E, ready: bool, ui_origin: UiOrigin) -> Self {
        Self {
            token,
            executor: Arc::new(executor),
            ready,
            ui_origin,
            browser_session: BrowserSessionSecret::new(),
        }
    }

    #[must_use]
    pub fn with_readiness(token: RuntimeToken, executor: E, ready: bool) -> Self {
        Self::build(token, executor, ready, UiOrigin::default())
    }

    /// The whole local HTTP surface. `/mcp` accepts only self-contained modern
    /// MCP requests; the health endpoints deliberately expose no user data.
    pub fn router(self) -> Router {
        Router::new()
            .route("/healthz", get(healthz))
            .route("/readyz", get(readyz::<E>))
            .route("/ui", get(ui_page::<E>))
            .route("/ui/app.css", get(ui_css::<E>))
            .route("/ui/app.js", get(ui_javascript::<E>))
            .route("/mcp/ui-session", post(ui_session::<E>))
            .route("/mcp", post(mcp_post::<E>).get(mcp_get))
            .layer(DefaultBodyLimit::max(MAX_MCP_BODY_BYTES))
            .with_state(self)
    }
}

async fn healthz() -> StatusCode {
    StatusCode::NO_CONTENT
}

async fn readyz<E>(State(gateway): State<McpGateway<E>>) -> StatusCode
where
    E: ToolExecutor,
{
    if gateway.ready {
        StatusCode::NO_CONTENT
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    }
}

async fn ui_page<E>(State(gateway): State<McpGateway<E>>, headers: HeaderMap) -> Response
where
    E: ToolExecutor,
{
    if !gateway.ui_origin.matches_host(&headers) {
        return ui_error(StatusCode::BAD_REQUEST);
    }
    ui_asset(UI_HTML, "text/html; charset=utf-8")
}

async fn ui_css<E>(State(gateway): State<McpGateway<E>>, headers: HeaderMap) -> Response
where
    E: ToolExecutor,
{
    if !gateway.ui_origin.matches_host(&headers) {
        return ui_error(StatusCode::BAD_REQUEST);
    }
    ui_asset(UI_CSS, "text/css; charset=utf-8")
}

async fn ui_javascript<E>(State(gateway): State<McpGateway<E>>, headers: HeaderMap) -> Response
where
    E: ToolExecutor,
{
    if !gateway.ui_origin.matches_host(&headers) {
        return ui_error(StatusCode::BAD_REQUEST);
    }
    ui_asset(UI_JAVASCRIPT, "application/javascript; charset=utf-8")
}

/// Issues the browser-only, process-lifetime capability used by `/mcp`.
///
/// A response to `/ui` cannot legally set a cookie scoped to `/mcp`: browser
/// cookie-path rules would discard it. The bundled page therefore performs
/// this same-origin POST immediately after loading. Requiring the exact Origin
/// here prevents a cross-site page from minting a usable local capability.
async fn ui_session<E>(State(gateway): State<McpGateway<E>>, headers: HeaderMap) -> Response
where
    E: ToolExecutor,
{
    if !gateway.ui_origin.matches_host(&headers) {
        return ui_error(StatusCode::BAD_REQUEST);
    }
    if !gateway.ui_origin.matches_origin(&headers) {
        return ui_error(StatusCode::FORBIDDEN);
    }

    let mut response = StatusCode::NO_CONTENT.into_response();
    apply_ui_security_headers(&mut response);
    response.headers_mut().insert(
        header::SET_COOKIE,
        gateway.browser_session.set_cookie_header(),
    );
    response
}

fn ui_asset(contents: &'static str, content_type: &'static str) -> Response {
    let mut response = (
        StatusCode::OK,
        [(header::CONTENT_TYPE, content_type)],
        contents,
    )
        .into_response();
    apply_ui_security_headers(&mut response);
    response
}

fn ui_error(status: StatusCode) -> Response {
    let mut response = status.into_response();
    apply_ui_security_headers(&mut response);
    response
}

fn apply_ui_security_headers(response: &mut Response) {
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(
        "content-security-policy",
        HeaderValue::from_static(
            "default-src 'none'; base-uri 'none'; connect-src 'self'; form-action 'none'; frame-ancestors 'none'; img-src 'self'; object-src 'none'; script-src 'self'; style-src 'self'",
        ),
    );
    headers.insert(
        "cross-origin-opener-policy",
        HeaderValue::from_static("same-origin"),
    );
    headers.insert(
        "cross-origin-resource-policy",
        HeaderValue::from_static("same-origin"),
    );
    headers.insert("referrer-policy", HeaderValue::from_static("no-referrer"));
    headers.insert(
        "x-content-type-options",
        HeaderValue::from_static("nosniff"),
    );
    headers.insert("x-frame-options", HeaderValue::from_static("DENY"));
}

async fn mcp_get() -> Response {
    // This server advertises no subscription stream. A GET request therefore
    // cannot establish a useful stream under the stateless profile.
    StatusCode::METHOD_NOT_ALLOWED.into_response()
}

async fn mcp_post<E>(
    State(gateway): State<McpGateway<E>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response
where
    E: ToolExecutor,
{
    let browser_request = headers.contains_key(header::ORIGIN);
    if browser_request {
        // Origin-bearing requests are browser requests. Do not let a bearer
        // token bypass this branch: the UI capability is intentionally the
        // only authentication accepted from a browser context.
        if !gateway.ui_origin.matches_host(&headers) {
            return protocol_error(
                StatusCode::BAD_REQUEST,
                Value::Null,
                MCP_ERROR_HEADER_MISMATCH,
                "Host header must match the canonical local UI host",
                None,
            );
        }
        if !gateway.ui_origin.matches_origin(&headers) {
            return protocol_error(
                StatusCode::FORBIDDEN,
                Value::Null,
                -32000,
                "browser Origin is not permitted for the local MCP endpoint",
                None,
            );
        }
        if !gateway.browser_session.matches_cookie(&headers) {
            return protocol_error(
                StatusCode::FORBIDDEN,
                Value::Null,
                -32000,
                "missing or invalid local browser session",
                None,
            );
        }
    } else if !is_loopback_host(&headers) {
        return protocol_error(
            StatusCode::BAD_REQUEST,
            Value::Null,
            MCP_ERROR_HEADER_MISMATCH,
            "Host header must identify a loopback address",
            None,
        );
    }
    if !is_json_content_type(&headers) {
        return protocol_error(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            Value::Null,
            -32600,
            "Content-Type must be application/json",
            None,
        );
    }
    if !browser_request && !authorized(&headers, &gateway.token) {
        return protocol_error(
            StatusCode::UNAUTHORIZED,
            Value::Null,
            -32000,
            "missing or invalid bearer token",
            Some((
                "www-authenticate",
                HeaderValue::from_static("Bearer realm=\"sumsay\""),
            )),
        );
    }
    if headers.contains_key("mcp-session-id") {
        return protocol_error(
            StatusCode::BAD_REQUEST,
            Value::Null,
            MCP_ERROR_HEADER_MISMATCH,
            "Mcp-Session-Id is not valid for the stateless 2026-07-28 profile",
            None,
        );
    }

    let request = match serde_json::from_slice::<JsonRpcRequest>(&body) {
        Ok(request) => request,
        Err(_) => {
            return protocol_error(
                StatusCode::BAD_REQUEST,
                Value::Null,
                -32700,
                "invalid JSON-RPC payload",
                None,
            );
        }
    };
    let id = request.id.clone().unwrap_or(Value::Null);
    if let Err(error) = validate_modern_request(&headers, &request) {
        return protocol_error(StatusCode::BAD_REQUEST, id, error.code, error.message, None);
    }

    // A notification never receives a result or audit-correlatable response.
    // Do not let it trigger a stateful local tool call in developer mode.
    // Managed stdio applies the same rule before proof verification.
    if request.id.is_none() {
        return StatusCode::ACCEPTED.into_response();
    }

    let response = match request.method.as_str() {
        "server/discover" => Ok(discovery_result()),
        "tools/list" => Ok(tools_list_result()),
        "tools/call" => dispatch_tool(gateway.executor.as_ref(), None, request.params).await,
        _ => Err(ProtocolError::new(-32601, "method not found")),
    };

    match response {
        Ok(result) => protocol_result(StatusCode::OK, id, result),
        Err(error) => protocol_error(StatusCode::BAD_REQUEST, id, error.code, error.message, None),
    }
}

async fn dispatch_tool<E>(
    executor: &E,
    context: Option<&ToolExecutionContext>,
    params: Value,
) -> Result<Value, ProtocolError>
where
    E: ToolExecutor,
{
    let object = params
        .as_object()
        .ok_or_else(|| ProtocolError::new(-32602, "tools/call params must be an object"))?;
    let name = object
        .get("name")
        .and_then(Value::as_str)
        .ok_or_else(|| ProtocolError::new(-32602, "tools/call requires a string name"))?;
    let tool =
        ToolName::try_from(name).map_err(|_| ProtocolError::new(-32602, "unknown SumSay tool"))?;
    let arguments = object
        .get("arguments")
        .cloned()
        .unwrap_or_else(|| json!({}));
    if !arguments.is_object() {
        return Err(ProtocolError::new(
            -32602,
            "tools/call arguments must be an object",
        ));
    }

    let output = match context {
        Some(context) => {
            executor
                .execute_with_context(context, tool, arguments)
                .await
        }
        None => executor.execute(tool, arguments).await,
    };
    let text = output.text.unwrap_or_else(|| {
        serde_json::to_string(&output.structured_content).unwrap_or_else(|_| {
            "{\"ok\":false,\"message\":\"could not serialize tool result\"}".into()
        })
    });
    Ok(json!({
        "resultType": "complete",
        "content": [{"type": "text", "text": text}],
        "structuredContent": output.structured_content,
        "isError": output.is_error,
    }))
}

fn discovery_result() -> Value {
    json!({
        "resultType": "complete",
        "supportedVersions": [MCP_PROTOCOL_VERSION],
        "capabilities": {
            "tools": {"listChanged": false}
        },
        "serverInfo": {
            "name": SERVER_NAME,
            "version": env!("CARGO_PKG_VERSION")
        },
        "instructions": "SumSay is a deterministic local calculator. Persisted state is explicit through session_id and notebook_id tool arguments."
    })
}

fn tools_list_result() -> Value {
    json!({
        "resultType": "complete",
        "tools": ToolName::all().iter().map(|tool| tool_definition(*tool)).collect::<Vec<_>>(),
        "ttlMs": 300_000,
        "cacheScope": "private"
    })
}

fn tool_definition(tool: ToolName) -> Value {
    let (description, input_schema) = match tool {
        ToolName::CalculatorEvaluate => (
            "Evaluate one deterministic SumSay expression or documented English calculator question/operator vocabulary without creating persistent state.",
            json!({
                "type": "object",
                "properties": {
                    "source": {"type": "string", "description": "SumSay source, contextual English operator vocabulary such as `20 divided by 4`, or a documented question such as `what does 1 kg equal in g?`. The response transparently reports the normalized interpretation and recognized rules."},
                    "variables": {"type": "object", "description": "Optional explicit prior bindings in canonical SumSay value form."},
                    "settings": {"type": "object", "description": "Optional request-local CSS and temporal defaults. Decimal settings use canonical strings."},
                    "temporal_context": {"type": "object", "description": "Optional explicit resolved now/zone/tzdb context for reproducible temporal evaluation. Omit to resolve the runtime clock once."}
                },
                "required": ["source"],
                "additionalProperties": false
            }),
        ),
        ToolName::CalculatorReference => (
            "Return SumSay's curated, versioned local calculator reference. This read-only tool accepts no arguments and does not access persisted state, the clock, or the network.",
            json!({
                "type": "object",
                "additionalProperties": false
            }),
        ),
        ToolName::SessionOpen => (
            "Create a durable local workspace, or resume the session identified by session_id.",
            json!({
                "type": "object",
                "properties": {
                    "session_id": {"type": "string", "description": "Existing durable session to resume."},
                    "profile": {"type": "string", "enum": [PROFILE_ID], "default": PROFILE_ID}
                },
                "additionalProperties": false
            }),
        ),
        ToolName::SessionGet => (
            "Get a durable local workspace.",
            named_handle_schema("Get a durable local workspace.", "session_id"),
        ),
        ToolName::NotebookCreate => (
            "Create a notebook within a session.",
            json!({
                "type": "object",
                "properties": {
                    "session_id": {"type": "string"},
                    "title": {"type": "string", "maxLength": 256},
                    "settings": {"type": "object", "description": "Optional persisted calculator settings such as css and temporal defaults."},
                    "cells": {"type": "array", "items": notebook_cell_schema()}
                },
                "required": ["session_id"],
                "additionalProperties": false
            }),
        ),
        ToolName::NotebookGet => (
            "Get the current notebook document.",
            two_handles_schema("Get the current notebook document."),
        ),
        ToolName::NotebookReplace => (
            "Replace a notebook document using optimistic concurrency. Never omit expected_revision.",
            json!({
                "type": "object",
                "properties": {
                    "session_id": {"type": "string"},
                    "notebook_id": {"type": "string"},
                    "expected_revision": {"type": "integer", "minimum": 1},
                    "title": {"type": "string", "maxLength": 256},
                    "settings": {"type": "object", "description": "Optional replacement calculator settings. Omit to preserve the current settings."},
                    "cells": {"type": "array", "items": notebook_cell_schema()}
                },
                "required": ["session_id", "notebook_id", "expected_revision", "cells"],
                "additionalProperties": false
            }),
        ),
        ToolName::NotebookEvaluate => (
            "Evaluate a persisted notebook in ordered-cell context.",
            json!({
                "type": "object",
                "properties": {
                    "session_id": {"type": "string"},
                    "notebook_id": {"type": "string"},
                    "temporal_context": {"type": "object", "description": "Optional explicit resolved now/zone/tzdb context. Omit to resolve the runtime clock once using the notebook's temporal settings."}
                },
                "required": ["session_id", "notebook_id"],
                "additionalProperties": false
            }),
        ),
        ToolName::NotebookHistory => (
            "List immutable revisions for a persisted notebook.",
            two_handles_schema("List immutable revisions for a persisted notebook."),
        ),
    };
    let output_schema = match tool {
        ToolName::CalculatorEvaluate => calculator_evaluate_output_schema(),
        ToolName::CalculatorReference => json!({
            "type": "object",
            "properties": {
                "ok": {"type": "boolean", "const": true},
                "reference": {
                    "type": "object",
                    "description": "Curated deterministic language, function, unit, and time-place reference from the SumSay core."
                }
            },
            "required": ["ok", "reference"],
            "additionalProperties": false
        }),
        _ => json!({"type": "object"}),
    };
    json!({
        "name": tool.as_str(),
        "description": description,
        "inputSchema": input_schema,
        "outputSchema": output_schema
    })
}

/// Calculator output remains additive: consumers that only need the value can
/// ignore the interpretation fields, while clients that render English input
/// can expose the exact deterministic normalization and safe alternatives.
fn calculator_evaluate_output_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "ok": {"type": "boolean"},
            "display": {"type": "string"},
            "canonical": {"type": "string"},
            "input_interpretation": {
                "type": "object",
                "description": "Optional legacy singular interpretation for a recognized English envelope or operator vocabulary. Confidence and ignored text keep any bounded best-effort recovery transparent.",
                "properties": {
                    "template": {"type": "string"},
                    "normalized_source": {"type": "string"},
                    "rules": {"type": "array", "items": {"type": "string"}},
                    "confidence": {
                        "type": "string",
                        "enum": ["exact", "high", "best_effort"],
                        "description": "Match quality: exact matched documented natural-language terms exactly; high removed bounded outer prose and/or corrected one safe documented phrase term by one edit; best_effort recovered a bounded phrase using multiple edits or an internal ignored prose fragment."
                    },
                    "corrections": {"type": "array"},
                    "ignored_preamble": {"type": "object", "description": "Discarded outer prose before the recognized candidate, with text and original byte span."},
                    "ignored_suffix": {"type": "object", "description": "Discarded outer prose after the recognized candidate, with text and original byte span."},
                    "ignored_fragments": {
                        "type": "array",
                        "description": "Optional bounded prose fragments discarded from within a best-effort recovered wrapper. Each item contains the ignored text and its original byte span; it is omitted when empty.",
                        "items": {
                            "type": "object",
                            "properties": {
                                "text": {"type": "string"},
                                "span": {"type": "object"}
                            },
                            "additionalProperties": true
                        }
                    }
                },
                "additionalProperties": true
            },
            "input_interpretations": {
                "type": "array",
                "description": "Optional statement-level interpretations. When present, prefer this ordered array over input_interpretation.",
                "items": {
                    "type": "object",
                    "properties": {
                        "statement_index": {"type": "integer"},
                        "original_span": {"type": "object"},
                        "template": {"type": "string"},
                        "normalized_source": {"type": "string"},
                        "canonical_source": {"type": "string"},
                        "rules": {"type": "array", "items": {"type": "string"}},
                        "confidence": {
                            "type": "string",
                            "enum": ["exact", "high", "best_effort"],
                            "description": "Match quality: exact matched documented natural-language terms exactly; high removed bounded outer prose and/or corrected one safe documented phrase term by one edit; best_effort recovered a bounded phrase using multiple edits or an internal ignored prose fragment."
                        },
                        "corrections": {"type": "array"},
                        "ignored_preamble": {"type": "object", "description": "Discarded outer prose with text and original byte span."},
                        "ignored_suffix": {"type": "object", "description": "Discarded outer prose with text and original byte span."},
                        "ignored_fragments": {
                            "type": "array",
                            "description": "Optional bounded prose fragments discarded from within a best-effort recovered wrapper. Each item contains the ignored text and its original byte span; it is omitted when empty.",
                            "items": {
                                "type": "object",
                                "properties": {
                                    "text": {"type": "string"},
                                    "span": {"type": "object"}
                                },
                                "additionalProperties": true
                            }
                        }
                    },
                    "additionalProperties": true
                }
            },
            "diagnostics": {
                "type": "array",
                "items": {
                    "type": "object",
                    "properties": {
                        "code": {"type": "string"},
                        "message": {"type": "string"},
                        "suggestions": {
                            "type": "array",
                            "description": "Optional safe alternatives. Each suggestion supplies canonical_source (or source) and an optional reason.",
                            "items": {
                                "type": "object",
                                "properties": {
                                    "canonical_source": {"type": "string"},
                                    "source": {"type": "string"},
                                    "reason": {"type": "string"}
                                },
                                "additionalProperties": true
                            }
                        }
                    },
                    "additionalProperties": true
                }
            }
        },
        "additionalProperties": true
    })
}

fn named_handle_schema(description: &str, field: &str) -> Value {
    let mut properties = Map::new();
    properties.insert(field.to_owned(), json!({"type": "string"}));
    json!({
        "type": "object",
        "properties": properties,
        "required": [field],
        "additionalProperties": false,
        "description": description
    })
}

fn two_handles_schema(description: &str) -> Value {
    json!({
        "type": "object",
        "properties": {
            "session_id": {"type": "string"},
            "notebook_id": {"type": "string"}
        },
        "required": ["session_id", "notebook_id"],
        "additionalProperties": false,
        "description": description
    })
}

fn notebook_cell_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "id": {"type": "string", "description": "Stable UUID. Omit only when creating a notebook."},
            "kind": {"type": "string", "enum": ["calculation", "text", "separator"]},
            "source": {"type": "string"}
        },
        "required": ["kind", "source"],
        "additionalProperties": false
    })
}

#[derive(Debug, Deserialize)]
pub(crate) struct JsonRpcRequest {
    pub(crate) jsonrpc: String,
    #[serde(default)]
    pub(crate) id: Option<Value>,
    pub(crate) method: String,
    #[serde(default = "empty_object")]
    pub(crate) params: Value,
}

fn empty_object() -> Value {
    json!({})
}

#[derive(Debug, Serialize)]
struct JsonRpcResponse {
    jsonrpc: &'static str,
    id: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<JsonRpcError>,
}

/// Dispatches one stdio JSON-RPC request after the managed transport has
/// verified its private invocation proof. Stdio has no HTTP routing headers,
/// so it validates the equivalent self-contained protocol metadata here.
pub(crate) async fn dispatch_stdio_request<E>(
    executor: &E,
    context: &ToolExecutionContext,
    request: JsonRpcRequest,
) -> Option<Value>
where
    E: ToolExecutor,
{
    let id = request.id.clone().unwrap_or(Value::Null);
    let response = match validate_stdio_request(&request) {
        Ok(()) => match request.method.as_str() {
            "server/discover" => Ok(discovery_result()),
            "tools/list" => Ok(tools_list_result()),
            "tools/call" => dispatch_tool(executor, Some(context), request.params).await,
            _ => Err(ProtocolError::new(-32601, "method not found")),
        },
        Err(error) => Err(error),
    };

    request.id.as_ref()?;
    Some(match response {
        Ok(result) => jsonrpc_result_value(id, result),
        Err(error) => jsonrpc_error_value(id, error.code, error.message),
    })
}

fn validate_stdio_request(request: &JsonRpcRequest) -> Result<(), ProtocolError> {
    if request.jsonrpc != "2.0" {
        return Err(ProtocolError::new(-32600, "jsonrpc must equal 2.0"));
    }
    let meta_version = request
        .params
        .get("_meta")
        .and_then(Value::as_object)
        .and_then(|meta| meta.get("io.modelcontextprotocol/protocolVersion"))
        .and_then(Value::as_str)
        .ok_or_else(|| {
            ProtocolError::new(
                MCP_ERROR_HEADER_MISMATCH,
                "request metadata is missing protocol version",
            )
        })?;
    if meta_version != MCP_PROTOCOL_VERSION {
        return Err(ProtocolError::new(
            MCP_ERROR_UNSUPPORTED_PROTOCOL_VERSION,
            "unsupported MCP protocol version",
        ));
    }
    Ok(())
}

pub(crate) fn jsonrpc_error_value(id: Value, code: i32, message: &'static str) -> Value {
    serde_json::to_value(JsonRpcResponse {
        jsonrpc: "2.0",
        id,
        result: None,
        error: Some(JsonRpcError { code, message }),
    })
    .expect("SumSay JSON-RPC errors must serialize")
}

fn jsonrpc_result_value(id: Value, result: Value) -> Value {
    serde_json::to_value(JsonRpcResponse {
        jsonrpc: "2.0",
        id,
        result: Some(result),
        error: None,
    })
    .expect("SumSay JSON-RPC results must serialize")
}

#[derive(Debug, Serialize)]
struct JsonRpcError {
    code: i32,
    message: &'static str,
}

#[derive(Debug)]
struct ProtocolError {
    code: i32,
    message: &'static str,
}

impl ProtocolError {
    const fn new(code: i32, message: &'static str) -> Self {
        Self { code, message }
    }
}

fn validate_modern_request(
    headers: &HeaderMap,
    request: &JsonRpcRequest,
) -> Result<(), ProtocolError> {
    if request.jsonrpc != "2.0" {
        return Err(ProtocolError::new(-32600, "jsonrpc must equal 2.0"));
    }
    let method_header = required_header(headers, HEADER_MCP_METHOD)?;
    if method_header != request.method {
        return Err(ProtocolError::new(
            MCP_ERROR_HEADER_MISMATCH,
            "Mcp-Method does not match JSON-RPC method",
        ));
    }
    let version_header = required_header(headers, HEADER_PROTOCOL_VERSION)?;
    if version_header != MCP_PROTOCOL_VERSION {
        return Err(ProtocolError::new(
            MCP_ERROR_UNSUPPORTED_PROTOCOL_VERSION,
            "unsupported MCP protocol version",
        ));
    }
    let meta_version = request
        .params
        .get("_meta")
        .and_then(Value::as_object)
        .and_then(|meta| meta.get("io.modelcontextprotocol/protocolVersion"))
        .and_then(Value::as_str)
        .ok_or_else(|| {
            ProtocolError::new(
                MCP_ERROR_HEADER_MISMATCH,
                "request metadata is missing protocol version",
            )
        })?;
    if meta_version != version_header {
        return Err(ProtocolError::new(
            MCP_ERROR_HEADER_MISMATCH,
            "MCP-Protocol-Version does not match request metadata",
        ));
    }

    if request.method == "tools/call" {
        let tool_name = request
            .params
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| ProtocolError::new(-32602, "tools/call requires a string name"))?;
        let name_header = required_header(headers, HEADER_MCP_NAME)?;
        if name_header != tool_name {
            return Err(ProtocolError::new(
                MCP_ERROR_HEADER_MISMATCH,
                "Mcp-Name does not match tools/call name",
            ));
        }
    } else if headers.contains_key(HEADER_MCP_NAME) {
        return Err(ProtocolError::new(
            MCP_ERROR_HEADER_MISMATCH,
            "Mcp-Name is only valid for named MCP operations",
        ));
    }

    Ok(())
}

fn required_header<'a>(
    headers: &'a HeaderMap,
    name: &'static str,
) -> Result<&'a str, ProtocolError> {
    headers
        .get(name)
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| {
            ProtocolError::new(
                MCP_ERROR_HEADER_MISMATCH,
                "required MCP routing header is missing",
            )
        })
}

fn authorized(headers: &HeaderMap, token: &RuntimeToken) -> bool {
    let Some(value) = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
    else {
        return false;
    };
    let Some(candidate) = value.strip_prefix("Bearer ") else {
        return false;
    };
    token.matches(candidate)
}

fn is_json_content_type(headers: &HeaderMap) -> bool {
    headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| {
            value
                .split(';')
                .next()
                .is_some_and(|kind| kind.trim().eq_ignore_ascii_case("application/json"))
        })
}

fn has_single_exact_header(headers: &HeaderMap, name: &'static str, expected: &str) -> bool {
    let values = headers.get_all(name);
    let mut values = values.iter();
    let Some(value) = values.next() else {
        return false;
    };
    values.next().is_none() && value.as_bytes() == expected.as_bytes()
}

fn is_loopback_host(headers: &HeaderMap) -> bool {
    let values = headers.get_all(header::HOST);
    let mut values = values.iter();
    let Some(host) = values.next().and_then(|value| value.to_str().ok()) else {
        return false;
    };
    if values.next().is_some() {
        return false;
    }
    let Ok(authority) = host.trim().parse::<http::uri::Authority>() else {
        return false;
    };
    let hostname = authority
        .host()
        .trim_start_matches('[')
        .trim_end_matches(']');
    hostname.eq_ignore_ascii_case("localhost")
        || hostname
            .parse::<IpAddr>()
            .is_ok_and(|address| address.is_loopback())
}

fn protocol_result(status: StatusCode, id: Value, result: Value) -> Response {
    json_response(
        status,
        JsonRpcResponse {
            jsonrpc: "2.0",
            id,
            result: Some(result),
            error: None,
        },
        None,
    )
}

fn protocol_error(
    status: StatusCode,
    id: Value,
    code: i32,
    message: &'static str,
    extra_header: Option<(&'static str, HeaderValue)>,
) -> Response {
    json_response(
        status,
        JsonRpcResponse {
            jsonrpc: "2.0",
            id,
            result: None,
            error: Some(JsonRpcError { code, message }),
        },
        extra_header,
    )
}

fn json_response(
    status: StatusCode,
    payload: JsonRpcResponse,
    extra_header: Option<(&'static str, HeaderValue)>,
) -> Response {
    let mut response = (status, axum::Json(payload)).into_response();
    response.headers_mut().insert(
        HEADER_PROTOCOL_VERSION,
        HeaderValue::from_static(MCP_PROTOCOL_VERSION),
    );
    if let Some((name, value)) = extra_header {
        response.headers_mut().insert(name, value);
    }
    response
}

#[cfg(test)]
mod tests {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    use super::*;
    use axum::{body::Body, http::Request};
    use tower::ServiceExt;

    #[derive(Debug)]
    struct FakeExecutor;

    #[async_trait]
    impl ToolExecutor for FakeExecutor {
        async fn execute(&self, tool: ToolName, arguments: Value) -> McpToolOutput {
            McpToolOutput::success(json!({"tool": tool.as_str(), "arguments": arguments}))
        }
    }

    #[derive(Clone, Debug)]
    struct CountingExecutor(Arc<AtomicUsize>);

    #[async_trait]
    impl ToolExecutor for CountingExecutor {
        async fn execute(&self, _tool: ToolName, _arguments: Value) -> McpToolOutput {
            self.0.fetch_add(1, Ordering::SeqCst);
            McpToolOutput::success(json!({"ok": true}))
        }
    }

    fn gateway() -> (Router, String) {
        let directory = tempfile::tempdir().unwrap();
        let token = RuntimeToken::load_or_create(directory.path().join("runtime.token")).unwrap();
        let token_string = token.expose_for_test().to_owned();
        (McpGateway::new(token, FakeExecutor).router(), token_string)
    }

    async fn production_gateway() -> (Router, String) {
        let directory = tempfile::tempdir().unwrap();
        // Keep the state directory alive until SQLite's asynchronous worker has
        // released its file handles after this test.
        let path = directory.keep();
        let token = RuntimeToken::load_or_create(path.join("runtime.token")).unwrap();
        let token_string = token.expose_for_test().to_owned();
        let executor =
            crate::SumSayExecutor::new(sumsay_state::StateStore::open(path).await.unwrap());
        (McpGateway::new(token, executor).router(), token_string)
    }

    fn request(token: &str, method: &str, params: Value) -> Request<Body> {
        let mut builder = Request::builder()
            .method("POST")
            .uri("/mcp")
            .header("host", "127.0.0.1:4317")
            .header("authorization", format!("Bearer {token}"))
            .header("content-type", "application/json")
            .header(HEADER_PROTOCOL_VERSION, MCP_PROTOCOL_VERSION)
            .header(HEADER_MCP_METHOD, method);
        if method == "tools/call" {
            let name = params.get("name").and_then(Value::as_str).unwrap();
            builder = builder.header(HEADER_MCP_NAME, name);
        }
        let mut request_params = params.as_object().cloned().unwrap_or_default();
        request_params.insert(
            "_meta".into(),
            json!({
                "io.modelcontextprotocol/protocolVersion": MCP_PROTOCOL_VERSION,
                "io.modelcontextprotocol/clientInfo": {"name": "test", "version": "1"},
                "io.modelcontextprotocol/clientCapabilities": {}
            }),
        );
        let body = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": method,
            "params": request_params
        });
        builder.body(Body::from(body.to_string())).unwrap()
    }

    fn ui_request(path: &str, host: &str) -> Request<Body> {
        Request::builder()
            .method("GET")
            .uri(path)
            .header(header::HOST, host)
            .body(Body::empty())
            .unwrap()
    }

    fn ui_session_request(host: &str, origin: &str) -> Request<Body> {
        Request::builder()
            .method("POST")
            .uri("/mcp/ui-session")
            .header(header::HOST, host)
            .header(header::ORIGIN, origin)
            .body(Body::empty())
            .unwrap()
    }

    fn browser_tool_request(
        token: &str,
        cookie: Option<&str>,
        name: &str,
        arguments: Value,
    ) -> Request<Body> {
        let mut request = request(
            token,
            "tools/call",
            json!({"name": name, "arguments": arguments}),
        );
        request.headers_mut().remove(header::AUTHORIZATION);
        request.headers_mut().insert(
            header::ORIGIN,
            HeaderValue::from_static("http://127.0.0.1:4317"),
        );
        if let Some(cookie) = cookie {
            request
                .headers_mut()
                .insert(header::COOKIE, HeaderValue::try_from(cookie).unwrap());
        }
        request
    }

    fn browser_calculator_request_with_source(
        token: &str,
        cookie: Option<&str>,
        source: &str,
    ) -> Request<Body> {
        browser_tool_request(
            token,
            cookie,
            "calculator.evaluate",
            json!({"source": source}),
        )
    }

    fn browser_calculator_request(token: &str, cookie: Option<&str>) -> Request<Body> {
        browser_calculator_request_with_source(token, cookie, "1 plus 2")
    }

    fn cookie_pair(response: &Response) -> String {
        response
            .headers()
            .get(header::SET_COOKIE)
            .unwrap()
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_owned()
    }

    async fn response_json(response: Response) -> Value {
        let bytes = axum::body::to_bytes(response.into_body(), MAX_MCP_BODY_BYTES)
            .await
            .unwrap();
        serde_json::from_slice(&bytes).unwrap()
    }

    async fn response_text(response: Response) -> String {
        let bytes = axum::body::to_bytes(response.into_body(), MAX_MCP_BODY_BYTES)
            .await
            .unwrap();
        String::from_utf8(bytes.to_vec()).unwrap()
    }

    #[test]
    fn ui_origin_preserves_the_actual_loopback_listener() {
        let ipv4 = UiOrigin::from_socket_addr("127.0.0.2:9876".parse().unwrap());
        assert_eq!(ipv4.as_str(), "http://127.0.0.2:9876");

        let ipv6 = UiOrigin::from_socket_addr("[::1]:9876".parse().unwrap());
        assert_eq!(ipv6.as_str(), "http://[::1]:9876");
    }

    #[test]
    fn loopback_host_validation_accepts_each_valid_loopback_address_once() {
        for host in [
            "localhost:4317",
            "127.0.0.1:4317",
            "127.0.0.2:4317",
            "[::1]:4317",
        ] {
            let mut headers = HeaderMap::new();
            headers.insert(header::HOST, HeaderValue::from_str(host).unwrap());
            assert!(is_loopback_host(&headers), "{host}");
        }

        let mut duplicate_headers = HeaderMap::new();
        duplicate_headers.append(header::HOST, HeaderValue::from_static("127.0.0.1:4317"));
        duplicate_headers.append(header::HOST, HeaderValue::from_static("127.0.0.1:4317"));
        assert!(!is_loopback_host(&duplicate_headers));
    }

    #[tokio::test]
    async fn discover_is_stateless_and_advertises_tools() {
        let (router, token) = gateway();
        let response = router
            .oneshot(request(&token, "server/discover", json!({})))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert!(response.headers().get("mcp-session-id").is_none());
        let payload = response_json(response).await;
        assert_eq!(
            payload["result"]["supportedVersions"][0],
            MCP_PROTOCOL_VERSION
        );
        assert_eq!(
            payload["result"]["capabilities"]["tools"],
            json!({"listChanged": false})
        );
    }

    #[tokio::test]
    async fn developer_http_drops_idless_tool_notifications_before_execution() {
        let directory = tempfile::tempdir().unwrap();
        let token = RuntimeToken::load_or_create(directory.path().join("runtime.token")).unwrap();
        let token_string = token.expose_for_test().to_owned();
        let calls = Arc::new(AtomicUsize::new(0));
        let router = McpGateway::new(token, CountingExecutor(calls.clone())).router();

        let request = request(
            &token_string,
            "tools/call",
            json!({"name": "calculator.evaluate", "arguments": {"source": "1 + 1"}}),
        );
        let (parts, body) = request.into_parts();
        let body = axum::body::to_bytes(body, usize::MAX).await.unwrap();
        let mut payload: Value = serde_json::from_slice(&body).unwrap();
        payload.as_object_mut().unwrap().remove("id");
        let request = Request::from_parts(parts, Body::from(payload.to_string()));

        let response = router.oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::ACCEPTED);
        assert_eq!(calls.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn tools_list_advertises_the_current_core_profile() {
        let (router, token) = gateway();
        let response = router
            .oneshot(request(&token, "tools/list", json!({})))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);

        let payload = response_json(response).await;
        let reference = payload["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|tool| tool["name"] == "calculator.reference")
            .unwrap();
        assert_eq!(reference["inputSchema"]["type"], "object");
        assert_eq!(
            reference["inputSchema"]["additionalProperties"],
            json!(false)
        );
        assert_eq!(
            reference["outputSchema"]["required"],
            json!(["ok", "reference"])
        );

        let session_open = payload["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|tool| tool["name"] == "session.open")
            .unwrap();
        let profile = &session_open["inputSchema"]["properties"]["profile"];
        assert_eq!(profile["default"], PROFILE_ID);
        assert_eq!(profile["enum"], json!([PROFILE_ID]));

        let calculator = payload["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|tool| tool["name"] == "calculator.evaluate")
            .unwrap();
        assert_eq!(
            calculator["inputSchema"]["properties"]["settings"]["type"],
            "object"
        );
        assert_eq!(
            calculator["inputSchema"]["properties"]["temporal_context"]["type"],
            "object"
        );
        assert!(
            calculator["inputSchema"]["properties"]["source"]["description"]
                .as_str()
                .unwrap()
                .contains("20 divided by 4")
        );
        assert!(
            calculator["inputSchema"]["properties"]["source"]["description"]
                .as_str()
                .unwrap()
                .contains("what does 1 kg equal in g?")
        );
        assert_eq!(
            calculator["outputSchema"]["properties"]["input_interpretations"]["type"],
            "array"
        );
        let singular_interpretation =
            &calculator["outputSchema"]["properties"]["input_interpretation"]["properties"];
        assert_eq!(
            singular_interpretation["confidence"]["enum"],
            json!(["exact", "high", "best_effort"])
        );
        assert_eq!(
            singular_interpretation["ignored_fragments"]["type"],
            "array"
        );
        assert!(
            singular_interpretation["ignored_fragments"]["description"]
                .as_str()
                .unwrap()
                .contains("best-effort")
        );
        let statement_interpretation = &calculator["outputSchema"]["properties"]["input_interpretations"]
            ["items"]["properties"];
        assert_eq!(
            statement_interpretation["confidence"]["enum"],
            json!(["exact", "high", "best_effort"])
        );
        assert_eq!(
            statement_interpretation["ignored_fragments"]["type"],
            "array"
        );
        assert_eq!(
            calculator["outputSchema"]["properties"]["diagnostics"]["items"]["properties"]["suggestions"]
                ["type"],
            "array"
        );

        let notebook_evaluate = payload["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|tool| tool["name"] == "notebook.evaluate")
            .unwrap();
        assert_eq!(
            notebook_evaluate["inputSchema"]["properties"]["temporal_context"]["type"],
            "object"
        );
    }

    #[tokio::test]
    async fn calculator_reference_is_available_to_authenticated_stateless_clients() {
        let (router, token) = production_gateway().await;
        let response = router
            .oneshot(request(
                &token,
                "tools/call",
                json!({"name": "calculator.reference", "arguments": {}}),
            ))
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::OK);
        let payload = response_json(response).await;
        assert_eq!(payload["result"]["isError"], false);
        let reference = &payload["result"]["structuredContent"]["reference"];
        assert_eq!(reference["profile_id"], PROFILE_ID);
        assert!(
            reference["functions"]
                .as_array()
                .is_some_and(|items| !items.is_empty())
        );
        assert!(
            reference["places"]
                .as_array()
                .is_some_and(|items| !items.is_empty())
        );
    }

    #[tokio::test]
    async fn rejects_missing_bearer_token() {
        let (router, token) = gateway();
        let mut request = request(&token, "tools/list", json!({}));
        request.headers_mut().remove(header::AUTHORIZATION);
        let response = router.oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(
            response.headers().get(header::WWW_AUTHENTICATE).unwrap(),
            "Bearer realm=\"sumsay\""
        );
    }

    #[tokio::test]
    async fn rejects_header_body_method_mismatch() {
        let (router, token) = gateway();
        let mut request = request(&token, "tools/list", json!({}));
        request.headers_mut().insert(
            HEADER_MCP_METHOD,
            HeaderValue::from_static("server/discover"),
        );
        let response = router.oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        let payload = response_json(response).await;
        assert_eq!(payload["error"]["code"], MCP_ERROR_HEADER_MISMATCH);
    }

    #[tokio::test]
    async fn tools_call_preserves_blank_line_padded_questions_in_structured_arguments() {
        let (router, token) = gateway();
        let response = router
            .oneshot(request(
                &token,
                "tools/call",
                json!({
                    "name": "calculator.evaluate",
                    "arguments": {"source": "what is the conversion for 1 kg to g?\n\n"}
                }),
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let payload = response_json(response).await;
        assert_eq!(
            payload["result"]["structuredContent"]["tool"],
            "calculator.evaluate"
        );
        assert_eq!(
            payload["result"]["structuredContent"]["arguments"]["source"],
            "what is the conversion for 1 kg to g?\n\n"
        );
        assert_eq!(payload["result"]["isError"], false);
    }

    #[tokio::test]
    async fn authenticated_mcp_evaluates_typed_collections_and_statistics() {
        let (router, token) = production_gateway().await;

        let range_response = router
            .clone()
            .oneshot(request(
                &token,
                "tools/call",
                json!({
                    "name": "calculator.evaluate",
                    "arguments": {"source": "range(1, 5)"},
                }),
            ))
            .await
            .unwrap();
        assert_eq!(range_response.status(), StatusCode::OK);
        let range_payload = response_json(range_response).await;
        let range = &range_payload["result"]["structuredContent"];
        assert_eq!(range_payload["result"]["isError"], false);
        assert_eq!(range["ok"], true);
        assert_eq!(range["canonical"], "[1, 2, 3, 4, 5]");
        assert_eq!(range["value"]["kind"], "list");
        assert_eq!(range["value"]["values"].as_array().unwrap().len(), 5);

        let statistic_response = router
            .clone()
            .oneshot(request(
                &token,
                "tools/call",
                json!({
                    "name": "calculator.evaluate",
                    "arguments": {"source": "median([1, 4, 9, 16])"},
                }),
            ))
            .await
            .unwrap();
        assert_eq!(statistic_response.status(), StatusCode::OK);
        let statistic_payload = response_json(statistic_response).await;
        let statistic = &statistic_payload["result"]["structuredContent"];
        assert_eq!(statistic_payload["result"]["isError"], false);
        assert_eq!(statistic["ok"], true);
        assert_eq!(statistic["canonical"], "6.5");

        let supplied_list = serde_json::to_value(sumsay_core::Value::list(vec![
            sumsay_core::Value::integer(1_i64),
            sumsay_core::Value::integer(2_i64),
            sumsay_core::Value::integer(3_i64),
        ]))
        .expect("a typed list must serialize for a calculator.evaluate request");
        let variable_response = router
            .oneshot(request(
                &token,
                "tools/call",
                json!({
                    "name": "calculator.evaluate",
                    "arguments": {
                        "source": "sum(readings)",
                        "variables": {"readings": supplied_list},
                    },
                }),
            ))
            .await
            .unwrap();
        assert_eq!(variable_response.status(), StatusCode::OK);
        let variable_payload = response_json(variable_response).await;
        let variable_result = &variable_payload["result"]["structuredContent"];
        assert_eq!(variable_payload["result"]["isError"], false);
        assert_eq!(variable_result["ok"], true);
        assert_eq!(variable_result["canonical"], "6");
    }

    #[tokio::test]
    async fn tools_call_exposes_v4_best_effort_interpretation_metadata() {
        let (router, token) = production_gateway().await;
        let response = router
            .oneshot(request(
                &token,
                "tools/call",
                json!({
                    "name": "calculator.evaluate",
                    "arguments": {
                        "source": "could you please tell me what is the convertion for 1 kg into g?"
                    }
                }),
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);

        let payload = response_json(response).await;
        let output = &payload["result"]["structuredContent"];
        assert_eq!(payload["result"]["isError"], false);
        assert_eq!(output["display"], "1000 g");
        assert_eq!(
            output["input_interpretation"]["normalized_source"],
            "1 kg to g"
        );
        assert_eq!(output["input_interpretation"]["confidence"], "high");
        assert_eq!(
            output["input_interpretation"]["corrections"][0]["replacement"],
            "conversion"
        );
        assert_eq!(
            output["input_interpretation"]["corrections"][0]["original"],
            "convertion"
        );
    }

    #[tokio::test]
    async fn tools_call_exposes_corrected_operator_metadata_without_rewriting_a_binding() {
        let (router, token) = production_gateway().await;

        let corrected = router
            .clone()
            .oneshot(request(
                &token,
                "tools/call",
                json!({
                    "name": "calculator.evaluate",
                    "arguments": {"source": "20 divied by 4"}
                }),
            ))
            .await
            .unwrap();
        assert_eq!(corrected.status(), StatusCode::OK);
        let corrected_payload = response_json(corrected).await;
        let corrected_output = &corrected_payload["result"]["structuredContent"];
        assert_eq!(corrected_payload["result"]["isError"], false);
        assert_eq!(corrected_output["display"], "5");
        assert_eq!(
            corrected_output["input_interpretation"]["normalized_source"],
            "20 / 4"
        );
        assert_eq!(
            corrected_output["input_interpretation"]["rules"],
            json!(["division_divided_by"])
        );
        assert_eq!(
            corrected_output["input_interpretation"]["corrections"][0]["original"],
            "divied"
        );
        assert_eq!(
            corrected_output["input_interpretation"]["corrections"][0]["replacement"],
            "divided"
        );

        let binding = router
            .oneshot(request(
                &token,
                "tools/call",
                json!({
                    "name": "calculator.evaluate",
                    "arguments": {"source": "divied = 20\ndivied"}
                }),
            ))
            .await
            .unwrap();
        assert_eq!(binding.status(), StatusCode::OK);
        let binding_payload = response_json(binding).await;
        let binding_output = &binding_payload["result"]["structuredContent"];
        assert_eq!(binding_payload["result"]["isError"], false);
        assert_eq!(binding_output["display"], "20");
        assert!(binding_output["input_interpretation"].is_null());
        assert!(binding_output["input_interpretations"].is_null());
    }

    #[tokio::test]
    async fn ui_assets_are_private_no_store_and_never_include_the_bearer_token() {
        let (router, token) = gateway();
        for (path, content_type) in [
            ("/ui", "text/html; charset=utf-8"),
            ("/ui/app.css", "text/css; charset=utf-8"),
            ("/ui/app.js", "application/javascript; charset=utf-8"),
        ] {
            let response = router
                .clone()
                .oneshot(ui_request(path, "127.0.0.1:4317"))
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK, "{path}");
            assert_eq!(
                response.headers().get(header::CONTENT_TYPE).unwrap(),
                content_type
            );
            assert_eq!(
                response.headers().get(header::CACHE_CONTROL).unwrap(),
                "no-store"
            );
            assert!(
                response
                    .headers()
                    .get("content-security-policy")
                    .unwrap()
                    .to_str()
                    .unwrap()
                    .contains("default-src 'none'")
            );
            assert_eq!(response.headers().get("x-frame-options").unwrap(), "DENY");
            assert!(!response_text(response).await.contains(&token), "{path}");
        }

        let invalid_host = router
            .oneshot(ui_request("/ui", "localhost:4317"))
            .await
            .unwrap();
        assert_eq!(invalid_host.status(), StatusCode::BAD_REQUEST);
        assert!(UI_HTML.contains("Interpreted as"));
        assert!(UI_HTML.contains("id=\"interpretation-section\""));
        assert!(UI_HTML.contains("id=\"guide\""));
        assert!(UI_HTML.contains("id=\"clear\""));
        assert!(!UI_HTML.contains("Use top-level newlines or semicolons"));
        assert!(!UI_HTML.contains("Quick starts"));
        assert!(UI_JAVASCRIPT.contains("canonical_source"));
        assert!(UI_JAVASCRIPT.contains("calculator.reference"));
        assert!(UI_JAVASCRIPT.contains("void loadGuide()"));
        assert!(!UI_JAVASCRIPT.contains("innerHTML"));
    }

    #[tokio::test]
    async fn ui_session_uses_a_scoped_http_only_cookie_and_rejects_untrusted_origins() {
        let (router, token) = gateway();
        let response = router
            .clone()
            .oneshot(ui_session_request(
                "127.0.0.1:4317",
                "http://127.0.0.1:4317",
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::NO_CONTENT);
        assert_eq!(
            response.headers().get(header::CACHE_CONTROL).unwrap(),
            "no-store"
        );
        let set_cookie = response
            .headers()
            .get(header::SET_COOKIE)
            .unwrap()
            .to_str()
            .unwrap();
        assert!(set_cookie.starts_with("sumsay_ui_session="));
        assert!(set_cookie.contains("; Path=/mcp;"));
        assert!(set_cookie.contains("; HttpOnly;"));
        assert!(set_cookie.ends_with("SameSite=Strict"));
        assert!(!set_cookie.contains(&token));

        let wrong_origin = router
            .clone()
            .oneshot(ui_session_request(
                "127.0.0.1:4317",
                "https://attacker.invalid",
            ))
            .await
            .unwrap();
        assert_eq!(wrong_origin.status(), StatusCode::FORBIDDEN);

        let wrong_host = router
            .oneshot(ui_session_request(
                "localhost:4317",
                "http://127.0.0.1:4317",
            ))
            .await
            .unwrap();
        assert_eq!(wrong_host.status(), StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn browser_ui_session_can_call_calculator_without_the_bearer_token() {
        let (router, token) = gateway();
        let session = router
            .clone()
            .oneshot(ui_session_request(
                "127.0.0.1:4317",
                "http://127.0.0.1:4317",
            ))
            .await
            .unwrap();
        let cookie = cookie_pair(&session);

        let response = router
            .oneshot(browser_calculator_request(&token, Some(&cookie)))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let payload = response_json(response).await;
        assert_eq!(
            payload["result"]["structuredContent"]["tool"],
            "calculator.evaluate"
        );
        assert_eq!(
            payload["result"]["structuredContent"]["arguments"]["source"],
            "1 plus 2"
        );
    }

    #[tokio::test]
    async fn browser_ui_session_can_load_the_read_only_calculator_reference() {
        let (router, token) = production_gateway().await;
        let session = router
            .clone()
            .oneshot(ui_session_request(
                "127.0.0.1:4317",
                "http://127.0.0.1:4317",
            ))
            .await
            .unwrap();
        let cookie = cookie_pair(&session);

        let response = router
            .oneshot(browser_tool_request(
                &token,
                Some(&cookie),
                "calculator.reference",
                json!({}),
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let payload = response_json(response).await;
        assert_eq!(payload["result"]["isError"], false);
        assert_eq!(
            payload["result"]["structuredContent"]["reference"]["profile_id"],
            PROFILE_ID
        );
    }

    #[tokio::test]
    async fn browser_ui_mcp_response_uses_concise_datetime_display_and_preserves_exact_value() {
        let (router, token) = production_gateway().await;
        let session = router
            .clone()
            .oneshot(ui_session_request(
                "127.0.0.1:4317",
                "http://127.0.0.1:4317",
            ))
            .await
            .unwrap();
        let cookie = cookie_pair(&session);

        let response = router
            .oneshot(browser_calculator_request_with_source(
                &token,
                Some(&cookie),
                "datetime(\"2026-08-06T06:09:16.1031507Z\", \"Asia/Kolkata\")",
            ))
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::OK);
        let payload = response_json(response).await;
        let evaluation = &payload["result"]["structuredContent"];
        assert_eq!(
            evaluation["display"],
            "06 Aug 2026, 11:39 AM (Asia/Kolkata)"
        );
        assert_eq!(evaluation["canonical"], "2026-08-06T06:09:16.1031507Z");
        assert_eq!(evaluation["value"]["kind"], "date_time");
        assert_eq!(evaluation["value"]["value"]["nanosecond"], 103_150_700);
        assert_eq!(evaluation["value"]["value"]["time_zone"], "Asia/Kolkata");
        assert!(UI_JAVASCRIPT.contains("setText(displayValue, structured.display)"));
    }

    #[tokio::test]
    async fn browser_requests_require_a_valid_cookie_even_if_they_present_a_bearer_token() {
        let (router, token) = gateway();
        let missing_cookie = router
            .clone()
            .oneshot(browser_calculator_request(&token, None))
            .await
            .unwrap();
        assert_eq!(missing_cookie.status(), StatusCode::FORBIDDEN);

        let mut forged_cookie =
            browser_calculator_request(&token, Some("sumsay_ui_session=forged"));
        forged_cookie.headers_mut().insert(
            header::AUTHORIZATION,
            HeaderValue::try_from(format!("Bearer {token}")).unwrap(),
        );
        let response = router.oneshot(forged_cookie).await.unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn rejects_cross_origin_local_browser_request() {
        let (router, token) = gateway();
        let mut request = request(&token, "tools/list", json!({}));
        request.headers_mut().insert(
            header::ORIGIN,
            HeaderValue::from_static("https://attacker.invalid"),
        );
        let response = router.oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn does_not_offer_cors_preflight_for_the_mcp_endpoint() {
        let (router, _) = gateway();
        let response = router
            .oneshot(
                Request::builder()
                    .method("OPTIONS")
                    .uri("/mcp")
                    .header(header::HOST, "127.0.0.1:4317")
                    .header(header::ORIGIN, "https://attacker.invalid")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::METHOD_NOT_ALLOWED);
        assert!(
            response
                .headers()
                .get("access-control-allow-origin")
                .is_none()
        );
    }
}
