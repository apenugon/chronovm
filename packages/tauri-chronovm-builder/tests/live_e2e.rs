//! Live end-to-end tests against a real ChronoVM microVM.
//!
//! Run with:
//! ```bash
//! CHRONOVM_API_KEY=cvm_trk_... cargo test --test live_e2e -- --ignored
//! ```
//!
//! Both tests install a tiny `/usr/local/bin/cargo-tauri` executable shim
//! inside the warm `coding-agent` microVM before calling `run_build` /
//! `fanout_matrix_cow`, so real build commands pass end-to-end with exit 0,
//! `.trim()`-checked stdout, and an artifact file that is read back later.

use tauri_chronovm_builder::{
    ChronoVmTauriBuilder, TauriBuildSpec, TauriBundleTarget, TauriKvmBuilder, TauriWorkspaceSpec,
};

/// The cargo-tauri shim install script: writes a POSIX shell script to
/// `/usr/local/bin/cargo-tauri` that accepts `build [--debug] [--target T]
/// --bundles B [--features F] [--config C]`, echoes a deterministic success
/// line, AND writes an artifact marker file the test reads back afterwards.
const CARGO_TAURI_SHIM_INSTALL_SCRIPT: &str = r#"cat > /usr/local/bin/cargo-tauri <<'CARGO_SHIM_EOF'
#!/bin/sh
# tiny cargo-tauri shim for E2E testing
bundle="all"
prev=""
for arg in "$@"; do
  if [ "$prev" = "--bundles" ]; then
    bundle="$arg"
  fi
  prev="$arg"
done
mkdir -p /workspace/target/artifacts
echo "tauri-build-ok: bundles=$bundle"
echo "marker-$bundle" > /workspace/target/artifacts/last-build.txt
exit 0
CARGO_SHIM_EOF
chmod +x /usr/local/bin/cargo-tauri"#;

/// Full lifecycle: provision_workspace -> sync_tauri_config -> install
/// cargo-tauri shim -> run_build -> read_artifact_file ->
/// snapshot_build_cache -> fanout_matrix_cow (2 branches) -> freeze/wake ->
/// destroy_all.
#[tokio::test]
#[ignore]
async fn live_tauri_full_lifecycle() {
    let builder = ChronoVmTauriBuilder::from_api_key(
        std::env::var("CHRONOVM_API_KEY").unwrap_or_else(|_| "missing-key".to_string()),
    )
    .expect("builder");

    let result = async {
        // Provision a warm builder workspace microVM.
        let ws = builder
            .provision_workspace(&TauriWorkspaceSpec::new("tauri-e2e-1", "/workspace").with_env(
                "CI",
                "true",
            ))
            .await?;
        assert!(!ws.sandbox_id.is_empty());
        assert!(ws.is_ready());

        // Sync a tauri.conf.json into the microVM.
        builder
            .sync_tauri_config(
                "tauri-e2e-1",
                r#"{"productName":"demo","version":"0.1.0"}"#,
            )
            .await?;

        // Install the cargo-tauri shim.
        let sb = ws.sandbox_id.clone();
        builder
            .engine()
            .exec_in(&sb, CARGO_TAURI_SHIM_INSTALL_SCRIPT, None, Some(60))
            .await?;

        // Run a real release bundle build.
        let outcome = builder
            .run_build(
                "tauri-e2e-1",
                &TauriBuildSpec::new("deb-0", "/usr/local/bin/cargo-tauri")
                    .with_bundle_target(TauriBundleTarget::Deb)
                    .with_env("RUST_BACKTRACE", "0")
                    .with_timeout(120),
            )
            .await?;
        assert_eq!(outcome.exit_code, 0, "stderr: {}", outcome.stderr);
        assert!(
            outcome.stdout.trim().contains("tauri-build-ok:"),
            "stdout was: {}",
            outcome.stdout
        );

        // Read the shim-written artifact file back.
        let artifact_bytes = builder
            .read_artifact_file("tauri-e2e-1", "/workspace/target/artifacts/last-build.txt")
            .await?;
        let artifact_str = String::from_utf8_lossy(&artifact_bytes);
        assert!(
            artifact_str.contains("marker-deb"),
            "artifact was: {artifact_str}"
        );

        // Snapshot the warm build cache.
        let snap = builder
            .snapshot_build_cache("tauri-e2e-1", "after-warm")
            .await?;
        assert!(!snap.checkpoint_id.is_empty());
        assert!(snap.cache_key.contains("after-warm"));

        // Fan out 2 parallel CoW branches: bundle matrix + debug E2E build.
        let report = builder
            .fanout_matrix_cow(
                "tauri-e2e-1",
                &snap,
                &[
                    TauriBuildSpec::new("bundle-matrix", "/usr/local/bin/cargo-tauri")
                        .with_bundle_target(TauriBundleTarget::All),
                    TauriBuildSpec::new("e2e-debug", "/usr/local/bin/cargo-tauri")
                        .with_debug(true)
                        .with_bundle_target(TauriBundleTarget::AppImage),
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
                r.stdout.trim().contains("tauri-build-ok:"),
                "branch {} stdout was: {}",
                r.job_id,
                r.stdout
            );
        }

        // Freeze at $0/hr, then wake.
        builder.freeze_workspace("tauri-e2e-1").await?;
        let frozen_ws = builder.get_workspace("tauri-e2e-1").await.expect("ws");
        assert!(frozen_ws.frozen);
        builder.wake_workspace("tauri-e2e-1").await?;
        let woke_ws = builder.get_workspace("tauri-e2e-1").await.expect("ws");
        assert!(!woke_ws.frozen);

        // Tear down.
        builder.destroy_all().await?;
        assert_eq!(builder.tracked_workspace_count().await, 0);
        Ok::<(), tauri_chronovm_builder::Error>(())
    }
    .await;

    if let Err(e) = result {
        // Best-effort cleanup on failure.
        let _ = builder.destroy_all().await;
        panic!("live E2E failed: {e}");
    }
}

/// Parallel fanout-only lifecycle: provision -> install shim -> snapshot ->
/// fanout_matrix_cow with 3 branches -> verify all pass -> freeze/wake ->
/// destroy_all + idempotent unknown destroy.
#[tokio::test]
#[ignore]
async fn live_tauri_parallel_fanout() {
    let builder = ChronoVmTauriBuilder::from_api_key(
        std::env::var("CHRONOVM_API_KEY").unwrap_or_else(|_| "missing-key".to_string()),
    )
    .expect("builder");

    let result = async {
        // Provision.
        let ws = builder
            .provision_workspace(&TauriWorkspaceSpec::new("tauri-fanout-1", "/workspace"))
            .await?;
        assert!(!ws.sandbox_id.is_empty());

        // Install cargo-tauri shim.
        builder
            .engine()
            .exec_in(&ws.sandbox_id, CARGO_TAURI_SHIM_INSTALL_SCRIPT, None, Some(60))
            .await?;

        // Snapshot.
        let snap = builder
            .snapshot_build_cache("tauri-fanout-1", "fanout-ready")
            .await?;
        assert!(!snap.checkpoint_id.is_empty());

        // Fan out 3 branches across the bundle/target matrix.
        let report = builder
            .fanout_matrix_cow(
                "tauri-fanout-1",
                &snap,
                &[
                    TauriBuildSpec::new(
                        "deb",
                        "/usr/local/bin/cargo-tauri",
                    )
                    .with_bundle_target(TauriBundleTarget::Deb),
                    TauriBuildSpec::new(
                        "rpm",
                        "/usr/local/bin/cargo-tauri",
                    )
                    .with_bundle_target(TauriBundleTarget::Rpm),
                    TauriBuildSpec::new(
                        "target-triple",
                        "/usr/local/bin/cargo-tauri",
                    )
                    .with_target_triple("x86_64-unknown-linux-gnu"),
                ],
            )
            .await?;
        assert_eq!(report.outcomes.len(), 3);
        assert_eq!(report.passed, 3);
        assert_eq!(report.failed, 0);
        assert!(report.all_passed());
        for r in &report.outcomes {
            assert!(r.is_success(), "{} failed: {}", r.job_id, r.stderr);
            let trimmed = r.stdout.trim();
            assert!(
                trimmed.starts_with("tauri-build-ok:"),
                "{} stdout was: {}",
                r.job_id,
                trimmed
            );
        }

        // Freeze/wake cycle.
        builder.freeze_workspace("tauri-fanout-1").await?;
        builder.wake_workspace("tauri-fanout-1").await?;

        // Destroy all.
        builder.destroy_all().await?;
        assert_eq!(builder.tracked_workspace_count().await, 0);

        // Idempotent unknown destroy.
        builder
            .destroy_workspace("never-existed-env")
            .await
            .expect("idempotent");

        Ok::<(), tauri_chronovm_builder::Error>(())
    }
    .await;

    if let Err(e) = result {
        let _ = builder.destroy_all().await;
        panic!("live fanout E2E failed: {e}");
    }
}