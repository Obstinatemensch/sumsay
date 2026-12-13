//! The local SumSay MCP runtime.
//!
//! The runtime is deliberately small: the calculation engine is pure, while
//! this crate owns the local process boundary, authentication, and MCP wire
//! protocol.  MCP itself is stateless; durable workspaces are addressed by the
//! explicit `session_id` and `notebook_id` tool arguments.

#![forbid(unsafe_code)]

pub mod config;
pub mod daemon;
pub mod executor;
pub mod managed;
pub mod mcp;
pub mod security;

pub use config::{RuntimeConfig, RuntimePaths};
pub use daemon::LoopbackRuntime;
pub use executor::SumSayExecutor;
pub use managed::{
    InvocationClaims, ManagedBootstrapSecret, ManagedInvocationProof, ManagedStdioRuntime,
};
pub use mcp::{
    ManagedCaller, McpGateway, McpToolOutput, ToolExecutionContext, ToolExecutor, ToolName,
    UiOrigin,
};
pub use security::{InstanceLock, RuntimeToken};

/// Backward-compatible name for the developer-only loopback runtime.
///
/// New integrations should use [`LoopbackRuntime`]. The managed provider mode
/// is [`ManagedStdioRuntime`], which does not create a reusable token file or
/// open an HTTP listener.
#[deprecated(note = "use LoopbackRuntime or ManagedStdioRuntime explicitly")]
pub type LocalRuntime = LoopbackRuntime;

/// MCP protocol version implemented by this runtime.
pub const MCP_PROTOCOL_VERSION: &str = "2026-07-28";
/// Stable server name advertised through `server/discover`.
pub const SERVER_NAME: &str = "sumsay";
