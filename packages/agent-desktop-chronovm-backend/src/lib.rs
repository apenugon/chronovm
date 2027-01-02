//! Pure-Rust ChronoVM backend for
//! [`vercel-labs/agent-desktop`](https://github.com/vercel-labs/agent-desktop)
//! (`★29,826`), implementing the remote Linux desktop **action &
//! screenshot/snapshot** surface on top of **ChronoVM** bare-metal AMD Zen 5 /
//! Linux 6.12 KVM `desktop-agent` microVMs (pre-warmed Chromium/X11 desktop,
//! 25 ms Merkle CoW checkpoints & forks, `$0/hr` sleep/wake).
//!
//! This crate re-declares a minimal, self-contained mirror of agent-desktop's
//! core action types — so downstream code can depend on this single crate
//! without pulling in the whole agent-desktop workspace — while implementing
//! the full ChronoVM Edge lifecycle: lazy-provision + reuse, action perform,
//! file I/O, checkpoint, fork, sleep, wake, destroy.
//!
//! # Hosted service notice
//!
//! This backend talks to the hosted ChronoVM Edge REST service at
//! `https://chronovm.com`. A free Starter tier (no credit card) is available
//! at <https://chronovm.com/studio?tab=billing>. Self-hosted Edge is also
//! supported via [`BASE_URL_ENV`].
//!
//! # ChronoVM Edge REST
//!
//! Every sandbox lifecycle call goes through the ChronoVM Edge REST API
//! (default base URL `https://chronovm.com`, overridable via
//! [`BASE_URL_ENV`] or [`ChronoVmConfig::base_url`]):
//!
//! - `POST   /edge/v1/sandboxes`                  — create (`{"template","vcpus","mem_mib"}`;
//!   forking passes the checkpoint id as `template`)
//! - `POST   /edge/v1/sandboxes/{id}/exec`        — run a shell command (field `command`)
//! - `POST   /edge/v1/sandboxes/{id}/checkpoint`  — Merkle CoW checkpoint (SINGULAR path, body `{}`)
//! - `POST   /edge/v1/sandboxes/{id}/sleep`       — hibernate, `$0/hr` (body `{}`)
//! - `POST   /edge/v1/sandboxes/{id}/wake`        — resume (body `{}`)
//! - `DELETE /edge/v1/sandboxes/{id}`             — destroy (404 is idempotent OK)
//!
//! # Desktop actions
//!
//! The [`DesktopAction`] enum mirrors `vercel-labs/agent-desktop`'s core
//! action surface:
//!
//! - [`DesktopAction::OpenUrl`]: open a URL in the default browser.
//! - [`DesktopAction::LaunchApp`]: launch a program with arguments.
//! - [`DesktopAction::RunCommand`]: run a shell command with optional cwd.
//! - [`DesktopAction::CaptureScreen`]: capture a screenshot to file.
//! - [`DesktopAction::ReadFile`]: read a file from the desktop VM.
//! - [`DesktopAction::WriteFile`]: write a file to the desktop VM.
//!
//! # Exec framing
//!
//! [`ChronoVmDesktopBackend::perform`] wraps the rendered command with the
//! `__AD_CVM_EXIT__:<code>` sentinel footer. Both the adapter sentinel and
//! ChronoVM's guest daemon `__CMD_DONE__:<code>` marker are stripped from the
//! clean stdout. Precedence: `__AD_CVM_EXIT__` wins over `__CMD_DONE__` and
//! over the daemon's `exit_code` JSON field.
//!
//! # File transfer
//!
//! [`ChronoVmDesktopBackend::write_file`] / [`ChronoVmDesktopBackend::read_file`]
//! always base64 round-trip payloads on the wire because guest stdout strips
//! raw `\t` and non-ASCII bytes, while the public APIs stay plain bytes.
//! Writes create the parent directory with `mkdir -p "$(dirname ...)"`.
//!
//! # Purity
//!
//! - **Zero OpenSSL**: `reqwest` is built with `rustls-tls` only.
//! - **Zero `unsafe`** (not even in tests): `#![forbid(unsafe_code)]`.
//! - **Zero warnings** under `cargo clippy --all-targets -- -D warnings`.

#![forbid(unsafe_code)]

pub mod backend;
pub mod client;
pub mod desktop;
pub mod error;

pub use backend::{session_info_from, ChronoVmDesktopBackend};
pub use client::{
    ChronoVmConfig, CreateSandboxRequest, CreateSandboxResponse, DEFAULT_BASE_URL,
    DEFAULT_MEM_MIB, DEFAULT_TEMPLATE, DEFAULT_VCPUS, EXIT_SENTINEL_PREFIX,
};
pub use desktop::{ActionResult, DesktopAction, DesktopSessionInfo};
pub use error::ChronoVmError;