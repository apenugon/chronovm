use turborepo_chronovm_runner::{
    ChronoVmTurboRunner, PrepareMonorepoRequest, TurboCacheSnapshot, TurboRunner, TurboSizing,
    TurboTaskSpec,
};

/// Full lifecycle: prepare_monorepo -> put_workspace_file -> run_turbo_task ->
/// get_workspace_file -> snapshot_warm_cache -> 2x parallel CoW
/// fanout_tasks_cow -> freeze/wake -> teardown_all.
#[tokio::test]
#[ignore]
async fn live_turborepo_full_lifecycle() {
    let runner = ChronoVmTurboRunner::from_api_key(
        std::env::var("CHRONOVM_API_KEY").unwrap_or_else(|_| "missing-key".to_string()),
    )
    .expect("runner");

    let result = async {
        // Warm the monorepo once in a fresh microVM.
        let prepared = runner
            .prepare_monorepo(&PrepareMonorepoRequest::new(
                "turborepo-e2e-monorepo",
                "sha256:e2e-lockfile",
            ))
            .await?;
        assert_eq!(prepared.workspace_id, "turborepo-e2e-monorepo");

        // Write a monorepo marker file into the warm workspace.
        let file_bytes = b"{\"name\": \"turborepo-e2e\", \"private\": true}\n";
        runner
            .put_workspace_file(
                "turborepo-e2e-monorepo",
                "/workspace/package.json",
                file_bytes,
            )
            .await?;

        // Install a minimal turbo CLI shim inside the warm microVM so both
        // single-task and parallel CoW fanout runs verify real `turbo run` execution.
        let turbo_shim = b"#!/bin/sh\necho \"TURBO_OK:$*\"\n";
        runner
            .put_workspace_file("turborepo-e2e-monorepo", "/usr/local/bin/turbo", turbo_shim)
            .await?;
        let sandbox_id = runner
            .engine()
            .resolve_sandbox_id("turborepo-e2e-monorepo")
            .await;
        runner
            .engine()
            .exec_in(
                &sandbox_id,
                "chmod +x /usr/local/bin/turbo",
                None,
                Some(30),
            )
            .await?;

        // Run a real `turbo run build` task with cwd + env + timeout.
        let outcome = runner
            .run_turbo_task(
                "turborepo-e2e-monorepo",
                &TurboTaskSpec::new("build")
                    .with_cwd("/workspace")
                    .with_env("TURBO_E2E", "warm-cache")
                    .with_timeout(60),
            )
            .await?;
        assert_eq!(outcome.exit_code, 0);
        assert!(outcome.stdout.trim().contains("TURBO_OK:run build"));
        assert!(outcome.duration_ms < 60_000);

        // Also verify `--filter=` argument passing.
        let filtered = runner
            .run_turbo_task(
                "turborepo-e2e-monorepo",
                &TurboTaskSpec::new("build").with_filter("@turborepo/e2e"),
            )
            .await?;
        assert_eq!(filtered.exit_code, 0);
        assert!(filtered.stdout.trim().contains("@turborepo/e2e"));

        // Read the marker file back (base64 transport correctness).
        let read_back = runner
            .get_workspace_file("turborepo-e2e-monorepo", "/workspace/package.json")
            .await?;
        assert_eq!(read_back, file_bytes);

        // Snapshot the warm monorepo (Merkle CoW).
        let snapshot: TurboCacheSnapshot = runner
            .snapshot_warm_cache("turborepo-e2e-monorepo")
            .await?;
        assert!(!snapshot.checkpoint_id.is_empty());
        assert_eq!(snapshot.lockfile_hash, "sha256:e2e-lockfile");

        // Fan out two parallel CoW branches (up to 32 vCPU on Pro).
        let report = runner
            .fanout_tasks_cow(
                &snapshot,
                &[
                    TurboTaskSpec::new("build").with_filter("@turborepo/web"),
                    TurboTaskSpec::new("lint").with_filter("@turborepo/api"),
                ],
                &TurboSizing { vcpus: 32, mem_mib: 8192 },
            )
            .await?;
        assert_eq!(report.checkpoint_id, snapshot.checkpoint_id);
        assert_eq!(report.total(), 2);
        assert_eq!(report.passed + report.failed, 2);

        // Freeze the warm cache at $0/hr, then wake it.
        runner.freeze_warm_cache("turborepo-e2e-monorepo").await?;
        runner.wake_warm_cache("turborepo-e2e-monorepo").await?;

        // Tear everything down idempotently (workspace + branches).
        runner.teardown_workspace("turborepo-e2e-monorepo").await?;

        Ok::<(), turborepo_chronovm_runner::Error>(())
    }
    .await;

    // Always cleanup on completion.
    let _ = runner.teardown_all().await;
    result.expect("live lifecycle");
}

/// Tearing down an unknown workspace must be idempotent (no error).
#[tokio::test]
#[ignore]
async fn live_turborepo_idempotent_teardown_unknown_workspace() {
    let runner = ChronoVmTurboRunner::from_api_key(
        std::env::var("CHRONOVM_API_KEY").unwrap_or_else(|_| "missing-key".to_string()),
    )
    .expect("runner");

    let result = runner.teardown_workspace("does-not-exist").await;
    let _ = runner.teardown_all().await;
    assert!(result.is_ok());
}