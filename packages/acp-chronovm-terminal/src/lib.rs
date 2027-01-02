//! Pure-Rust ChronoVM client-side Agent Client Protocol (ACP) terminal &
//! filesystem dispatcher for
//! [Zed](https://github.com/agentclientprotocol/agent-client-protocol),
//! implementing the exact `client.rs` request/response types and the
//! [`AcpClientHandler`] trait on top of **ChronoVM** bare-metal AMD Zen 5 /
//! Linux 6.12 KVM microVMs.
//!
//! This is Pure-Rust crate #34 in the ChronoVM adapter family. It
//! re-declares a minimal, self-contained mirror of the upstream contract —
//! [`WriteTextFileRequest`], [`ReadTextFileRequest`],
//! [`CreateTerminalRequest`], [`TerminalOutputRequest`],
//! [`WaitForTerminalExitRequest`], [`KillTerminalRequest`],
//! [`ReleaseTerminalRequest`], the [`AgentRequest`] enum, the
//! [`ClientResponse`] enum and the [`AcpClientHandler`] trait — so
//! downstream code can depend on this single crate without pulling in the
//! whole ACP workspace.
//!
//! ```ignore
//! #[async_trait]
//! pub trait AcpClientHandler: Send + Sync {
//!     async fn handle_request(
//!         &self,
//!         req: AgentRequest,
//!     ) -> Result<ClientResponse, Error>;
//! }
//! ```
//!
//! [`ChronoVmAcpClient`] implements this trait with:
//!
//! - **Per-session microVM lifecycle**: the first request for a `session_id`
//!   provisions one ChronoVM microVM; later requests reuse it. Terminals are
//!   background processes inside the session sandbox.
//! - **`output_byte_limit` truncation** on `terminal/output`, applied on a
//!   UTF-8-safe boundary with an accurate `truncated` flag.
//! - **Line/limit slicing** for `read_text_file` (1-based `line` + `limit`
//!   applied in-VM via `sed`, with a defensive client-side cap).
//! - **ChronoVM superpowers**: [`ChronoVmAcpClient::checkpoint_session`],
//!   [`ChronoVmAcpClient::fork_session`], [`ChronoVmAcpClient::sleep_session`],
//!   [`ChronoVmAcpClient::wake_session`],
//!   [`ChronoVmAcpClient::destroy_session`].
//!
//! # Hosted service notice
//!
//! This dispatcher talks to the hosted ChronoVM Edge REST service at
//! <https://chronovm.com>. A free Starter tier (no credit card) is available
//! at <https://chronovm.com/studio?tab=billing>. Self-hosted Edge is also
//! supported via [`ChronoVmConfig::from_env`] (reading `CHRONOVM_BASE_URL`).
//!
//! # ChronoVM Edge REST
//!
//! - `POST   /edge/v1/sandboxes`                  — create (`{"template","vcpus","mem_mib"}`;
//!   forking passes the checkpoint id as `template`)
//! - `POST   /edge/v1/sandboxes/{id}/exec`        — run a shell command (field `command`)
//! - `POST   /edge/v1/sandboxes/{id}/checkpoint`  — Merkle CoW checkpoint (SINGULAR path, body `{}`)
//! - `POST   /edge/v1/sandboxes/{id}/sleep`       — hibernate, `$0/hr` (body `{}`)
//! - `POST   /edge/v1/sandboxes/{id}/wake`        — resume (body `{}`)
//! - `DELETE /edge/v1/sandboxes/{id}`             — destroy (404 is idempotent OK)
//!
//! # Wire conventions
//!
//! - **Sandbox ID resolution**: top-level `vm_id` → `sandbox_id` → `id` FIRST;
//!   `daemon.*` fields are only a last-resort fallback (they are internally
//!   tenant-prefixed).
//! - **Exec framing**: commands are wrapped with the
//!   `__ACP_CVM_EXIT__:<code>` sentinel footer (the `printf` format uses
//!   `%s`, never the raw variable inside single quotes).
//!   `timeout <secs> sh -c 'cd <cwd> && ...'` is applied so POSIX `timeout`
//!   never tries to exec the shell builtin `cd` directly.
//! - **File I/O**: base64 round-trip with `mkdir -p "$(dirname <quoted>)"`,
//!   and ALL ASCII whitespace is stripped before base64 decode.
//!
//! # Purity
//!
//! - **Zero OpenSSL**: `reqwest` is built with `rustls-tls` only.
//! - **Zero `unsafe`** (not even in tests): `#![forbid(unsafe_code)]`.
//! - **Zero warnings** under `cargo clippy --all-targets -- -D warnings`.

#![forbid(unsafe_code)]

pub mod client;
pub mod contract;
pub mod error;
pub mod terminal;

pub use client::{
    ChronoVmConfig, CreateSandboxRequest, CreateSandboxResponse, DEFAULT_BASE_URL,
    DEFAULT_MEM_MIB, DEFAULT_TEMPLATE, DEFAULT_VCPUS, EXIT_SENTINEL_PREFIX,
};
pub use contract::{
    acp_handler_name, validate_session_id, AcpClientHandler, AgentRequest, ClientResponse,
    CreateTerminalRequest, CreateTerminalResponse, KillTerminalRequest, KillTerminalResponse,
    ReadTextFileRequest, ReadTextFileResponse, ReleaseTerminalRequest, ReleaseTerminalResponse,
    TerminalOutputRequest, TerminalOutputResponse, WaitForTerminalExitRequest,
    WaitForTerminalExitResponse, WriteTextFileRequest, WriteTextFileResponse,
    CHRONOVM_ACP_HANDLER_NAME,
};
pub use error::{Error, ErrorKind};
pub use terminal::{
    map_status_error, map_transport_error, validate_file_path, validate_terminal_id,
    ChronoVmAcpClient, TERMINAL_STATE_DIR,
};