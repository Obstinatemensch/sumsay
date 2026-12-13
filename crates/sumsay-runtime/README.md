# SumSay runtime

`sumsay-runtime` owns SumSay's SQLite database and exposes its
calculator/notebook operations either as a Runtime-owned managed stdio provider
or through an explicit developer-only loopback HTTP tester.

## Managed stdio provider

`sumsay-runtime managed-stdio` is the production-oriented local-provider
mode. It uses newline-delimited JSON-RPC over the parent process's inherited
stdin/stdout pipes. Before any MCP message, the parent writes exactly one
private bootstrap record:

```json
{"sumsay_managed_bootstrap":{"version":1,"secret":"<43-char unpadded base64url encoding of 32 random bytes>"}}
```

The record is consumed once, receives no response, and is never persisted or
read from an environment variable. Managed mode never creates `runtime.token`,
never listens on TCP, and has no `/ui` or `/mcp/ui-session` routes.

For each later MCP request, the Local Agent Runtime appends
`_meta["com.sumsay.local/invocationProof"]`. It is an HMAC-SHA-256 proof using
the bootstrap secret and binds `user_subject`, `device_id`,
`agent_instance_id`, `task_id`, `capability_id`, `tool_call_id`, a unique nonce,
expiry, method, optional tool name, and a recursively canonical JSON argument
hash. The process rejects missing, malformed, expired, replayed, or
argument-mismatched proofs before dispatch. Notifications do not execute tools
in managed mode.

The future Local Agent Runtime is responsible for local authorization and user
approval. SumSay validates only this child-process transport boundary and does
not accept cloud tokens or cloud-issued approval fields.

When a managed `session.open` creates a new session, SumSay atomically stores
a non-secret owner tuple (`user_subject`, `device_id`, `agent_instance_id`, and
`task_id`) with it. Managed `session.open` for an existing handle,
`session.get`, and every notebook operation require an exact owner match. The
owner persists across restarts. Unowned legacy/developer sessions are rejected
by managed mode rather than adopted; the explicitly unmanaged developer HTTP
surface retains its original legacy access behavior.

## MCP profile

The runtime implements the stateless `2026-07-28` MCP request profile:

- `POST /mcp` accepts self-contained JSON-RPC 2.0 requests only.
- `MCP-Protocol-Version`, `Mcp-Method`, and (for `tools/call`) `Mcp-Name` are
  validated against the request body.
- `server/discover`, `tools/list`, and `tools/call` return JSON responses.
- No `initialize`, `notifications/initialized`, `Mcp-Session-Id`, SSE resume,
  or server-initiated requests are supported.
- Durable SumSay state is always explicit in tool arguments: `session_id`,
  `notebook_id`, and `expected_revision` where appropriate.

The crate depends on `rmcp` 2.2 for SDK alignment and future transport
integration. Its published Streamable HTTP service documentation remains
centred on the legacy session lifecycle, so the v1 runtime owns the modern
stateless envelope directly rather than accidentally creating protocol
sessions. This is a deliberate v1 limitation: subscriptions, prompts,
resources, and MCP task extensions are not exposed.

## Developer loopback tester and security model

`sumsay-runtime serve-dev` includes a calculator-only tester at `/ui`. It is
bundled into the runtime binary and makes ordinary stateless
`calculator.evaluate` MCP calls; it does not expose a second calculator API or
persist browser state. Its collapsed Guide requests the same local, read-only
`calculator.reference` MCP tool that is available to bearer-authenticated
developer clients.

The tester accepts a complete SumSay source program, including top-level
newline- or semicolon-separated assignments. Bindings are visible in the
result for that one request only; a later browser evaluation starts with no
variables, `ans`, or `prev` value. Use notebook MCP tools for durable ordered
cell evaluation.

The collapsed Guide includes the current collection surface: bracket lists,
inclusive `range(start, end[, step])` values (capped at 1,024 entries), and
deterministic collection functions. Statistics accept one flat list of
compatible numbers or non-affine linear quantities. `percentile` uses R-7;
`variance`/`stddev` are population statistics; and the explicit `sample_…`
variants use sample statistics. `mode` returns a list of tied repeated values,
or `[]` if no value repeats. The Guide is fetched only when opened and remains
in browser memory only.

The developer tester binds only to `127.0.0.1` or `::1`, validates `Host`, and
holds an exclusive `sumsay.lock` for its entire lifetime. Non-browser developer
MCP clients use the generated 256-bit URL-safe bearer token in `runtime.token`,
saved in the platform-local SumSay data directory (mode `0600` on Unix;
per-user app-data ACL inheritance on Windows). This token is intentionally
absent in managed stdio mode.

Opening `/ui` establishes a per-runtime `HttpOnly`, `SameSite=Strict` browser
session cookie scoped to `/mcp`; the bearer token is never included in HTML,
JavaScript, logs, or MCP results. Origin-bearing MCP calls are accepted only
from the runtime's exact canonical loopback UI origin with that valid browser
session. Other browser origins, invalid Hosts, and CORS preflights are
rejected.
