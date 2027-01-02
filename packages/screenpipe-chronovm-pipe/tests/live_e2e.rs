use screenpipe_chronovm_pipe::{
    PipeContextPayload, PipeRunSpec, PipeTrustPolicy, ScreenpipeKvmBackend,
    ChronoVmScreenpipeBackend,
};

/// Full lifecycle: provision_pipe_vm → sync_context_json → execute_pipe →
/// read_pipe_output → snapshot_pipe_state → 2x parallel CoW fanout
/// with standard POSIX shell/python3 commands → sleep_between_triggers /
/// wake_for_trigger → destroy_pipe_vm + destroy_all.
#[tokio::test]
#[ignore]
async fn live_screenpipe_full_lifecycle() {
    let backend = ChronoVmScreenpipeBackend::from_api_key(
        std::env::var("CHRONOVM_API_KEY").unwrap_or_else(|_| "missing-key".to_string()),
    )
    .expect("backend");

    let result = async {
        // Provision a hardware-isolated pipe VM.
        let vm = backend
            .provision_pipe_vm("screenpipe-e2e-pipe", "/workspace", &PipeTrustPolicy::default_for_community_pipes())
            .await?;
        assert!(!vm.sandbox_id.is_empty());
        assert!(vm.is_ready());

        // Sync a JSON context payload.
        let context = PipeContextPayload::new()
            .with_ocr_frames(vec!["Hello world".to_string()])
            .with_transcript_chunks(vec!["test transcript".to_string()])
            .with_app_name("Firefox")
            .with_window_title("docs.rs");
        backend
            .sync_context_json("screenpipe-e2e-pipe", &context)
            .await?;

        // Execute a pipe: POSIX env export + cwd support, standard shell.
        let outcome = backend
            .execute_pipe(
                "screenpipe-e2e-pipe",
                &PipeRunSpec::new("smoke", "echo screenpipe-e2e && uname -r && pwd")
                    .with_env("PIPE_ID", "remote-kvm")
                    .with_timeout(60),
            )
            .await?;
        assert_eq!(outcome.exit_code, 0);
        assert!(outcome.stdout.trim().contains("screenpipe-e2e"));
        assert!(outcome.stdout.trim().contains("/workspace"));
        assert!(outcome.is_success());

        // Read the synced context JSON back.
        let context_bytes = backend
            .read_pipe_output("screenpipe-e2e-pipe", "/workspace/.screenpipe/context.json")
            .await?;
        let parsed = PipeContextPayload::from_json(&context_bytes)?;
        assert_eq!(parsed.app_name.as_deref(), Some("Firefox"));

        // Write an artifact and read it back.
        let artifact_bytes = b"screenpipe-artifact-e2e\n";
        backend
            .execute_pipe(
                "screenpipe-e2e-pipe",
                &PipeRunSpec::new("write-artifact", "printf 'screenpipe-artifact-e2e\\n' > /workspace/artifact.txt"),
            )
            .await?;
        let read_back = backend
            .read_pipe_output("screenpipe-e2e-pipe", "/workspace/artifact.txt")
            .await?;
        assert_eq!(read_back, artifact_bytes);

        // Pipe-state snapshot (Merkle CoW).
        let ckpt = backend
            .snapshot_pipe_state("screenpipe-e2e-pipe", "after-smoke")
            .await?;
        assert!(!ckpt.checkpoint_id.is_empty());
        assert!(ckpt.cache_key.contains("after-smoke"));

        // Fan out two parallel CoW variants.
        let report = backend
            .fanout_pipe_variants_cow(
                "screenpipe-e2e-pipe",
                &ckpt,
                &[
                    PipeRunSpec::new("variant-a", "echo variant-a-ok"),
                    PipeRunSpec::new("variant-b", "echo variant-b-ok && test -f /workspace/artifact.txt"),
                ],
            )
            .await?;
        assert_eq!(report.outcomes.len(), 2);
        assert_eq!(report.passed, 2, "both fanout variants must pass");
        assert_eq!(report.failed, 0);
        assert!(report.all_passed());
        for o in &report.outcomes {
            assert!(o.is_success());
        }

        // Verify a fork inherited the artifact.
        let forked_bytes = backend
            .read_pipe_output("screenpipe-e2e-pipe-fanout-0", "/workspace/artifact.txt")
            .await?;
        assert_eq!(forked_bytes, artifact_bytes);

        // Sleep between triggers at $0/hr, then wake.
        backend
            .sleep_between_triggers("screenpipe-e2e-pipe")
            .await?;
        assert!(!backend
            .get_vm("screenpipe-e2e-pipe")
            .await
            .expect("vm")
            .is_ready());
        backend
            .wake_for_trigger("screenpipe-e2e-pipe")
            .await?;
        assert!(backend
            .get_vm("screenpipe-e2e-pipe")
            .await
            .expect("vm")
            .is_ready());

        // Tear down individual pipes, then everything remaining.
        backend.destroy_pipe_vm("screenpipe-e2e-pipe").await?;
        backend.destroy_pipe_vm("screenpipe-e2e-pipe-fanout-0").await?;
        backend.destroy_pipe_vm("screenpipe-e2e-pipe-fanout-1").await?;
        backend.destroy_all().await?;

        Ok::<(), screenpipe_chronovm_pipe::Error>(())
    }
    .await;

    // Always cleanup on completion.
    let _ = backend.destroy_all().await;
    result.expect("live lifecycle");
}

/// Tearing down a pipe that was never provisioned must be idempotent (no error).
#[tokio::test]
#[ignore]
async fn live_screenpipe_idempotent_destroy_unknown_pipe() {
    let backend = ChronoVmScreenpipeBackend::from_api_key(
        std::env::var("CHRONOVM_API_KEY").unwrap_or_else(|_| "missing-key".to_string()),
    )
    .expect("backend");

    let result = backend.destroy_pipe_vm("does-not-exist").await;
    let _ = backend.destroy_all().await;
    assert!(result.is_ok());
}