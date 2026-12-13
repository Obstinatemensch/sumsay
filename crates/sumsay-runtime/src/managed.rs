//! Private, Runtime-owned stdio transport for SumSay.
//!
//! This module is intentionally not a general remote MCP transport. The
//! future Local Agent Runtime starts this process with private stdin/stdout
//! pipes, writes one bootstrap record first, and then sends newline-delimited
//! MCP JSON-RPC messages. The bootstrap secret never becomes an environment
//! variable, a file, an HTTP header, or a model-visible tool argument.

use std::{
    collections::HashMap,
    fmt,
    sync::Mutex,
    time::{SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result, bail};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader, BufWriter};

use crate::{
    InstanceLock, RuntimeConfig, RuntimePaths, ToolExecutor,
    mcp::{self, JsonRpcRequest, ManagedCaller, ToolExecutionContext},
};

const MANAGED_BOOTSTRAP_VERSION: u8 = 1;
const MANAGED_INVOCATION_PROOF_VERSION: u8 = 1;
const MAX_MANAGED_LINE_BYTES: usize = 128 * 1024;
const MAX_INVOCATION_LIFETIME_MS: u64 = 60_000;
const MAX_CONSUMED_NONCES: usize = 4_096;
const MANAGED_INVOCATION_ERROR: i32 = -32050;
const MANAGED_INVOCATION_ERROR_MESSAGE: &str =
    "missing, invalid, expired, or replayed local invocation proof";

/// The private metadata key used only between the future Local Agent Runtime
/// and a managed SumSay child process.
pub const MANAGED_INVOCATION_PROOF_META_KEY: &str = "com.sumsay.local/invocationProof";

/// An opaque 32-byte secret supplied in the first inherited stdin record.
///
/// The parent creates it per child process. It must never be persisted,
/// inherited through environment variables, or written to stdout/stderr.
#[derive(Clone)]
pub struct ManagedBootstrapSecret([u8; 32]);

impl ManagedBootstrapSecret {
    /// Generates a fresh canonical 32-byte bootstrap secret.
    pub fn generate() -> Result<Self> {
        let mut bytes = [0_u8; 32];
        getrandom::fill(&mut bytes)
            .map_err(|error| anyhow::anyhow!("generate managed bootstrap secret: {error}"))?;
        Ok(Self(bytes))
    }

    /// Parses the canonical unpadded base64url representation of exactly 32
    /// bytes. This rejects non-canonical text to avoid silently accepting
    /// alternate secret encodings on the parent/child boundary.
    pub fn parse(encoded: &str) -> Result<Self> {
        if encoded.len() != 43
            || !encoded
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
        {
            bail!("managed bootstrap secret must be a canonical 32-byte base64url value");
        }
        let bytes = URL_SAFE_NO_PAD
            .decode(encoded)
            .context("decode managed bootstrap secret")?;
        let bytes: [u8; 32] = bytes.try_into().map_err(|_| {
            anyhow::anyhow!("managed bootstrap secret must contain exactly 32 bytes")
        })?;
        let secret = Self(bytes);
        if secret.encoded().as_bytes().ct_eq(encoded.as_bytes()).into() {
            Ok(secret)
        } else {
            bail!("managed bootstrap secret is not canonically encoded")
        }
    }

    /// Returns the canonical bootstrap value for the first private stdin line.
    #[must_use]
    pub fn encoded(&self) -> String {
        URL_SAFE_NO_PAD.encode(self.0)
    }

    /// Produces the exact first stdin record accepted by managed mode.
    #[must_use]
    pub fn bootstrap_record(&self) -> Value {
        json!({
            "sumsay_managed_bootstrap": {
                "version": MANAGED_BOOTSTRAP_VERSION,
                "secret": self.encoded()
            }
        })
    }
}

impl fmt::Debug for ManagedBootstrapSecret {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("ManagedBootstrapSecret(<redacted>)")
    }
}

/// Local agent identity and task data covered by a managed invocation proof.
///
/// These fields are intentionally evidence for the provider's local audit and
/// isolation checks. They are not cloud credentials and do not grant any
/// capability by themselves.
#[derive(Clone, Debug)]
pub struct InvocationClaims {
    pub user_subject: String,
    pub device_id: String,
    pub agent_instance_id: String,
    pub task_id: String,
    pub capability_id: String,
    pub tool_call_id: String,
    pub nonce: String,
    pub expires_at_ms: u64,
}

/// A signed, short-lived invocation proof appended by the Local Agent Runtime
/// to MCP request metadata in managed mode.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManagedInvocationProof {
    version: u8,
    user_subject: String,
    device_id: String,
    agent_instance_id: String,
    task_id: String,
    capability_id: String,
    tool_call_id: String,
    nonce: String,
    expires_at_ms: u64,
    method: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    tool_name: Option<String>,
    arguments_sha256: String,
    signature: String,
}

impl ManagedInvocationProof {
    /// Creates a proof for one exact MCP method, tool, and canonical arguments
    /// value. The parent must use a new nonce for every invocation.
    pub fn issue(
        secret: &ManagedBootstrapSecret,
        claims: InvocationClaims,
        method: impl Into<String>,
        tool_name: Option<String>,
        arguments: &Value,
    ) -> Result<Self> {
        validate_claims(&claims)?;
        let method = method.into();
        validate_identifier("method", &method)?;
        if let Some(name) = tool_name.as_deref() {
            validate_identifier("tool_name", name)?;
        }
        let mut proof = Self {
            version: MANAGED_INVOCATION_PROOF_VERSION,
            user_subject: claims.user_subject,
            device_id: claims.device_id,
            agent_instance_id: claims.agent_instance_id,
            task_id: claims.task_id,
            capability_id: claims.capability_id,
            tool_call_id: claims.tool_call_id,
            nonce: claims.nonce,
            expires_at_ms: claims.expires_at_ms,
            method,
            tool_name,
            arguments_sha256: hash_value(arguments),
            signature: String::new(),
        };
        proof.signature = sign(secret, &proof);
        Ok(proof)
    }

    /// Generates a canonical random nonce suitable for a single proof.
    pub fn generate_nonce() -> Result<String> {
        let mut bytes = [0_u8; 24];
        getrandom::fill(&mut bytes)
            .map_err(|error| anyhow::anyhow!("generate managed invocation nonce: {error}"))?;
        Ok(URL_SAFE_NO_PAD.encode(bytes))
    }
}

/// Owns the local state directory in managed stdio mode without creating a
/// developer bearer token or opening any TCP listener.
#[derive(Debug)]
pub struct ManagedStdioRuntime {
    config: RuntimeConfig,
    _lock: InstanceLock,
}

impl ManagedStdioRuntime {
    /// Validates local state, acquires exclusive ownership, and deliberately
    /// does not create `runtime.token`.
    pub fn prepare(config: RuntimeConfig) -> Result<Self> {
        config.validate()?;
        let lock = InstanceLock::acquire(&config.paths.lock_path)?;
        Ok(Self {
            config,
            _lock: lock,
        })
    }

    #[must_use]
    pub fn paths(&self) -> &RuntimePaths {
        &self.config.paths
    }

    /// Serves the managed private stdio channel until the parent closes stdin.
    pub async fn serve<E>(self, executor: E) -> Result<()>
    where
        E: ToolExecutor,
    {
        serve_managed_stdio(tokio::io::stdin(), tokio::io::stdout(), executor).await
    }
}

/// Runs the private managed transport over supplied parent/child pipes.
///
/// This is public for a future Local Agent Runtime's integration tests; normal
/// callers should launch `sumsay-runtime managed-stdio` instead.
pub async fn serve_managed_stdio<R, W, E>(reader: R, writer: W, executor: E) -> Result<()>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
    E: ToolExecutor,
{
    let mut reader = BufReader::new(reader);
    let mut writer = BufWriter::new(writer);
    let secret = read_bootstrap(&mut reader).await?;
    let verifier = InvocationVerifier::new(secret);

    while let Some(line) = read_line(&mut reader).await? {
        if line.is_empty() {
            write_json_line(
                &mut writer,
                &mcp::jsonrpc_error_value(Value::Null, -32700, "invalid JSON-RPC payload"),
            )
            .await?;
            continue;
        }

        let raw: Value = match serde_json::from_slice(&line) {
            Ok(raw) => raw,
            Err(_) => {
                write_json_line(
                    &mut writer,
                    &mcp::jsonrpc_error_value(Value::Null, -32700, "invalid JSON-RPC payload"),
                )
                .await?;
                continue;
            }
        };
        let id = raw.get("id").cloned().unwrap_or(Value::Null);
        let request: JsonRpcRequest = match serde_json::from_value(raw) {
            Ok(request) => request,
            Err(_) => {
                write_json_line(
                    &mut writer,
                    &mcp::jsonrpc_error_value(id, -32600, "invalid JSON-RPC request"),
                )
                .await?;
                continue;
            }
        };

        // Notifications must never perform a local tool action. A managed
        // caller must use a request ID so the Runtime can retain a result and
        // audit record for every potential execution.
        if request.id.is_none() {
            continue;
        }

        let Some(caller) = verifier.verify(&request) else {
            write_json_line(
                &mut writer,
                &mcp::jsonrpc_error_value(
                    id,
                    MANAGED_INVOCATION_ERROR,
                    MANAGED_INVOCATION_ERROR_MESSAGE,
                ),
            )
            .await?;
            continue;
        };

        let context = ToolExecutionContext::Managed(caller);
        if let Some(response) = mcp::dispatch_stdio_request(&executor, &context, request).await {
            write_json_line(&mut writer, &response).await?;
        }
    }

    writer.flush().await.context("flush managed stdio output")
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct BootstrapRecord {
    sumsay_managed_bootstrap: BootstrapPayload,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct BootstrapPayload {
    version: u8,
    secret: String,
}

async fn read_bootstrap<R>(reader: &mut BufReader<R>) -> Result<ManagedBootstrapSecret>
where
    R: AsyncRead + Unpin,
{
    let line = read_line(reader)
        .await?
        .context("managed SumSay provider requires a bootstrap record as its first stdin line")?;
    let record: BootstrapRecord = serde_json::from_slice(&line)
        .context("managed SumSay bootstrap record must be valid JSON")?;
    if record.sumsay_managed_bootstrap.version != MANAGED_BOOTSTRAP_VERSION {
        bail!("unsupported managed SumSay bootstrap version")
    }
    ManagedBootstrapSecret::parse(&record.sumsay_managed_bootstrap.secret)
}

async fn read_line<R>(reader: &mut BufReader<R>) -> Result<Option<Vec<u8>>>
where
    R: AsyncRead + Unpin,
{
    let mut line = Vec::new();
    let count = reader
        .read_until(b'\n', &mut line)
        .await
        .context("read managed stdio input")?;
    if count == 0 {
        return Ok(None);
    }
    if line.len() > MAX_MANAGED_LINE_BYTES {
        bail!("managed stdio input line exceeds the maximum allowed size")
    }
    if line.last() == Some(&b'\n') {
        line.pop();
    }
    if line.last() == Some(&b'\r') {
        line.pop();
    }
    Ok(Some(line))
}

async fn write_json_line<W>(writer: &mut BufWriter<W>, value: &Value) -> Result<()>
where
    W: AsyncWrite + Unpin,
{
    let bytes = serde_json::to_vec(value).context("serialize managed JSON-RPC response")?;
    writer
        .write_all(&bytes)
        .await
        .context("write managed JSON-RPC response")?;
    writer
        .write_all(b"\n")
        .await
        .context("terminate managed JSON-RPC response")?;
    writer
        .flush()
        .await
        .context("flush managed JSON-RPC response")
}

#[derive(Debug)]
struct InvocationVerifier {
    secret: ManagedBootstrapSecret,
    consumed_nonces: Mutex<HashMap<String, u64>>,
}

impl InvocationVerifier {
    fn new(secret: ManagedBootstrapSecret) -> Self {
        Self {
            secret,
            consumed_nonces: Mutex::new(HashMap::new()),
        }
    }

    fn verify(&self, request: &JsonRpcRequest) -> Option<ManagedCaller> {
        let proof = request
            .params
            .get("_meta")
            .and_then(Value::as_object)
            .and_then(|meta| meta.get(MANAGED_INVOCATION_PROOF_META_KEY))
            .and_then(|value| {
                serde_json::from_value::<ManagedInvocationProof>(value.clone()).ok()
            })?;

        let Ok((tool_name, arguments)) = request_binding(request) else {
            return None;
        };
        if proof.version != MANAGED_INVOCATION_PROOF_VERSION
            || proof.method != request.method
            || proof.tool_name.as_deref() != tool_name.as_deref()
            || !bool::from(
                proof
                    .arguments_sha256
                    .as_bytes()
                    .ct_eq(hash_value(&arguments).as_bytes()),
            )
            || !validate_proof_fields(&proof)
        {
            return None;
        }

        let now = now_ms();
        if proof.expires_at_ms <= now
            || proof.expires_at_ms > now.saturating_add(MAX_INVOCATION_LIFETIME_MS)
        {
            return None;
        }
        let Ok(signature) = URL_SAFE_NO_PAD.decode(&proof.signature) else {
            return None;
        };
        let Ok(mut mac) = Hmac::<Sha256>::new_from_slice(&self.secret.0) else {
            return None;
        };
        mac.update(&signed_payload(&proof));
        if mac.verify_slice(&signature).is_err() {
            return None;
        }

        let Ok(mut nonces) = self.consumed_nonces.lock() else {
            return None;
        };
        nonces.retain(|_, expires_at_ms| *expires_at_ms > now);
        if nonces.contains_key(&proof.nonce) || nonces.len() >= MAX_CONSUMED_NONCES {
            return None;
        }
        nonces.insert(proof.nonce, proof.expires_at_ms);
        Some(ManagedCaller::new(
            proof.user_subject,
            proof.device_id,
            proof.agent_instance_id,
            proof.task_id,
        ))
    }
}

fn request_binding(request: &JsonRpcRequest) -> Result<(Option<String>, Value)> {
    match request.method.as_str() {
        "server/discover" | "tools/list" => Ok((None, Value::Object(Map::new()))),
        "tools/call" => {
            let tool_name = request
                .params
                .get("name")
                .and_then(Value::as_str)
                .context("tools/call requires a name")?;
            let arguments = request
                .params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| Value::Object(Map::new()));
            if !arguments.is_object() {
                bail!("tools/call arguments must be an object")
            }
            Ok((Some(tool_name.to_owned()), arguments))
        }
        _ => bail!("unsupported MCP method"),
    }
}

fn sign(secret: &ManagedBootstrapSecret, proof: &ManagedInvocationProof) -> String {
    let mut mac = Hmac::<Sha256>::new_from_slice(&secret.0)
        .expect("HMAC-SHA-256 accepts a fixed 32-byte key");
    mac.update(&signed_payload(proof));
    URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes())
}

#[derive(Serialize)]
struct SignedProof<'a> {
    version: u8,
    user_subject: &'a str,
    device_id: &'a str,
    agent_instance_id: &'a str,
    task_id: &'a str,
    capability_id: &'a str,
    tool_call_id: &'a str,
    nonce: &'a str,
    expires_at_ms: u64,
    method: &'a str,
    tool_name: Option<&'a str>,
    arguments_sha256: &'a str,
}

fn signed_payload(proof: &ManagedInvocationProof) -> Vec<u8> {
    serde_json::to_vec(&SignedProof {
        version: proof.version,
        user_subject: &proof.user_subject,
        device_id: &proof.device_id,
        agent_instance_id: &proof.agent_instance_id,
        task_id: &proof.task_id,
        capability_id: &proof.capability_id,
        tool_call_id: &proof.tool_call_id,
        nonce: &proof.nonce,
        expires_at_ms: proof.expires_at_ms,
        method: &proof.method,
        tool_name: proof.tool_name.as_deref(),
        arguments_sha256: &proof.arguments_sha256,
    })
    .expect("managed invocation proof payload must serialize")
}

fn validate_claims(claims: &InvocationClaims) -> Result<()> {
    for (name, value) in [
        ("user_subject", &claims.user_subject),
        ("device_id", &claims.device_id),
        ("agent_instance_id", &claims.agent_instance_id),
        ("task_id", &claims.task_id),
        ("capability_id", &claims.capability_id),
        ("tool_call_id", &claims.tool_call_id),
        ("nonce", &claims.nonce),
    ] {
        validate_identifier(name, value)?;
    }
    Ok(())
}

fn validate_proof_fields(proof: &ManagedInvocationProof) -> bool {
    let claims = InvocationClaims {
        user_subject: proof.user_subject.clone(),
        device_id: proof.device_id.clone(),
        agent_instance_id: proof.agent_instance_id.clone(),
        task_id: proof.task_id.clone(),
        capability_id: proof.capability_id.clone(),
        tool_call_id: proof.tool_call_id.clone(),
        nonce: proof.nonce.clone(),
        expires_at_ms: proof.expires_at_ms,
    };
    validate_claims(&claims).is_ok()
        && validate_identifier("method", &proof.method).is_ok()
        && proof
            .tool_name
            .as_deref()
            .is_none_or(|name| validate_identifier("tool_name", name).is_ok())
        && proof.arguments_sha256.len() == 43
        && proof
            .arguments_sha256
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
        && proof.signature.len() == 43
        && proof
            .signature
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
}

fn validate_identifier(name: &str, value: &str) -> Result<()> {
    if value.is_empty() || value.len() > 512 || value.chars().any(char::is_control) {
        bail!("managed invocation {name} must be a non-empty bounded printable value")
    }
    Ok(())
}

fn hash_value(value: &Value) -> String {
    let mut hasher = Sha256::new();
    hasher.update(canonical_json(value));
    URL_SAFE_NO_PAD.encode(hasher.finalize())
}

/// Canonical JSON sufficient for a cross-runtime proof: objects are sorted by
/// key recursively, strings use JSON escaping, and no insignificant whitespace
/// is emitted.
fn canonical_json(value: &Value) -> Vec<u8> {
    fn append(value: &Value, out: &mut Vec<u8>) {
        match value {
            Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {
                out.extend_from_slice(
                    serde_json::to_string(value)
                        .expect("JSON scalar must serialize")
                        .as_bytes(),
                );
            }
            Value::Array(items) => {
                out.push(b'[');
                for (index, item) in items.iter().enumerate() {
                    if index > 0 {
                        out.push(b',');
                    }
                    append(item, out);
                }
                out.push(b']');
            }
            Value::Object(map) => {
                out.push(b'{');
                let mut entries = map.iter().collect::<Vec<_>>();
                entries.sort_unstable_by(|(left, _), (right, _)| left.cmp(right));
                for (index, (key, item)) in entries.into_iter().enumerate() {
                    if index > 0 {
                        out.push(b',');
                    }
                    out.extend_from_slice(
                        serde_json::to_string(key)
                            .expect("JSON object key must serialize")
                            .as_bytes(),
                    );
                    out.push(b':');
                    append(item, out);
                }
                out.push(b'}');
            }
        }
    }

    let mut out = Vec::new();
    append(value, &mut out);
    out
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .try_into()
        .unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use std::net::{IpAddr, Ipv4Addr, SocketAddr};
    use tokio::io::{AsyncWriteExt, duplex};

    use crate::{MCP_PROTOCOL_VERSION, McpToolOutput, ToolName, SumSayExecutor};

    #[derive(Debug)]
    struct FakeExecutor;

    #[async_trait]
    impl ToolExecutor for FakeExecutor {
        async fn execute(&self, tool: ToolName, arguments: Value) -> McpToolOutput {
            McpToolOutput::success(json!({"tool": tool.as_str(), "arguments": arguments}))
        }
    }

    #[test]
    fn managed_prepare_never_creates_a_developer_token() {
        let directory = tempfile::tempdir().unwrap();
        let runtime = ManagedStdioRuntime::prepare(RuntimeConfig {
            paths: RuntimePaths::from_data_dir(directory.path()),
            bind_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 4317),
        })
        .unwrap();
        assert!(!runtime.paths().token_path.exists());
    }

    #[test]
    fn bootstrap_secret_requires_a_canonical_32_byte_value() {
        let secret = ManagedBootstrapSecret::generate().unwrap();
        let encoded = secret.encoded();
        assert_eq!(encoded.len(), 43);
        assert_eq!(
            ManagedBootstrapSecret::parse(&encoded).unwrap().encoded(),
            encoded
        );
        assert!(ManagedBootstrapSecret::parse("not-a-secret").is_err());
    }

    #[test]
    fn managed_nonce_ledger_is_bounded_without_evicting_live_proofs() {
        let secret = ManagedBootstrapSecret::generate().unwrap();
        let verifier = InvocationVerifier::new(secret.clone());
        let arguments = json!({"source": "1"});
        for index in 0..MAX_CONSUMED_NONCES {
            let proof = ManagedInvocationProof::issue(
                &secret,
                claims(&format!("nonce-{index:08x}-abcdefghijklmnop")),
                "tools/call",
                Some("calculator.evaluate".to_owned()),
                &arguments,
            )
            .unwrap();
            let request: JsonRpcRequest =
                serde_json::from_value(request(index as u64, &arguments, &proof)).unwrap();
            assert!(verifier.verify(&request).is_some());
        }
        let overflow = ManagedInvocationProof::issue(
            &secret,
            claims("nonce-overflow-abcdefghijklmnop"),
            "tools/call",
            Some("calculator.evaluate".to_owned()),
            &arguments,
        )
        .unwrap();
        let overflow_request: JsonRpcRequest =
            serde_json::from_value(request(99_999, &arguments, &overflow)).unwrap();
        assert!(verifier.verify(&overflow_request).is_none());
    }

    #[tokio::test]
    async fn managed_stdio_accepts_a_proven_call_and_rejects_replay_or_argument_tampering() {
        let secret = ManagedBootstrapSecret::generate().unwrap();
        let arguments = json!({"source": "20 divided by 4"});
        let proof = ManagedInvocationProof::issue(
            &secret,
            claims("nonce-abcdefghijklmnop"),
            "tools/call",
            Some("calculator.evaluate".to_owned()),
            &arguments,
        )
        .unwrap();

        let (client, server) = duplex(64 * 1024);
        let (server_reader, server_writer) = tokio::io::split(server);
        let task = tokio::spawn(serve_managed_stdio(
            server_reader,
            server_writer,
            FakeExecutor,
        ));
        let (client_reader, mut client_writer) = tokio::io::split(client);
        let mut responses = BufReader::new(client_reader);

        write_value_line(&mut client_writer, &secret.bootstrap_record()).await;
        write_value_line(&mut client_writer, &request(1, &arguments, &proof)).await;
        let first = read_value_line(&mut responses).await;
        assert_eq!(
            first["result"]["structuredContent"]["tool"],
            "calculator.evaluate"
        );

        // The same nonce/proof cannot be replayed, even with byte-identical
        // arguments. A changed argument value is also rejected before dispatch.
        write_value_line(&mut client_writer, &request(2, &arguments, &proof)).await;
        let replay = read_value_line(&mut responses).await;
        assert_eq!(replay["error"]["code"], MANAGED_INVOCATION_ERROR);

        write_value_line(
            &mut client_writer,
            &request(3, &json!({"source": "2 + 2"}), &proof),
        )
        .await;
        let tampered = read_value_line(&mut responses).await;
        assert_eq!(tampered["error"]["code"], MANAGED_INVOCATION_ERROR);

        client_writer.shutdown().await.unwrap();
        drop(client_writer);
        drop(responses);
        task.await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn managed_stdio_binds_the_verified_caller_to_a_new_session() {
        let directory = tempfile::tempdir().unwrap();
        let store = sumsay_state::StateStore::open(directory.path())
            .await
            .unwrap();
        let secret = ManagedBootstrapSecret::generate().unwrap();
        let arguments = json!({});
        let proof = ManagedInvocationProof::issue(
            &secret,
            InvocationClaims {
                user_subject: "user-verified".to_owned(),
                device_id: "device-verified".to_owned(),
                agent_instance_id: "agent-verified".to_owned(),
                task_id: "task-verified".to_owned(),
                capability_id: "capability-verified".to_owned(),
                tool_call_id: "call-verified".to_owned(),
                nonce: "nonce-verified-abcdefghijkl".to_owned(),
                expires_at_ms: now_ms() + 30_000,
            },
            "tools/call",
            Some("session.open".to_owned()),
            &arguments,
        )
        .unwrap();

        let (client, server) = duplex(64 * 1024);
        let (server_reader, server_writer) = tokio::io::split(server);
        let task = tokio::spawn(serve_managed_stdio(
            server_reader,
            server_writer,
            SumSayExecutor::new(store.clone()),
        ));
        let (client_reader, mut client_writer) = tokio::io::split(client);
        let mut responses = BufReader::new(client_reader);

        write_value_line(&mut client_writer, &secret.bootstrap_record()).await;
        write_value_line(
            &mut client_writer,
            &json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "tools/call",
                "params": {
                    "name": "session.open",
                    "arguments": arguments,
                    "_meta": {
                        "io.modelcontextprotocol/protocolVersion": MCP_PROTOCOL_VERSION,
                        MANAGED_INVOCATION_PROOF_META_KEY: proof
                    }
                }
            }),
        )
        .await;
        let response = read_value_line(&mut responses).await;
        assert!(response.get("error").is_none());
        let session_id = response["result"]["structuredContent"]["session"]["id"]
            .as_str()
            .unwrap()
            .parse()
            .unwrap();

        client_writer.shutdown().await.unwrap();
        drop(client_writer);
        drop(responses);
        task.await.unwrap().unwrap();

        let owner = store
            .managed_session_owner(session_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(owner.user_subject, "user-verified");
        assert_eq!(owner.device_id, "device-verified");
        assert_eq!(owner.agent_instance_id, "agent-verified");
        assert_eq!(owner.task_id, "task-verified");
        store.shutdown().await.unwrap();
    }

    fn claims(nonce: &str) -> InvocationClaims {
        InvocationClaims {
            user_subject: "user-1".to_owned(),
            device_id: "device-1".to_owned(),
            agent_instance_id: "agent-1".to_owned(),
            task_id: "task-1".to_owned(),
            capability_id: "capability-1".to_owned(),
            tool_call_id: "call-1".to_owned(),
            nonce: nonce.to_owned(),
            expires_at_ms: now_ms() + 30_000,
        }
    }

    fn request(id: u64, arguments: &Value, proof: &ManagedInvocationProof) -> Value {
        json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": "tools/call",
            "params": {
                "name": "calculator.evaluate",
                "arguments": arguments,
                "_meta": {
                    "io.modelcontextprotocol/protocolVersion": MCP_PROTOCOL_VERSION,
                    MANAGED_INVOCATION_PROOF_META_KEY: proof
                }
            }
        })
    }

    async fn write_value_line<W>(writer: &mut W, value: &Value)
    where
        W: AsyncWrite + Unpin,
    {
        writer
            .write_all(serde_json::to_string(value).unwrap().as_bytes())
            .await
            .unwrap();
        writer.write_all(b"\n").await.unwrap();
        writer.flush().await.unwrap();
    }

    async fn read_value_line<R>(reader: &mut BufReader<R>) -> Value
    where
        R: AsyncRead + Unpin,
    {
        let mut line = String::new();
        reader.read_line(&mut line).await.unwrap();
        serde_json::from_str(&line).unwrap()
    }
}
