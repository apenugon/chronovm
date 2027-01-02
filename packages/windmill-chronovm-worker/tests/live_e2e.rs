use windmill_chronovm_worker::{
    ChronoVmWindmillWorker, WindmillJobSpec, WindmillKvmWorker, WindmillScriptLanguage,
    WindmillWorkerReason, WindmillWorkerSpec,
};

/// Full lifecycle: provision_worker -> put_script -> execute_job ->
/// get_artifact -> snapshot_flow_state -> 2x parallel CoW fanout_flow_branches
/// with standard POSIX shell/python3 commands -> suspend_for_approval /
/// resume_after_approval -> teardown_worker + teardown_all.
#[tokio::test]
#[ignore]
async fn live_windmill_full_lifecycle() {
    let worker = ChronoVmWindmillWorker::from_api_key(
        std::env::var("CHRONOVM_API_KEY").unwrap_or_else(|_| "missing-key".to_string()),
    )
    .expect("worker");

    let result = async {
        // Provision a hardware-isolated Windmill script worker.
        let w = worker
            .provision_worker(
                &WindmillWorkerSpec::new("windmill-e2e-worker", "/workspace")
                    .with_reason(WindmillWorkerReason::UntrustedScript)
                    .with_env("CI", "true"),
            )
            .await?;
        assert!(!w.sandbox_id.is_empty());
        assert!(w.is_ready());

        // Put a Python script into the microVM (base64 transport).
        let script_path = worker
            .put_script(
                "windmill-e2e-worker",
                Some("/workspace/report.py"),
                b"print('windmill-e2e')\n",
            )
            .await?;
        assert_eq!(script_path, "/workspace/report.py");

        // Execute a job: POSIX env export + cwd support, standard shell.
        let job_result = worker
            .execute_job(
                "windmill-e2e-worker",
                &WindmillJobSpec::new(
                    "smoke",
                    WindmillScriptLanguage::Bash,
                    "echo windmill-e2e && uname -r && pwd",
                )
                .with_env("WINDMILL_JOB", "remote-kvm")
                .with_timeout(60),
            )
            .await?;
        assert_eq!(job_result.exit_code, 0);
        assert!(job_result.stdout.trim().contains("windmill-e2e"));
        assert!(job_result.stdout.trim().contains("/workspace"));
        assert!(job_result.is_success());

        // Run a real python3 script through put_script + language invocation.
        let py_job = worker
            .execute_job(
                "windmill-e2e-worker",
                &WindmillJobSpec::new(
                    "python-smoke",
                    WindmillScriptLanguage::Python,
                    "python3 report.py",
                )
                .with_cwd("/workspace")
                .with_timeout(60),
            )
            .await?;
        assert!(py_job.is_success(), "stderr: {}", py_job.stderr);

        // Put an artifact and read it back (base64 roundtrip).
        let artifact_bytes = b"windmill-artifact-e2e\n";
        worker
            .put_script(
                "windmill-e2e-worker",
                Some("/workspace/artifact.txt"),
                artifact_bytes,
            )
            .await?;
        let read_back = worker
            .get_artifact("windmill-e2e-worker", "/workspace/artifact.txt")
            .await?;
        assert_eq!(read_back, artifact_bytes);

        // Flow-state snapshot (Merkle CoW).
        let ckpt = worker
            .snapshot_flow_state("windmill-e2e-worker", "after-smoke")
            .await?;
        assert!(!ckpt.checkpoint_id.is_empty());
        assert!(ckpt.cache_key.contains("after-smoke"));

        // Fan out two parallel CoW branches running standard POSIX/python3 steps.
        let report = worker
            .fanout_flow_branches(
                "windmill-e2e-worker",
                &ckpt,
                &[
                    WindmillJobSpec::new("branch-a", WindmillScriptLanguage::Bash, "echo branch-a-ok"),
                    WindmillJobSpec::new(
                        "branch-b",
                        WindmillScriptLanguage::Bash,
                        "echo branch-b-ok && test -f /workspace/artifact.txt",
                    ),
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

        // Verify a fork inherited the artifact (CoW correctness) and runs
        // jobs cleanly through the parent-engine + parent-domain registration.
        let forked_bytes = worker
            .get_artifact("windmill-e2e-worker-fanout-0", "/workspace/artifact.txt")
            .await?;
        assert_eq!(forked_bytes, artifact_bytes);

        let branch_job = worker
            .execute_job(
                "windmill-e2e-worker-fanout-0",
                &WindmillJobSpec::new(
                    "branch-exec",
                    WindmillScriptLanguage::Bash,
                    "echo branch-exec-ok",
                )
                .with_timeout(60),
            )
            .await?;
        assert!(branch_job.is_success());
        assert!(branch_job.stdout.trim().contains("branch-exec-ok"));

        // Suspend the idle worker awaiting human approval at $0/hr, then resume.
        worker
            .suspend_for_approval("windmill-e2e-worker")
            .await?;
        assert!(!worker
            .get_worker("windmill-e2e-worker")
            .await
            .expect("worker")
            .is_ready());
        worker
            .resume_after_approval("windmill-e2e-worker")
            .await?;
        assert!(worker
            .get_worker("windmill-e2e-worker")
            .await
            .expect("worker")
            .is_ready());

        // Tear down individual workers, then everything remaining.
        worker.teardown_worker("windmill-e2e-worker").await?;
        worker.teardown_worker("windmill-e2e-worker-fanout-0").await?;
        worker.teardown_worker("windmill-e2e-worker-fanout-1").await?;
        worker.teardown_all().await?;

        Ok::<(), windmill_chronovm_worker::Error>(())
    }
    .await;

    // Always cleanup on completion.
    let _ = worker.teardown_all().await;
    result.expect("live lifecycle");
}

/// Tearing down a worker that was never provisioned must be idempotent (no error).
#[tokio::test]
#[ignore]
async fn live_windmill_idempotent_teardown_unknown_worker() {
    let worker = ChronoVmWindmillWorker::from_api_key(
        std::env::var("CHRONOVM_API_KEY").unwrap_or_else(|_| "missing-key".to_string()),
    )
    .expect("worker");

    let result = worker.teardown_worker("does-not-exist").await;
    let _ = worker.teardown_all().await;
    assert!(result.is_ok());
}