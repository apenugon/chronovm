//! Pure-Rust ChronoVM dataflow operator seam for [dora-rs/dora]'s `DoraOperator`
//! contract, declared in `apis/rust/operator/src/lib.rs`, implemented on top
//! of **ChronoVM** bare-metal AMD Zen 5 / Linux 6.12 KVM microVMs.
//!
//! This is Pure-Rust crate #39 in the ChronoVM adapter family. It
//! re-declares a minimal, self-contained mirror of the upstream Dora operator
//! seam — [`AsyncDoraOperator`], [`DoraEvent`], [`DoraStatus`], [`DoraOutput`] —
//! so downstream code can depend on this single crate without pulling in the
//! whole `dora-rs/dora` workspace.
//!
//! ```ignore
//! pub enum DoraStatus {
//!     Continue,
//!     Stop,
//!     StopAll,
//! }
//!
//! pub enum DoraEvent {
//!     Input { id: String, payload: serde_json::Value },
//!     InputClosed { id: String },
//!     Stop,
//!     Error(String),
//! }
//!
//! pub struct DoraOutput {
//!     pub id: String,
//!     pub payload: serde_json::Value,
//! }
//!
//! #[async_trait]
//! pub trait AsyncDoraOperator: Send + Sync {
//!     async fn on_event(&self, event: DoraEvent) -> Result<(DoraStatus, Vec<DoraOutput>), Error>;
//! }
//! ```
//!
//! [`ChronoVmDoraOperator`] implements [`AsyncDoraOperator`], exposing nine
//! input ports backed by a shared [`ChronoVmEngine`]:
//!
//! 1. `"create_sandbox"` — provision a microVM under a name
//! 2. `"exec"` — run a shell command
//! 3. `"write_file"` — write a file (base64 round-trip)
//! 4. `"read_file"` — read a file (base64 round-trip)
//! 5. `"checkpoint"` — Merkle CoW snapshot
//! 6. `"fork"` — new VM from a checkpoint
//! 7. `"sleep"` — hibernate at `$0/hr`
//! 8. `"wake"` — resume a hibernated VM
//! 9. `"destroy"` — destroy a VM (idempotent 404)
//!
//! On `DoraEvent::Stop`, all tracked active sandboxes are automatically
//! destroyed cleanly before returning `DoraStatus::Stop`.
//!
//! # Hosted service notice
//!
//! This operator talks to the hosted ChronoVM Edge REST service at
//! <https://chronovm.com>. A free Starter tier (no credit card) is available at
//! <https://chronovm.com/studio?tab=billing>. Self-hosted Edge is also
//! supported via [`ChronoVmConfig::from_env`] (reading `CHRONOVM_BASE_URL`).
//!
//! # ChronoVM Edge REST
//!
//! Every sandbox lifecycle call goes through the ChronoVM Edge REST API
//! (default base URL `https://chronovm.com`, overridable via
//! [`ChronoVmConfig::base_url`]):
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
//!   `__DORA_CVM_EXIT__:<code>` sentinel footer. The `printf` format uses `%s`
//!   with `"$__rc"` as a separate argv — never `$__rc` inside single quotes.
//! - **Exec response parsing**: ChronoVM Edge returns output inside
//!   `daemon.clean_stdout` / `daemon.stdout` / `daemon.stderr` /
//!   `daemon.exit_code` (fallback top-level `stdout` / `stderr` /
//!   `exit_code`). BOTH shapes are parsed.
//! - **Timeout ordering**: whenever `timeout_secs` is set, the whole
//!   `cd <cwd> && <cmd>` pipeline is wrapped as
//!   `timeout <secs> sh -c '<inner>'`, so POSIX `timeout` never tries to exec
//!   the shell builtin `cd` directly.
//! - **File transfer**: base64 round-trip. Writes create the parent directory
//!   with `mkdir -p "$(dirname ...)"`. All base64 payloads are decoded
//!   leniently (Linux `base64` wraps at 76 columns, so every ASCII whitespace
//!   byte is stripped before decoding), and the exit sentinel is stripped
//!   BEFORE base64 decoding.
//! - **Sandbox registry**: the engine tracks sandboxes keyed by a
//!   caller-chosen name; `exec` / `write_file` / `read_file` / `checkpoint` /
//!   `fork` / `sleep` / `wake` / `destroy` accept either a registered name or
//!   a raw `sbx-...` id.
//! - **No lock across `.await`**: registry state is snapshotted and the guard
//!   dropped before every remote call.
//!
//! # Purity
//!
//! - **Zero OpenSSL**: `reqwest` is built with `rustls-tls` only.
//! - **Zero `unsafe`** (not even in tests): `#![forbid(unsafe_code)]`.
//! - **Zero warnings** under `cargo clippy --all-targets -- -D warnings`.

#![forbid(unsafe_code)]

pub mod client;
pub mod contract;
pub mod engine;
pub mod error;
pub mod operator;

pub use client::{
    build_command_with_timeout, build_mkdir_script, build_read_file_script,
    build_wrapped_command, build_write_file_script, ChronoVmConfig, CreateSandboxRequest,
    CreateSandboxResponse, DEFAULT_BASE_URL, DEFAULT_MEM_MIB, DEFAULT_TEMPLATE, DEFAULT_VCPUS,
    DEFAULT_WORKSPACE_DIR, EXIT_SENTINEL_PREFIX,
};
pub use contract::{
    AsyncDoraOperator, DoraEvent, DoraOutput, DoraStatus, OperatorError,
};
pub use engine::ChronoVmEngine;
pub use error::{Error, ErrorKind};
pub use operator::ChronoVmDoraOperator;

/// The nine Dora ChronoVM operator input port names, in order.
pub const DORA_OPERATOR_PORTS: [&str; 9] = [
    "create_sandbox",
    "exec",
    "write_file",
    "read_file",
    "checkpoint",
    "fork",
    "sleep",
    "wake",
    "destroy",
];