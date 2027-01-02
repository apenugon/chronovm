//! Live end-to-end tests against a real ChronoVM microVM.
//!
//! Run with:
//! ```bash
//! CHRONOVM_API_KEY=cvm_trk_... cargo test --test live_e2e -- --ignored
//! ```
//!
//! Both tests install a tiny `/usr/local/bin/dx` executable shim inside the
//! warm `coding-agent` microVM before calling `run_build` /
//! `fanout_platforms_cow`, so real build commands pass end-to-end with exit 0,
//! `.trim()`-checked stdout, and an artifact file that is read back later.

use dioxus_chronovm_builder::{
    ChronoVmDioxusBuilder, DioxusBuildSpec, DioxusKvmBuilder, DioxusPlatform, DioxusWorkspaceSpec,
};

/// The dx shim install script: writes a POSIX shell script to
/// `/usr/local/bin/dx` that accepts `build --platform P [--release]
/// [--features F] [--package PKG] [--out-dir D]`, echoes a deterministic
/// `dx-build-ok:` line, AND writes an artifact marker file the test reads back
/// afterwards.
const DX_SHIM_INSTALL_SCRIPT: &str = r#"cat > /usr/local/bin/dx <<'DX_SHIM_EOF'
#!/bin/sh
# tiny dx shim for E2E testing
platform="web"
prev=""
for arg in "$@"; do
  if [ "$prev" = "--platform" ]; then
    platform="$arg"
  fi
  prev="$arg"
done
mkdir -p /workspace/target/dioxus/artifacts
echo "dx-build-ok: platform=$platform"
echo "marker-$platform" > /workspace/target/dioxus/artifacts/last-build.txt
exit 0
DX_SHIM_EOF
chmod +x /usr/local/bin/dx"#;

/// Full lifecycle: provision_workspace -> sync_dioxus_toml -> install dx shim
/// -> run_build -> read_artifact_file -> snapshot_build_cache ->
/// fanout_platforms_cow (2 branches) -> freeze/wake -> destroy_all.
#[tokio::test]
#[ignore]
async fn live_dioxus_full_lifecycle() {
    let builder = ChronoVmDioxusBuilder::from_api_key(
        std::env::var("CHRONOVM_API_KEY").unwrap_or_else(|_| "missing-key".to_string()),
    )
    .expect("builder");

    let result = async {
        // Provision a warm builder workspace microVM.
        let ws = builder
            .provision_workspace(&DioxusWorkspaceSpec::new("dioxus-e2e-1", "/workspace").with_env(
                "CI",
                "true",
            ))
            .await?;
        assert!(!ws.sandbox_id.is_empty());
        assert!(ws.is_ready());

        // Sync a Dioxus.toml into the microVM.
        builder
            .sync_dioxus_toml(
                "dioxus-e2e-1",
                "application = \"dioxus-app\"\n",
            )
            .await?;

        // Install the dx shim.
        let sb = ws.sandbox_id.clone();
        builder
            .engine()
            .exec_in(&sb, DX_SHIM_INSTALL_SCRIPT, None, Some(60))
            .await?;

        // Run a real release web build.
        let outcome = builder
            .run_build(
                "dioxus-e2e-1",
                &DioxusBuildSpec::new("web-0", "/usr/local/bin/dx")
                    .with_platform(DioxusPlatform::Web)
                    .with_release(true)
                    .with_env("RUST_BACKTRACE", "0")
                    .with_timeout(120),
            )
            .await?;
        assert_eq!(outcome.exit_code, 0, "stderr: {}", outcome.stderr);
        assert!(
            outcome.stdout.trim().contains("dx-build-ok:"),
            "stdout was: {}",
            outcome.stdout
        );

        // Read the shim-written artifact file back.
        let artifact_bytes = builder
            .read_artifact_file(
                "dioxus-e2e-1",
                "/workspace/target/dioxus/artifacts/last-build.txt",
            )
            .await?;
        let artifact_str = String::from_utf8_lossy(&artifact_bytes);
        assert!(
            artifact_str.contains("marker-web"),
            "artifact was: {artifact_str}"
        );

        // Snapshot the warm build cache.
        let snap = builder
            .snapshot_build_cache("dioxus-e2e-1", "after-warm")
            .await?;
        assert!(!snap.checkpoint_id.is_empty());
        assert!(snap.cache_key.contains("after-warm"));

        // Fan out 2 parallel CoW branches: desktop + fullstack platform matrix.
        let report = builder
            .fanout_platforms_cow(
                "dioxus-e2e-1",
                &snap,
                &[
                    DioxusBuildSpec::new("desktop-matrix", "/usr/local/bin/dx")
                        .with_platform(DioxusPlatform::Desktop),
                    DioxusBuildSpec::new("fullstack-check", "/usr/local/bin/dx")
                        .with_platform(DioxusPlatform::Fullstack)
                        .with_release(false),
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
                r.stdout.trim().contains("dx-build-ok:"),
                "branch {} stdout was: {}",
                r.job_id,
                r.stdout
            );
        }

        // Freeze at $0/hr, then wake.
        builder.freeze_workspace("dioxus-e2e-1").await?;
        let frozen_ws = builder.get_workspace("dioxus-e2e-1").await.expect("ws");
        assert!(frozen_ws.frozen);
        builder.wake_workspace("dioxus-e2e-1").await?;
        let woke_ws = builder.get_workspace("dioxus-e2e-1").await.expect("ws");
        assert!(!woke_ws.frozen);

        // Tear down.
        builder.destroy_all().await?;
        assert_eq!(builder.tracked_workspace_count().await, 0);
        Ok::<(), dioxus_chronovm_builder::Error>(())
    }
    .await;

    if let Err(e) = result {
        // Best-effort cleanup on failure.
        let _ = builder.destroy_all().await;
        panic!("live E2E failed: {e}");
    }
}

/// Parallel fanout-only lifecycle: provision -> install shim -> snapshot ->
/// fanout_platforms_cow with 3 branches -> verify all pass -> freeze/wake ->
/// destroy_all + idempotent unknown destroy.
#[tokio::test]
#[ignore]
async fn live_dioxus_parallel_fanout() {
    let builder = ChronoVmDioxusBuilder::from_api_key(
        std::env::var("CHRONOVM_API_KEY").unwrap_or_else(|_| "missing-key".to_string()),
    )
    .expect("builder");

    let result = async {
        // Provision.
        let ws = builder
            .provision_workspace(&DioxusWorkspaceSpec::new("dioxus-fanout-1", "/workspace"))
            .await?;
        assert!(!ws.sandbox_id.is_empty());

        // Install dx shim.
        builder
            .engine()
            .exec_in(&ws.sandbox_id, DX_SHIM_INSTALL_SCRIPT, None, Some(60))
            .await?;

        // Snapshot.
        let snap = builder
            .snapshot_build_cache("dioxus-fanout-1", "fanout-ready")
            .await?;
        assert!(!snap.checkpoint_id.is_empty());

        // Fan out 3 branches across the platform matrix.
        let report = builder
            .fanout_platforms_cow(
                "dioxus-fanout-1",
                &snap,
                &[
                    DioxusBuildSpec::new(
                        "web",
                        "/usr/local/bin/dx",
                    )
                    .with_platform(DioxusPlatform::Web),
                    DioxusBuildSpec::new(
                        "desktop",
                        "/usr/local/bin/dx",
                    )
                    .with_platform(DioxusPlatform::Desktop),
                    DioxusBuildSpec::new(
                        "static-generation",
                        "/usr/local/bin/dx",
                    )
                    .with_platform(DioxusPlatform::StaticGeneration),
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
                trimmed.starts_with("dx-build-ok:"),
                "{} stdout was: {}",
                r.job_id,
                trimmed
            );
        }

        // Freeze/wake cycle.
        builder.freeze_workspace("dioxus-fanout-1").await?;
        builder.wake_workspace("dioxus-fanout-1").await?;

        // Destroy all.
        builder.destroy_all().await?;
        assert_eq!(builder.tracked_workspace_count().await, 0);

        // Idempotent unknown destroy.
        builder
            .destroy_workspace("never-existed-env")
            .await
            .expect("idempotent");

        Ok::<(), dioxus_chronovm_builder::Error>(())
    }
    .await;

    if let Err(e) = result {
        let _ = builder.destroy_all().await;
        panic!("live fanout E2E failed: {e}");
    }
}