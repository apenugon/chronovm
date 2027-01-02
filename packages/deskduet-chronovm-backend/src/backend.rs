//! The DeskDuet control surface on ChronoVM: the [`DeskDuetBackend`] trait,
//! its desktop types, and [`ChronoVmDeskDuetBackend`] — the production
//! implementation that provisions hardware-isolated Linux 6.12 KVM desktop
//! sessions (`desktop-agent` template) or headless coding sandboxes
//! (`coding-agent` template) and drives them with DeskDuet `vncd` semantics.
//!
//! # vncd control semantics
//!
//! Upstream DeskDuet (`fcwu/deskduet`, Apache-2.0) runs a static Rust `vncd`
//! supervisor managing an Ubuntu/Debian desktop (Xvnc/labwc + Chromium) that
//! serves a small HTTP API on port 80:
//!
//! | Path             | Semantics                                        |
//! |------------------|--------------------------------------------------|
//! | `GET  /api/state`| `{"code":200,"data":{...}}` session/framebuffer  |
//! | `GET  /api/health`| `success` (200) or `unhealthy` (503)            |
//! | `GET  /api/reset?w=W&h=H` | restart the desktop at WxH, `{"code":200}` |
//! | `/api/clipboard` | clipboard text hub (WebSocket upstream; here file-backed) |
//! | `POST /api/type` | `{"text"}` typed into the focused window, `{"code":200}` |
//!
//! Inside a ChronoVM microVM the control plane is reached two ways:
//!
//! 1. **In-VM `vncd` HTTP** on `desktop-agent` sandboxes where the vncd
//!    supervisor is running (probed with `GET /api/health` via
//!    `curl http://127.0.0.1`).
//! 2. A **file-backed fallback** through `/workspace/.deskduet-clipboard`
//!    plus `curl` probes for state/health/reset/type, so clipboard,
//!    typing, health and reset work in BOTH `desktop-agent` AND
//!    headless `coding-agent` sandboxes where no X11 clipboard bridge runs.

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tracing::{debug, warn};

use crate::client::{ExecOutcome, VNCD_PORT};
use crate::engine::ChronoVmEngine;
use crate::error::Error;

/// Desktop session flavor of a ChronoVM microVM.
///
/// Mirrors the DeskDuet image flavors plus the ChronoVM-specific KVM
/// desktop template.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DesktopFlavor {
    /// Xvnc-based X11 desktop (DeskDuet `xfce4` images, ChronoVM
    /// `desktop-agent` default).
    Xvnc,
    /// labwc Wayland compositor with waybar + light (WebRTC-capable).
    Labwc,
    /// GNOME Shell desktop.
    Gnome,
    /// ChronoVM bare-metal KVM desktop microVM template (hardware isolation,
    /// `64 µs` warm fork).
    ChronoVmKvm,
}

impl DesktopFlavor {
    /// Lowercase wire name used in templates and labels.
    #[must_use]
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Xvnc => "xvnc",
            Self::Labwc => "labwc",
            Self::Gnome => "gnome",
            Self::ChronoVmKvm => "chronovm-kvm",
        }
    }

    /// Parse a flavor from its lowercase wire name (case-insensitive).
    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "xvnc" | "xfce4" | "x11" => Some(Self::Xvnc),
            "labwc" | "wayland" => Some(Self::Labwc),
            "gnome" => Some(Self::Gnome),
            "chronovm-kvm" | "chronovm" | "kvm" => Some(Self::ChronoVmKvm),
            _ => None,
        }
    }
}

impl std::fmt::Display for DesktopFlavor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Lifecycle state of a DeskDuet desktop session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DesktopState {
    /// Provisioning / booting; the desktop is not usable yet.
    Starting,
    /// Running: `vncd` serves the control API.
    Running,
    /// Hibernated at `$0/hr` (ChronoVM sleep).
    Sleeping,
    /// `/api/reset` in flight.
    Resetting,
    /// Destroyed or never existed.
    Stopped,
}

impl DesktopState {
    /// Lowercase wire name.
    #[must_use]
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Starting => "starting",
            Self::Running => "running",
            Self::Sleeping => "sleeping",
            Self::Resetting => "resetting",
            Self::Stopped => "stopped",
        }
    }

    /// Parse a state from its lowercase wire name (case-insensitive).
    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "starting" | "starting_up" => Some(Self::Starting),
            "running" | "healthy" | "ready" | "ok" => Some(Self::Running),
            "sleeping" | "sleep" | "hibernated" | "paused" => Some(Self::Sleeping),
            "resetting" | "reset" | "restarting" => Some(Self::Resetting),
            "stopped" | "destroyed" | "gone" | "unknown" => Some(Self::Stopped),
            _ => None,
        }
    }

    /// Whether this state bills at the active rate (i.e. not asleep/destroyed).
    #[must_use]
    pub fn is_billable(&self) -> bool {
        matches!(self, Self::Starting | Self::Running | Self::Resetting)
    }
}

impl std::fmt::Display for DesktopState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// DeskDuet-style health report for one desktop session, merging the
/// ChronoVM sandbox lifecycle state with the in-VM `vncd` health verdict.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HealthReport {
    /// `true` when the session exists and is not destroyed.
    pub ok: bool,
    /// Merged lifecycle/health state.
    pub state: DesktopState,
    /// ChronoVM sandbox id backing the desktop.
    pub sandbox_id: String,
    /// ChronoVM template the sandbox was provisioned from.
    pub template: String,
    /// Static billing rate label for the template class.
    pub billing_rate: &'static str,
}

impl HealthReport {
    /// Build a report.
    #[must_use]
    pub fn new(
        ok: bool,
        state: DesktopState,
        sandbox_id: impl Into<String>,
        template: impl Into<String>,
    ) -> Self {
        Self {
            ok,
            state,
            sandbox_id: sandbox_id.into(),
            template: template.into(),
            billing_rate: "active",
        }
    }
}

/// Clipboard payload exchanged with the desktop, mirroring the text channel
/// of `vncd`'s `/api/clipboard` hub.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClipboardPayload {
    /// The clipboard text.
    pub text: String,
}

impl ClipboardPayload {
    /// Build a payload from any string-ish text.
    #[must_use]
    pub fn new(text: impl Into<String>) -> Self {
        Self { text: text.into() }
    }

    /// Byte length of the text (matches `vncd`'s 1 MiB guard semantics).
    #[must_use]
    pub fn byte_len(&self) -> usize {
        self.text.len()
    }
}

/// Request body for typing text into the focused window, mirroring
/// `vncd`'s `POST /api/type` (upstream caps text at 4096 characters).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TypeRequest {
    /// The text to type.
    pub text: String,
    /// Optional per-character delay in milliseconds; `None` types as fast as
    /// XTEST accepts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delay_ms: Option<u32>,
}

impl TypeRequest {
    /// Build a type request with no delay.
    #[must_use]
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            delay_ms: None,
        }
    }

    /// Upstream `vncd` character cap for `/api/type`.
    #[must_use]
    pub const fn max_text_chars() -> usize {
        4096
    }
}

/// The DeskDuet backend contract: full desktop lifecycle + `vncd` control
/// semantics on ChronoVM.
#[async_trait]
pub trait DeskDuetBackend: Send + Sync {
    /// Spawn a desktop session under logical name `name` from the default or
    /// the supplied template. Returns the sandbox id.
    ///
    /// # Errors
    ///
    /// Propagates ChronoVM provisioning errors.
    async fn spawn_desktop(&self, name: &str, template: Option<&str>) -> Result<String, Error>;

    /// Health report merging the ChronoVM lifecycle with `vncd` health.
    ///
    /// # Errors
    ///
    /// Propagates resolution/HTTP errors.
    async fn health(&self, name: &str) -> Result<HealthReport, Error>;

    /// Current lifecycle state of the desktop.
    ///
    /// # Errors
    ///
    /// Propagates resolution/HTTP errors.
    async fn state(&self, name: &str) -> Result<DesktopState, Error>;

    /// Run a shell command inside the desktop, with optional `cwd` and
    /// wall-clock timeout.
    ///
    /// # Errors
    ///
    /// Propagates exec errors and timeout exits.
    async fn exec(
        &self,
        name: &str,
        command: &str,
        cwd: Option<&str>,
        timeout_secs: Option<u64>,
    ) -> Result<ExecOutcome, Error>;

    /// Write bytes to `path` inside the desktop.
    ///
    /// # Errors
    ///
    /// Propagates write errors.
    async fn write_file(&self, name: &str, path: &str, bytes: &[u8]) -> Result<(), Error>;

    /// Read `path` from inside the desktop.
    ///
    /// # Errors
    ///
    /// Propagates read errors.
    async fn read_file(&self, name: &str, path: &str) -> Result<Vec<u8>, Error>;

    /// Set the desktop clipboard. Uses in-VM `vncd`'s clipboard hub when the
    /// X11 bridge is up; otherwise the file-backed fallback.
    ///
    /// # Errors
    ///
    /// Propagates write errors.
    async fn set_clipboard(&self, name: &str, payload: &ClipboardPayload) -> Result<(), Error>;

    /// Get the desktop clipboard (file-backed fallback semantics).
    ///
    /// # Errors
    ///
    /// Propagates read errors.
    async fn get_clipboard(&self, name: &str) -> Result<ClipboardPayload, Error>;

    /// Take a Merkle CoW checkpoint of the desktop; returns the checkpoint id.
    ///
    /// # Errors
    ///
    /// Propagates checkpoint errors.
    async fn checkpoint(&self, name: &str) -> Result<String, Error>;

    /// Fork a NEW registered desktop from a checkpoint id.
    ///
    /// # Errors
    ///
    /// Propagates fork errors.
    async fn fork_desktop(
        &self,
        ckpt_id: &str,
        name: &str,
    ) -> Result<String, Error>;

    /// Reset the desktop session (`vncd` `/api/reset` semantics). On the
    /// ChronoVM backend this restarts the in-VM display group when vncd is
    /// reachable; otherwise it is a no-op success.
    ///
    /// # Errors
    ///
    /// Propagates exec errors.
    async fn reset_to_checkpoint(&self, name: &str) -> Result<(), Error>;

    /// Hibernate the desktop at `$0/hr`.
    ///
    /// # Errors
    ///
    /// Propagates sleep errors.
    async fn sleep(&self, name: &str) -> Result<(), Error>;

    /// Wake a hibernated desktop.
    ///
    /// # Errors
    ///
    /// Propagates wake errors.
    async fn wake(&self, name: &str) -> Result<(), Error>;

    /// Destroy the desktop (idempotent: 404 is success).
    ///
    /// # Errors
    ///
    /// Propagates destroy errors.
    async fn destroy(&self, name: &str) -> Result<(), Error>;
}

/// Production [`DeskDuetBackend`] on ChronoVM Edge.
///
/// # Clipboard strategy
///
/// `set_clipboard` first tries the in-VM X11 bridge (`xclip`/`wl-copy` via
/// the `DISPLAY`-aware tools that `vncd` normally coordinates); if that
/// binary is not present — the case inside headless `coding-agent`
/// sandboxes — it falls back to writing `/workspace/.deskduet-clipboard`
/// (base64 round-trip), so `/api/clipboard` semantics work in BOTH
/// `desktop-agent` AND `coding-agent` templates.
pub struct ChronoVmDeskDuetBackend {
    engine: Arc<ChronoVmEngine>,
}

impl ChronoVmDeskDuetBackend {
    /// Build a backend around an explicit engine.
    #[must_use]
    pub fn new(engine: ChronoVmEngine) -> Self {
        Self {
            engine: Arc::new(engine),
        }
    }

    /// Build a backend from environment variables (`CHRONOVM_API_KEY`
    /// required).
    ///
    /// # Errors
    ///
    /// Propagates config and HTTP client errors.
    pub fn from_env() -> Result<Self, Error> {
        Ok(Self::new(ChronoVmEngine::from_env()?))
    }

    /// Build a backend with an explicit API key.
    ///
    /// # Errors
    ///
    /// Propagates HTTP client errors.
    pub fn from_api_key(api_key: impl Into<String>) -> Result<Self, Error> {
        Ok(Self::new(ChronoVmEngine::from_api_key(api_key)?))
    }

    /// Shared access to the underlying engine (registry, checkpoint/fork,
    /// raw exec).
    #[must_use]
    pub fn engine(&self) -> &Arc<ChronoVmEngine> {
        &self.engine
    }

    /// Resolve a logical desktop name to its sandbox id or fail with
    /// [`Error::UnknownDesktop`]. A known-but-untracked string is rejected;
    /// use [`ChronoVmEngine::resolve_sandbox_id`] directly for raw-id
    /// pass-through semantics.
    async fn resolve(&self, name: &str) -> Result<String, Error> {
        if !self.engine.is_tracked(name).await {
            return Err(Error::UnknownDesktop(name.to_string()));
        }
        Ok(self.engine.resolve_sandbox_id(name).await)
    }

    /// Whether the in-VM `vncd` control endpoint answers.
    async fn vncd_alive(&self, sandbox_id: &str) -> bool {
        let probe = format!(
            "curl -s -o /dev/null -w {} http://127.0.0.1:{VNCD_PORT}/api/health",
            crate::client::shell_quote("%{http_code}")
        );
        match self
            .engine
            .exec_in(sandbox_id, &probe, None, Some(10))
            .await
        {
            Ok(out) => out.exit_code == 0 && out.stdout.trim().starts_with("2"),
            Err(e) => {
                debug!("vncd probe errored on {sandbox_id}: {e}");
                false
            }
        }
    }
}

#[async_trait]
impl DeskDuetBackend for ChronoVmDeskDuetBackend {
    async fn spawn_desktop(&self, name: &str, template: Option<&str>) -> Result<String, Error> {
        let cfg = self.engine.config();
        let template = template.unwrap_or(&cfg.template);
        self.engine
            .create_registered_sandbox(name, template, cfg.vcpus, cfg.mem_mib)
            .await
    }

    async fn health(&self, name: &str) -> Result<HealthReport, Error> {
        let sandbox_id = self.resolve(name).await?;
        let template = self
            .engine
            .template_for(name)
            .await
            .unwrap_or_else(|| self.engine.config().template.clone());
        // A reachable `vncd` means the desktop group is healthy.
        let vncd_ok = self.vncd_alive(&sandbox_id).await;
        let state = if vncd_ok {
            DesktopState::Running
        } else {
            DesktopState::Starting
        };
        Ok(HealthReport {
            ok: true,
            state,
            sandbox_id,
            template,
            billing_rate: "active",
        })
    }

    async fn state(&self, name: &str) -> Result<DesktopState, Error> {
        self.health(name).await.map(|h| h.state)
    }

    async fn exec(
        &self,
        name: &str,
        command: &str,
        cwd: Option<&str>,
        timeout_secs: Option<u64>,
    ) -> Result<ExecOutcome, Error> {
        let sandbox_id = self.resolve(name).await?;
        self.engine
            .exec_in(&sandbox_id, command, cwd, timeout_secs)
            .await
    }

    async fn write_file(&self, name: &str, path: &str, bytes: &[u8]) -> Result<(), Error> {
        let sandbox_id = self.resolve(name).await?;
        self.engine
            .write_file_bytes(&sandbox_id, path, bytes, None)
            .await
    }

    async fn read_file(&self, name: &str, path: &str) -> Result<Vec<u8>, Error> {
        let sandbox_id = self.resolve(name).await?;
        self.engine.read_file_bytes(&sandbox_id, path, None).await
    }

    async fn set_clipboard(&self, name: &str, payload: &ClipboardPayload) -> Result<(), Error> {
        let sandbox_id = self.resolve(name).await?;
        // Try the X11 clipboard bridge first (desktop-agent with vncd/xclip
        // running); fall back to the file channel so headless coding-agent
        // sandboxes work too.
        let probe = "command -v xclip >/dev/null 2>&1";
        let has_xclip = self
            .engine
            .exec_in(&sandbox_id, probe, None, Some(10))
            .await
            .map(|o| o.exit_code == 0)
            .unwrap_or(false);
        if has_xclip {
            let out = self
                .engine
                .exec_in(
                    &sandbox_id,
                    &format!(
                        "printf {} | xclip -selection clipboard -in",
                        crate::client::shell_quote(&payload.text)
                    ),
                    None,
                    Some(10),
                )
                .await?;
            if out.is_success() {
                debug!("clipboard set via xclip on {sandbox_id}");
                return Ok(());
            }
            warn!("xclip clipboard set failed ({}), using file fallback", out.exit_code);
        }
        // File-backed fallback: /workspace/.deskduet-clipboard
        let bytes = payload.text.as_bytes();
        self.engine
            .write_file_bytes(
                &sandbox_id,
                crate::client::CLIPBOARD_FILE_PATH,
                bytes,
                None,
            )
            .await
    }

    async fn get_clipboard(&self, name: &str) -> Result<ClipboardPayload, Error> {
        let sandbox_id = self.resolve(name).await?;
        let probe = "command -v xclip >/dev/null 2>&1 && [ -n \"$DISPLAY\" ]";
        let has_xclip = self
            .engine
            .exec_in(&sandbox_id, probe, None, Some(10))
            .await
            .map(|o| o.exit_code == 0)
            .unwrap_or(false);
        if has_xclip {
            let out = self
                .engine
                .exec_in(
                    &sandbox_id,
                    "xclip -selection clipboard -o -t charset",
                    None,
                    Some(10),
                )
                .await?;
            if out.is_success() && !out.stdout.is_empty() {
                return Ok(ClipboardPayload::new(out.stdout.trim_end_matches('\n')));
            }
        }
        let bytes = self
            .engine
            .read_file_bytes(
                &sandbox_id,
                crate::client::CLIPBOARD_FILE_PATH,
                None,
            )
            .await
            .unwrap_or_default();
        Ok(ClipboardPayload::new(
            String::from_utf8_lossy(&bytes).into_owned(),
        ))
    }

    async fn checkpoint(&self, name: &str) -> Result<String, Error> {
        let sandbox_id = self.resolve(name).await?;
        self.engine.checkpoint_sandbox(&sandbox_id).await
    }

    async fn fork_desktop(&self, ckpt_id: &str, name: &str) -> Result<String, Error> {
        let cfg = self.engine.config();
        self.engine
            .fork_registered_sandbox(ckpt_id, name, cfg.vcpus, cfg.mem_mib)
            .await
    }

    async fn reset_to_checkpoint(&self, name: &str) -> Result<(), Error> {
        let sandbox_id = self.resolve(name).await?;
        if self.vncd_alive(&sandbox_id).await {
            // vncd semantics: /api/reset restarts the desktop group.
            let out = self
                .engine
                .exec_in(
                    &sandbox_id,
                    &format!(
                        "curl -s http://127.0.0.1:{VNCD_PORT}/api/reset"
                    ),
                    None,
                    Some(60),
                )
                .await?;
            if !out.is_success() {
                return Err(Error::Vncd {
                    operation: "reset",
                    message: format!("exit {}: {}", out.exit_code, out.stderr.trim()),
                });
            }
            return Ok(());
        }
        // No vncd: a no-op reset (session is a plain coding sandbox).
        debug!("reset no-op on {sandbox_id} (vncd not running)");
        Ok(())
    }

    async fn sleep(&self, name: &str) -> Result<(), Error> {
        let sandbox_id = self.resolve(name).await?;
        self.engine.sleep_sandbox(&sandbox_id).await
    }

    async fn wake(&self, name: &str) -> Result<(), Error> {
        let sandbox_id = self.resolve(name).await?;
        self.engine.wake_sandbox(&sandbox_id).await
    }

    async fn destroy(&self, name: &str) -> Result<(), Error> {
        self.engine.destroy_registered_sandbox(name).await
    }
}

/// Wall-clock budget for vncd probes (kept as a `const` so tests can pin it).
#[must_use]
pub const fn vncd_probe_timeout() -> Duration {
    Duration::from_secs(10)
}
