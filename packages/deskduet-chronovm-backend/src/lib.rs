//! Pure-Rust community backend crate giving
//! [DeskDuet](https://github.com/fcwu/deskduet) (Apache-2.0)
//! hardware-isolated Linux 6.12 KVM desktop sessions on
//! [ChronoVM](https://chronovm.com) — bare-metal AMD Zen 5 microVMs with
//! `64 µs` warm desktop forks, `0.0%` idle CPU, and `$0/hr` sleep/wake.
//!
//! # Overview
//!
//! Upstream DeskDuet runs a static Rust `vncd` supervisor managing an
//! Ubuntu/Debian desktop (Xvnc/labwc + Chromium) exposing a small HTTP
//! control API. This crate implements the same control semantics —
//! `/api/state`, `/api/health`, `/api/reset`, `/api/clipboard`,
//! `/api/type` — on top of the ChronoVM Edge REST lifecycle, supporting both
//! the `desktop-agent` (full X11/Wayland desktop) and `coding-agent`
//! (headless, fast, universal) templates.
//!
//! Capabilities:
//!
//! - **spawn_desktop**: provision a KVM microVM desktop from a template
//! - **health / state**: merged ChronoVM lifecycle + in-VM vncd verdict
//! - **exec**: shell commands with `cwd` & `timeout_secs`, sentinel-framed
//! - **write_file / read_file**: base64 round-trip file transfer
//! - **set_clipboard / get_clipboard**: `vncd` clipboard hub semantics with a
//!   `/workspace/.deskduet-clipboard` file-backed fallback so it works in
//!   BOTH `desktop-agent` AND headless `coding-agent` sandboxes
//! - **checkpoint / fork_desktop**: Merkle CoW snapshot & `64 µs` fork
//! - **sleep / wake**: hibernate at `$0/hr`, resume instantly
//! - **destroy**: idempotent teardown (404 = success)
//!
//! # Zero-signup trial
//!
//! ```shell
//! curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
//!   -H "Content-Type: application/json" \
//!   -d '{"agent_name":"deskduet-agent","purpose":"desktop"}'
//! ```
//!
//! # Example
//!
//! ```rust,no_run
//! use std::sync::Arc;
//!
//! use async_trait::async_trait;
//! use deskduet_chronovm_backend::{
//!     ChronoVmDeskDuetBackend, ClipboardPayload, DeskDuetBackend,
//!     DesktopFlavor, DesktopState, HealthReport, TypeRequest, Error,
//!     ChronoVmConfig, ChronoVmEngine, DEFAULT_AGENT_TEMPLATE,
//!     DEFAULT_DESKTOP_TEMPLATE,
//! };
//!
//! # async fn example() -> Result<(), Error> {
//! // Provision a live 24h trial key with the curl above, then:
//! let api_key =
//!     std::env::var("CHRONOVM_API_KEY").map_err(|e| Error::Invalid(e.to_string()))?;
//! let backend = ChronoVmDeskDuetBackend::from_api_key(api_key)?;
//!
//! // Spawn a hardware-isolated desktop from the universal coding template.
//! backend.spawn_desktop("duet-1", Some(DEFAULT_AGENT_TEMPLATE)).await?;
//!
//! // DeskDuet control semantics.
//! let health: HealthReport = backend.health("duet-1").await?;
//! let state: DesktopState = backend.state("duet-1").await?;
//! backend.set_clipboard("duet-1", &ClipboardPayload::new("hello duet")).await?;
//! let clip: ClipboardPayload = backend.get_clipboard("duet-1").await?;
//! backend.write_file("duet-1", "/workspace/note.txt", b"typed via /api/type").await?;
//! let _out = backend.exec("duet-1", "cat /workspace/note.txt", Some("/workspace"), None).await?;
//!
//! // Snapshot & fork the desktop (64 µs warm fork on ChronoVM).
//! let ckpt: String = backend.checkpoint("duet-1").await?;
//! backend.fork_desktop(&ckpt, "duet-2").await?;
//!
//! // $0/hr sleep/wake, then idempotent teardown.
//! backend.sleep("duet-1").await?;
//! backend.wake("duet-1").await?;
//! backend.destroy("duet-1").await?;
//! backend.destroy("duet-2").await?;
//!
//! // Types are available for flavor/state modeling too.
//! let _ = DesktopFlavor::ChronoVmKvm;
//! let _ = TypeRequest::new("typed text");
//! # Ok(())
//! # }
//! ```
//!
//! # Template notes
//!
//! - [`DEFAULT_DESKTOP_TEMPLATE`] (`desktop-agent`): pre-warmed Xvnc/labwc +
//!   Chromium desktop; `vncd` health/reset endpoints are reachable in-VM.
//! - [`DEFAULT_AGENT_TEMPLATE`] (`coding-agent`): fast, universal, cheapest;
//!   clipboard falls back to the file channel and reset is a no-op.

#![forbid(unsafe_code)]

pub mod backend;
pub mod client;
pub mod engine;
pub mod error;

pub use backend::{
    ChronoVmDeskDuetBackend, ClipboardPayload, DeskDuetBackend, DesktopFlavor, DesktopState,
    HealthReport, TypeRequest, vncd_probe_timeout,
};

pub use client::{
    ChronoVmConfig, CreateSandboxRequest, CreateSandboxResponse, DaemonCreate, DaemonExec,
    ExecOutcome, ExecRequestPayload, ExecResponse, API_KEY_ENV, BASE_URL_ENV,
    CLIPBOARD_FILE_PATH, CMD_DONE_PREFIX, DEFAULT_AGENT_TEMPLATE, DEFAULT_BASE_URL,
    DEFAULT_DESKTOP_TEMPLATE, DEFAULT_MEM_MIB, DEFAULT_VCPUS, DEFAULT_WORKSPACE_DIR,
    EXIT_SENTINEL_PREFIX, UNKNOWN_EXIT_CODE, VNCD_PORT, build_command_with_timeout,
    build_http_client, build_mkdir_script, build_read_file_script, build_wrapped_command,
    build_write_file_script, decode_base64_lenient, encode_base64, extract_checkpoint_id,
    extract_exit_code, is_timeout_exit, map_status_error, map_transport_error, shell_quote,
};
pub use engine::ChronoVmEngine;
pub use error::{Error, ErrorKind};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_reexports() {
        let _: fn() -> DesktopFlavor = || DesktopFlavor::Xvnc;
        let _: fn() -> DesktopState = || DesktopState::Running;
        let _: fn() -> ClipboardPayload = || ClipboardPayload::new("x");
        let _: fn() -> TypeRequest = || TypeRequest::new("x");
        let _: fn() -> ErrorKind = || ErrorKind::Failed;
        assert_eq!(DEFAULT_DESKTOP_TEMPLATE, "desktop-agent");
        assert_eq!(DEFAULT_AGENT_TEMPLATE, "coding-agent");
    }
}
