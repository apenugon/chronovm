//! [`ChronoVmMoliHost`] and [`MoliKvmProfileHost`]: the async trait for
//! Moli Browser profile lifecycle, cookie management, and CDP automation
//! executed inside hardware-isolated ChronoVM Linux 6.12 KVM microVMs with
//! Merkle CoW profile checkpoints, parallel session fanout, and `$0/hr` idle
//! sleep.

use std::sync::Arc;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tracing::{debug, info, warn};

use crate::engine::ChronoVmEngine;
use crate::error::Error;

/// Render mode for Moli Browser profiles.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RenderMode {
    /// Structure-first: DOM/accessibility tree only (minimal pixels).
    StructureFirst,
    /// Pixels on demand: render when explicitly requested.
    PixelsOnDemand,
    /// Full desktop: continuous rendering (for visual automation).
    FullDesktop,
}

/// Cookie jar entry (domain-scoped HTTP cookie).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CookieJarEntry {
    /// Domain for which the cookie applies.
    pub domain: String,
    /// Cookie name.
    pub name: String,
    /// Cookie value.
    pub value: String,
    /// Whether the cookie is secure (HTTPS only).
    pub secure: bool,
    /// Whether the cookie is HTTP-only (not accessible to JS).
    pub http_only: bool,
}

/// Profile specification for an isolated Moli browser instance.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProfileSpec {
    /// Logical profile name (used for sandbox registry lookup).
    pub profile_name: String,
    /// ChronoVM template id (or checkpoint id for forks).
    pub template: String,
    /// Render mode controlling browser rendering behavior.
    pub render_mode: RenderMode,
    /// vCPU count.
    pub vcpus: u32,
    /// Memory (MiB).
    pub mem_mib: u32,
    /// CDP port (Chrome DevTools Protocol).
    pub cdp_port: u16,
}

impl ProfileSpec {
    /// Validate the profile spec.
    ///
    /// # Errors
    /// Returns [`Error::Invalid`] if validation fails.
    pub fn validate(&self) -> Result<(), Error> {
        if self.profile_name.trim().is_empty() {
            return Err(Error::Invalid("profile_name must not be empty".to_string()));
        }
        if self.vcpus == 0 {
            return Err(Error::Invalid("vcpus must be > 0".to_string()));
        }
        if self.mem_mib == 0 {
            return Err(Error::Invalid("mem_mib must be > 0".to_string()));
        }
        if self.cdp_port == 0 {
            return Err(Error::Invalid("cdp_port must be > 0".to_string()));
        }
        Ok(())
    }
}

/// Profile checkpoint captured from a running microVM profile.
#[derive(Debug, Clone)]
pub struct ProfileCheckpoint {
    /// Profile name from which the checkpoint was taken.
    pub profile_name: String,
    /// Sandbox id from which the checkpoint was captured.
    pub sandbox_id: String,
    /// Checkpoint id (Merkle CoW reference).
    pub ckpt_id: String,
    /// Render mode in effect when checkpoint was taken.
    pub render_mode: RenderMode,
}

/// Async trait for Moli browser profile runners backed by hardware-isolated
/// ChronoVM microVMs.
#[async_trait]
pub trait MoliKvmProfileHost: Send + Sync {
    /// Launch an isolated Moli browser profile in a KVM microVM under logical
    /// name `spec.profile_name`.
    ///
    /// # Errors
    /// Propagates provisioning / HTTP errors.
    async fn launch_profile(&self, spec: &ProfileSpec) -> Result<String, Error>;

    /// Sync cookies (write) from the cookie jar into the profile's cookie cache.
    ///
    /// # Errors
    /// Propagates HTTP / write errors.
    async fn sync_cookies(
        &self,
        profile_name: &str,
        cookies: &[CookieJarEntry],
    ) -> Result<(), Error>;

    /// Read cookies (download) from the profile's cookie cache.
    ///
    /// # Errors
    /// Propagates HTTP / decode errors.
    async fn read_cookies(&self, profile_name: &str) -> Result<Vec<CookieJarEntry>, Error>;

    /// Run a CDP automation script on the profile's microVM.
    ///
    /// # Errors
    /// Propagates HTTP / process errors (non-zero exit reported in outcome).
    async fn run_cdp_script(
        &self,
        profile_name: &str,
        script: &str,
        cwd: Option<&str>,
        timeout_secs: Option<u64>,
    ) -> Result<CdpOutcome, Error>;

    /// Capture a Merkle CoW profile checkpoint and return its reference.
    ///
    /// # Errors
    /// Propagates HTTP errors and decode failures.
    async fn capture_profile_checkpoint(
        &self,
        profile_name: &str,
    ) -> Result<ProfileCheckpoint, Error>;

    /// Fork a fresh registered profile from a Merkle CoW checkpoint id.
    ///
    /// # Errors
    /// Propagates HTTP / decode errors.
    async fn fork_profile(
        &self,
        ckpt_id: &str,
        profile_name: &str,
        vcpus: u32,
        mem_mib: u32,
    ) -> Result<String, Error>;

    /// Hibernate the profile's microVM at `$0/hr` (between automation runs).
    ///
    /// # Errors
    /// Propagates HTTP errors.
    async fn sleep_profile(&self, profile_name: &str) -> Result<(), Error>;

    /// Resume the hibernated profile's microVM.
    ///
    /// # Errors
    /// Propagates HTTP errors.
    async fn wake_profile(&self, profile_name: &str) -> Result<(), Error>;

    /// Destroy the profile's microVM idempotently (unknown profiles and
    /// already-destroyed sandboxes succeed).
    ///
    /// # Errors
    /// Propagates non-404 HTTP errors.
    async fn destroy_profile(&self, profile_name: &str) -> Result<(), Error>;
}

/// Outcome of running a CDP automation script on a Moli profile.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CdpOutcome {
    /// Logical profile name the CDP script ran under.
    pub profile_name: String,
    /// Underlying ChronoVM sandbox id.
    pub sandbox_id: String,
    /// Exit code of the CDP script (0 on success).
    pub exit_code: i32,
    /// Clean stdout (sentinels stripped).
    pub stdout: String,
    /// Raw stderr.
    pub stderr: String,
    /// Whether the script succeeded (exit code 0).
    pub success: bool,
}

impl CdpOutcome {
    /// Whether the script succeeded.
    #[must_use]
    pub const fn is_success(&self) -> bool {
        self.exit_code == 0
    }
}

/// Concrete [`MoliKvmProfileHost`] implementation backed by ChronoVM Edge.
pub struct ChronoVmMoliHost {
    engine: ChronoVmEngine,
}

impl ChronoVmMoliHost {
    /// Build a host from an engine.
    ///
    /// # Errors
    /// Propagates engine construction errors.
    pub fn new(engine: ChronoVmEngine) -> Self {
        Self { engine }
    }

    /// Accessor for the underlying engine.
    #[must_use]
    pub const fn engine(&self) -> &ChronoVmEngine {
        &self.engine
    }

    /// Wrap an engine in an [`Arc`] for shared use.
    #[must_use]
    pub fn arc(engine: ChronoVmEngine) -> Arc<Self> {
        Arc::new(Self::new(engine))
    }

    /// Run a parallel profile fanout: fork N profiles from a single
    /// checkpoint, run `script` on each, collect outcomes, and destroy all
    /// forks.
    ///
    /// `tasks` is a slice of `(profile_name, script)` pairs. Each pair
    /// spawns a fresh fork from `ckpt_id`.
    ///
    /// Uses `tokio::task::JoinSet` directly (NEVER nested `tokio::spawn`
    /// inside `joinset.spawn`!).
    ///
    /// # Errors
    /// Returns the first error encountered; continues on individual branch
    /// failures but propagates the first.
    pub async fn run_parallel_profile_fanout(
        &self,
        ckpt_id: &str,
        tasks: &[(&str, &str)],
    ) -> Result<Vec<CdpOutcome>, Error> {
        if tasks.is_empty() {
            return Ok(Vec::new());
        }

        let engine = self.engine.clone_for_parallel();
        let mut joinset = tokio::task::JoinSet::new();

        for (profile_name, script) in tasks {
            let eng = engine.clone_for_parallel();
            let ckpt = ckpt_id.to_string();
            let name = profile_name.to_string();
            let script_str = script.to_string();

            // Spawn a fresh fork and run the CDP script on it.
            let handle = joinset.spawn(async move {
                // Fork from checkpoint under the profile name.
                let sandbox_id = eng
                    .fork_registered_sandbox(&ckpt, &name, 2, 2048)
                    .await?;

                // Run the script with default timeout.
                let outcome = eng
                    .exec_in(&sandbox_id, &script_str, None, Some(300))
                    .await?;

                // Clean up: destroy the fork.
                let _ = eng.destroy_registered_sandbox(&name).await;

                Ok::<CdpOutcome, Error>(CdpOutcome {
                    profile_name: name,
                    sandbox_id,
                    exit_code: outcome.exit_code,
                    stdout: outcome.stdout,
                    stderr: outcome.stderr,
                    success: outcome.exit_code == 0,
                })
            });
            let _ = handle; // JoinSet auto-tracks spawned tasks.
        }

        // Wait for all profiles to complete.
        let mut outcomes: Vec<CdpOutcome> = Vec::new();
        while let Some(result) = joinset.join_next().await {
            match result {
                Ok(Ok(outcome)) => {
                    info!(
                        "profile {} completed (exit {})",
                        outcome.profile_name, outcome.exit_code
                    );
                    outcomes.push(outcome);
                }
                Ok(Err(e)) => {
                    warn!("profile failed: {e}");
                    return Err(e);
                }
                Err(e) => {
                    warn!("profile task panicked: {e}");
                }
            }
        }

        Ok(outcomes)
    }
}

#[async_trait]
impl MoliKvmProfileHost for ChronoVmMoliHost {
    async fn launch_profile(&self, spec: &ProfileSpec) -> Result<String, Error> {
        spec.validate()?;

        let sandbox_id = self
            .engine
            .create_registered_sandbox(
                &spec.profile_name,
                &spec.template,
                spec.vcpus,
                spec.mem_mib,
            )
            .await?;

        info!(
            "moli profile {} ready on sandbox {sandbox_id} (render_mode: {:?})",
            spec.profile_name, spec.render_mode
        );
        Ok(sandbox_id)
    }

    async fn sync_cookies(
        &self,
        profile_name: &str,
        cookies: &[CookieJarEntry],
    ) -> Result<(), Error> {
        let sandbox_id = self.engine.resolve_sandbox_id(profile_name).await;

        let cookies_json = serde_json::to_string_pretty(cookies)
            .map_err(|e| Error::Cookie(format!("serialize cookies: {e}")))?;

        debug!(
            "moli profile {profile_name}: syncing {} cookies",
            cookies.len()
        );

        self.engine
            .write_file_bytes(
                &sandbox_id,
                "/workspace/cookies.json",
                cookies_json.as_bytes(),
                None,
            )
            .await
    }

    async fn read_cookies(&self, profile_name: &str) -> Result<Vec<CookieJarEntry>, Error> {
        let sandbox_id = self.engine.resolve_sandbox_id(profile_name).await;

        debug!("moli profile {profile_name}: reading cookies");
        let bytes = self
            .engine
            .read_file_bytes(&sandbox_id, "/workspace/cookies.json", None)
            .await?;

        let cookies_json = String::from_utf8(bytes)
            .map_err(|e| Error::Cookie(format!("utf8 decode: {e}")))?;

        let cookies: Vec<CookieJarEntry> = serde_json::from_str(&cookies_json)
            .map_err(|e| Error::Cookie(format!("parse cookies: {e}")))?;

        Ok(cookies)
    }

    async fn run_cdp_script(
        &self,
        profile_name: &str,
        script: &str,
        cwd: Option<&str>,
        timeout_secs: Option<u64>,
    ) -> Result<CdpOutcome, Error> {
        let sandbox_id = self.engine.resolve_sandbox_id(profile_name).await;

        debug!(
            "moli profile {profile_name}: running CDP script ({} bytes)",
            script.len()
        );

        let out = self
            .engine
            .exec_in(&sandbox_id, script, cwd, timeout_secs)
            .await?;

        Ok(CdpOutcome {
            profile_name: profile_name.to_string(),
            sandbox_id,
            exit_code: out.exit_code,
            stdout: out.stdout,
            stderr: out.stderr,
            success: out.exit_code == 0,
        })
    }

    async fn capture_profile_checkpoint(
        &self,
        profile_name: &str,
    ) -> Result<ProfileCheckpoint, Error> {
        let sandbox_id = self.engine.resolve_sandbox_id(profile_name).await;
        debug!("moli profile {profile_name}: capturing profile checkpoint");

        let ckpt_id = self.engine.checkpoint_sandbox(&sandbox_id).await?;

        // Attempt to extract render mode from the profile spec if available.
        // For now, default to StructureFirst.
        Ok(ProfileCheckpoint {
            profile_name: profile_name.to_string(),
            sandbox_id,
            ckpt_id,
            render_mode: RenderMode::StructureFirst,
        })
    }

    async fn fork_profile(
        &self,
        ckpt_id: &str,
        profile_name: &str,
        vcpus: u32,
        mem_mib: u32,
    ) -> Result<String, Error> {
        let sandbox_id = self
            .engine
            .fork_registered_sandbox(ckpt_id, profile_name, vcpus, mem_mib)
            .await?;
        info!(
            "moli profile forked as {profile_name} (sandbox {sandbox_id}) from {ckpt_id}"
        );
        Ok(sandbox_id)
    }

    async fn sleep_profile(&self, profile_name: &str) -> Result<(), Error> {
        let sandbox_id = self.engine.resolve_sandbox_id(profile_name).await;
        debug!("moli profile {profile_name}: sleeping at $0/hr");
        self.engine.sleep_sandbox(&sandbox_id).await
    }

    async fn wake_profile(&self, profile_name: &str) -> Result<(), Error> {
        let sandbox_id = self.engine.resolve_sandbox_id(profile_name).await;
        debug!("moli profile {profile_name}: waking");
        self.engine.wake_sandbox(&sandbox_id).await
    }

    async fn destroy_profile(&self, profile_name: &str) -> Result<(), Error> {
        // Idempotent: unregistered names resolve to themselves, and destroy
        // treats 404 as success.
        debug!("moli profile {profile_name}: destroying");
        self.engine.destroy_registered_sandbox(profile_name).await
    }
}