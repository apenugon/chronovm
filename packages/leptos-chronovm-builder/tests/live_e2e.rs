//! Live end-to-end tests against a real ChronoVM microVM.
//!
//! Run with:
//! ```bash
//! CHRONOVM_API_KEY=cvm_trk_... cargo test --test live_e2e -- --ignored
//! ```
//!
//! Both tests install a tiny `/usr/local/bin/cargo-leptos` executable shim
//! inside the warm `coding-agent` microVM before calling `run_job` /
//! `fanout_jobs_cow`, so real job commands pass end-to-end with exit 0 and
//! `.trim()`-checked `leptos-ok:` stdout.

use leptos_chronovm_builder::{
    ChronoVmLeptosBuilder, LeptosJobSpec, LeptosKvmBuilder, LeptosSubcommand, LeptosWorkspaceSpec,
};

/// The cargo-leptos shim install script: writes a POSIX shell script to
/// `/usr/local/bin/cargo-leptos` that accepts `leptos <subcommand>
/// [--release] [--split] [--project P] [--bin-features F] [--lib-features F]`,
/// echoes a deterministic `leptos-ok:` line on stdout, and exits 0.
const CARGO_LEPTOS_SHIM_INSTALL_SCRIPT: &str = r#"cat > /usr/local/bin/cargo-leptos <<'CL_SHIM_EOF'
#!/bin/sh
# tiny cargo-leptos shim for E2E testing
subcommand="build"
prev=""
for arg in "$@"; do
  if [ "$prev" = "leptos" ]; then
    subcommand="$arg"
  fi
  prev="$arg"
done
echo "leptos-ok: subcommand=$subcommand"
exit 0
CL_SHIM_EOF
chmod +x /usr/local/bin/cargo-leptos"#;

/// Full lifecycle: provision_workspace -> sync_cargo_toml -> install
/// cargo-leptos shim -> run_job -> read_workspace_file -> snapshot_build_cache
/// -> fanout_jobs_cow (2 branches) -> freeze/wake -> destroy_all.
#[tokio::test]
#[ignore]
async fn live_leptos_full_lifecycle() {
    let builder = ChronoVmLeptosBuilder::from_api_key(
        std::env::var("CHRONOVM_API_KEY").unwrap_or_else(|_| "missing-key".to_string()),
    )
    .expect("builder");

    let result = async {
        // Provision a warm builder workspace microVM.
        let ws = builder
            .provision_workspace(&LeptosWorkspaceSpec::new("leptos-e2e-1", "/workspace").with_env(
                "CI",
                "true",
            ))
            .await?;
        assert!(!ws.sandbox_id.is_empty());
        assert!(ws.is_ready());

        // Sync a Cargo.toml into the microVM.
        builder
            .sync_cargo_toml(
                "leptos-e2e-1",
                "[package]\nname = \"leptos-app\"\n",
            )
            .await?;

        // Install the cargo-leptos shim.
        let sb = ws.sandbox_id.clone();
        builder
            .engine()
            .exec_in(&sb, CARGO_LEPTOS_SHIM_INSTALL_SCRIPT, None, Some(60))
            .await?;

        // Run a real release build.
        let outcome = builder
            .run_job(
                "leptos-e2e-1",
                &LeptosJobSpec::new("web-0", LeptosSubcommand::Build, "cargo")
                    .with_runner("/usr/local/bin/cargo-leptos")
                    .with_release(true)
                    .with_env("RUST_BACKTRACE", "0")
                    .with_timeout(120),
            )
            .await?;
        assert_eq!(outcome.exit_code, 0, "stderr: {}", outcome.stderr);
        assert!(
            outcome.stdout.trim().contains("leptos-ok:"),
            "stdout was: {}",
            outcome.stdout
        );

        // Read the synced Cargo.toml back out.
        let artifact_bytes = builder
            .read_workspace_file("leptos-e2e-1", "/workspace/Cargo.toml")
            .await?;
        let artifact_str = String::from_utf8_lossy(&artifact_bytes);
        assert!(
            artifact_str.contains("leptos-app"),
            "artifact was: {artifact_str}"
        );

        // Snapshot the warm build cache.
        let snap = builder
            .snapshot_build_cache("leptos-e2e-1", "after-warm")
            .await?;
        assert!(!snap.checkpoint_id.is_empty());
        assert!(snap.cache_key.contains("after-warm"));

        // Fan out 2 parallel CoW branches: test + end-to-end matrix.
        let report = builder
            .fanout_jobs_cow(
                "leptos-e2e-1",
                &snap,
                &[
                    LeptosJobSpec::new("test-matrix", LeptosSubcommand::Test, "cargo")
                        .with_runner("/usr/local/bin/cargo-leptos"),
                    LeptosJobSpec::new("e2e-check", LeptosSubcommand::EndToEnd, "cargo")
                        .with_runner("/usr/local/bin/cargo-leptos")
                        .with_split(true),
                ],
            )
            .await?;
        assert_eq!(report.outcomes.len(), 2);
        assert_eq!(report.passed, 2, "both fanout branches must pass");
        assert_eq!(report.failed, 0);
        assert!(report.all_passed());
        for r in &report.outcomes {
            assert!(r.is_success(), "branch {} failed: {}", r.job_id, r.stderr);
            assert!(
                r.stdout.trim().contains("leptos-ok:"),
                "branch {} stdout was: {}",
                r.job_id,
                r.stdout
            );
        }

        // Freeze at $0/hr, then wake.
        builder.freeze_workspace("leptos-e2e-1").await?;
        let frozen_ws = builder.get_workspace("leptos-e2e-1").await.expect("ws");
        assert!(frozen_ws.frozen);
        builder.wake_workspace("leptos-e2e-1").await?;
        let woke_ws = builder.get_workspace("leptos-e2e-1").await.expect("ws");
        assert!(!woke_ws.frozen);

        // Tear down.
        builder.destroy_all().await?;
        assert_eq!(builder.tracked_workspace_count().await, 0);
        Ok::<(), leptos_chronovm_builder::Error>(())
    }
    .await;

    if let Err(e) = result {
        // Best-effort cleanup on failure.
        let _ = builder.destroy_all().await;
        panic!("live E2E failed: {e}");
    }
}

/// Parallel fanout-only lifecycle: provision -> install shim -> snapshot ->
/// fanout_jobs_cow with 2 branches -> verify all pass -> freeze/wake ->
/// destroy_all + idempotent unknown destroy.
#[tokio::test]
#[ignore]
async fn live_leptos_parallel_fanout() {
    let builder = ChronoVmLeptosBuilder::from_api_key(
        std::env::var("CHRONOVM_API_KEY").unwrap_or_else(|_| "missing-key".to_string()),
    )
    .expect("builder");

    let result = async {
        // Provision.
        let ws = builder
            .provision_workspace(&LeptosWorkspaceSpec::new("leptos-fanout-1", "/workspace"))
            .await?;
        assert!(!ws.sandbox_id.is_empty());

        // Install cargo-leptos shim.
        builder
            .engine()
            .exec_in(&ws.sandbox_id, CARGO_LEPTOS_SHIM_INSTALL_SCRIPT, None, Some(60))
            .await?;

        // Snapshot.
        let snap = builder
            .snapshot_build_cache("leptos-fanout-1", "fanout-ready")
            .await?;
        assert!(!snap.checkpoint_id.is_empty());

        // Fan out 2 CoW branches across the subcommand matrix.
        let report = builder
            .fanout_jobs_cow(
                "leptos-fanout-1",
                &snap,
                &[
                    LeptosJobSpec::new("build", LeptosSubcommand::Build, "cargo")
                        .with_runner("/usr/local/bin/cargo-leptos"),
                    LeptosJobSpec::new("watch-once", LeptosSubcommand::WatchOnce, "cargo")
                        .with_runner("/usr/local/bin/cargo-leptos"),
                ],
            )
            .await?;
        assert_eq!(report.outcomes.len(), 2);
        assert_eq!(report.passed, 2);
        assert_eq!(report.failed, 0);
        assert!(report.all_passed());
        for r in &report.outcomes {
            assert!(r.is_success(), "{} failed: {}", r.job_id, r.stderr);
            let trimmed = r.stdout.trim();
            assert!(
                trimmed.contains("leptos-ok:"),
                "{} stdout was: {}",
                r.job_id,
                trimmed
            );
        }

        // Freeze/wake cycle.
        builder.freeze_workspace("leptos-fanout-1").await?;
        builder.wake_workspace("leptos-fanout-1").await?;

        // Destroy all.
        builder.destroy_all().await?;
        assert_eq!(builder.tracked_workspace_count().await, 0);

        // Idempotent unknown destroy.
        builder
            .destroy_workspace("never-existed-env")
            .await
            .expect("idempotent");

        Ok::<(), leptos_chronovm_builder::Error>(())
    }
    .await;

    if let Err(e) = result {
        let _ = builder.destroy_all().await;
        panic!("live fanout E2E failed: {e}");
    }
}