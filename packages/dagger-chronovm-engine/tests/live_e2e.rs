use dagger_chronovm_engine::{
    ChronoVmDaggerEngine, DaggerEnvSpec, DaggerEnvReason, DaggerKvmEngine, PipelineStep,
};

/// Full lifecycle: create_env -> import_file -> run_step -> export_file ->
/// checkpoint_layer -> 2x parallel CoW fanout_steps_cow with standard POSIX
/// shell commands -> pause_env/resume_env -> destroy_env + destroy_all.
#[tokio::test]
#[ignore]
async fn live_dagger_full_lifecycle() {
    let engine = ChronoVmDaggerEngine::from_api_key(
        std::env::var("CHRONOVM_API_KEY").unwrap_or_else(|_| "missing-key".to_string()),
    )
    .expect("engine");

    let result = async {
        // Create a hardware-isolated Dagger pipeline environment.
        let env = engine
            .create_env(
                &DaggerEnvSpec::new("dagger-e2e-env", "/workspace")
                    .with_reason(DaggerEnvReason::ParallelCoWFanout)
                    .with_env("CI", "true"),
            )
            .await?;
        assert!(!env.sandbox_id.is_empty());
        assert!(env.is_ready());

        // Import a file into the microVM.
        let file_bytes = b"{\"pipeline\":\"e2e\",\"engine\":\"chronovm\"}\n";
        engine
            .import_file("dagger-e2e-env", "/workspace/dagger.json", file_bytes)
            .await?;

        // Run a pipeline step: POSIX env export + cwd support, standard shell.
        let step_result = engine
            .run_step(
                "dagger-e2e-env",
                &PipelineStep::new("smoke", "echo dagger-e2e && uname -r && pwd")
                    .with_env("DAGGER_STEP", "remote-kvm")
                    .with_timeout(60),
            )
            .await?;
        assert_eq!(step_result.exit_code, 0);
        assert!(step_result.stdout.trim().contains("dagger-e2e"));
        assert!(step_result.stdout.trim().contains("/workspace"));

        // Export the file back out (base64 roundtrip).
        let read_back = engine
            .export_file("dagger-e2e-env", "/workspace/dagger.json")
            .await?;
        assert_eq!(read_back, file_bytes);

        // Layer checkpoint (Merkle CoW).
        let ckpt = engine
            .checkpoint_layer("dagger-e2e-env", "after-smoke")
            .await?;
        assert!(!ckpt.checkpoint_id.is_empty());
        assert!(ckpt.cache_key.contains("after-smoke"));

        // Fan out two parallel CoW branches running standard POSIX steps.
        let report = engine
            .fanout_steps_cow(
                "dagger-e2e-env",
                &ckpt,
                &[
                    PipelineStep::new("branch-a", "echo branch-a-ok"),
                    PipelineStep::new("branch-b", "echo branch-b-ok && test -f /workspace/dagger.json"),
                ],
            )
            .await?;
        assert_eq!(report.results.len(), 2);
        assert_eq!(report.passed, 2, "both fanout branches must pass");
        assert_eq!(report.failed, 0);
        assert!(report.all_passed());
        for r in &report.results {
            assert!(r.is_success());
        }
        assert!(report
            .results
            .iter()
            .any(|r| r.stdout.trim().contains("branch-a-ok")));
        assert!(report
            .results
            .iter()
            .any(|r| r.stdout.trim().contains("branch-b-ok")));

        // Verify a fork inherited the file (CoW correctness) and runs steps
        // cleanly through the parent-engine + parent-domain registration.
        let forked_bytes = engine
            .export_file("dagger-e2e-env-fanout-0", "/workspace/dagger.json")
            .await?;
        assert_eq!(forked_bytes, file_bytes);

        let branch_step = engine
            .run_step(
                "dagger-e2e-env-fanout-0",
                &PipelineStep::new("branch-exec", "echo branch-exec-ok").with_timeout(60),
            )
            .await?;
        assert!(branch_step.is_success());
        assert!(branch_step.stdout.trim().contains("branch-exec-ok"));

        // Pause the idle environment at $0/hr, then resume it.
        engine.pause_env("dagger-e2e-env").await?;
        assert!(!engine
            .get_env("dagger-e2e-env")
            .await
            .expect("env")
            .is_ready());
        engine.resume_env("dagger-e2e-env").await?;
        assert!(engine
            .get_env("dagger-e2e-env")
            .await
            .expect("env")
            .is_ready());

        // Destroy individual environments, then everything remaining.
        engine.destroy_env("dagger-e2e-env").await?;
        engine.destroy_env("dagger-e2e-env-fanout-0").await?;
        engine.destroy_env("dagger-e2e-env-fanout-1").await?;
        engine.destroy_all().await?;

        Ok::<(), dagger_chronovm_engine::Error>(())
    }
    .await;

    // Always cleanup on completion.
    let _ = engine.destroy_all().await;
    result.expect("live lifecycle");
}

/// Destroying an environment that was never created must be idempotent (no error).
#[tokio::test]
#[ignore]
async fn live_dagger_idempotent_destroy_unknown_env() {
    let engine = ChronoVmDaggerEngine::from_api_key(
        std::env::var("CHRONOVM_API_KEY").unwrap_or_else(|_| "missing-key".to_string()),
    )
    .expect("engine");

    let result = engine.destroy_env("does-not-exist").await;
    let _ = engine.destroy_all().await;
    assert!(result.is_ok());
}