use zed_chronovm_agent::{
    ChronoVmZedBackend, ZedAgentBackend, ZedAgentCommand, ZedBranchSpec, ZedToolResult,
    ZedWorkspaceSpec, ZedWorkspaceReason,
};

/// Full lifecycle: open_workspace -> sync_buffer -> run_terminal_command ->
/// read_buffer -> snapshot_workspace -> 2x parallel fork_speculative_branches
/// + exec on forked branch -> freeze/resume -> close_all.
#[tokio::test]
#[ignore]
async fn live_zed_full_lifecycle() {
    let backend = ChronoVmZedBackend::from_api_key(
        std::env::var("CHRONOVM_API_KEY").unwrap_or_else(|_| "missing-key".to_string()),
    )
    .expect("backend");

    let result = async {
        // Open a hardware-isolated Agent Panel workspace.
        let ws = backend
            .open_workspace(
                &ZedWorkspaceSpec::new("zed-e2e-workspace", "/workspace")
                    .with_reason(ZedWorkspaceReason::SpeculativeEditBranching)
                    .with_env("CARGO_TERM_COLOR", "never"),
            )
            .await?;
        assert!(!ws.sandbox_id.is_empty());
        assert!(ws.is_ready());

        // Sync an editor buffer into the microVM.
        let file_bytes = b"fn main() { println!(\"hello from zed agent panel\"); }\n";
        backend
            .sync_buffer("zed-e2e-workspace", "/workspace/src/main.rs", file_bytes)
            .await?;

        // Run a terminal command: POSIX env export + cwd support.
        let cmd_result: ZedToolResult = backend
            .run_terminal_command(
                "zed-e2e-workspace",
                &ZedAgentCommand::new("echo zed-agent && uname -r && pwd")
                    .with_env("ZED_STEP", "remote-kvm")
                    .with_timeout(60),
            )
            .await?;
        assert_eq!(cmd_result.exit_code, 0);
        assert!(cmd_result.stdout.trim().contains("zed-agent"));
        assert!(cmd_result.stdout.trim().contains("/workspace"));

        // Read the buffer back.
        let read_back = backend
            .read_buffer("zed-e2e-workspace", "/workspace/src/main.rs")
            .await?;
        assert_eq!(read_back, file_bytes);

        // Snapshot (Merkle CoW).
        let ckpt_id = backend.snapshot_workspace("zed-e2e-workspace").await?;
        assert!(!ckpt_id.is_empty());

        // Fan out two speculative edit branches via isolated engine clones.
        let branches = backend
            .fork_speculative_branches(
                "zed-e2e-workspace",
                &ZedBranchSpec::new(
                    ckpt_id,
                    vec![
                        "zed-e2e-branch-1".to_string(),
                        "zed-e2e-branch-2".to_string(),
                    ],
                ),
            )
            .await?;
        assert_eq!(branches.len(), 2);
        for branch in &branches {
            assert!(!branch.sandbox_id.is_empty());
        }

        // Verify a fork inherited the buffer (CoW correctness) and runs
        // commands cleanly through the parent-engine registration.
        let forked_bytes = backend
            .read_buffer("zed-e2e-branch-1", "/workspace/src/main.rs")
            .await?;
        assert_eq!(forked_bytes, file_bytes);

        let branch_cmd = backend
            .run_terminal_command(
                "zed-e2e-branch-1",
                &ZedAgentCommand::new("echo branch-exec-ok").with_timeout(60),
            )
            .await?;
        assert!(branch_cmd.is_success());
        assert!(branch_cmd.stdout.trim().contains("branch-exec-ok"));

        // Freeze the idle workspace at $0/hr, then resume it.
        backend.freeze_workspace("zed-e2e-workspace").await?;
        assert!(!backend
            .get_workspace("zed-e2e-workspace")
            .await
            .expect("ws")
            .is_ready());
        backend.resume_workspace("zed-e2e-workspace").await?;
        assert!(backend
            .get_workspace("zed-e2e-workspace")
            .await
            .expect("ws")
            .is_ready());

        // Tear everything down idempotently.
        backend.close_workspace("zed-e2e-workspace").await?;
        backend.close_workspace("zed-e2e-branch-1").await?;
        backend.close_workspace("zed-e2e-branch-2").await?;

        Ok::<(), zed_chronovm_agent::Error>(())
    }
    .await;

    // Always cleanup on completion.
    let _ = backend.close_all().await;
    result.expect("live lifecycle");
}

/// Closing a workspace that was never opened must be idempotent (no error).
#[tokio::test]
#[ignore]
async fn live_zed_idempotent_close_unknown_workspace() {
    let backend = ChronoVmZedBackend::from_api_key(
        std::env::var("CHRONOVM_API_KEY").unwrap_or_else(|_| "missing-key".to_string()),
    )
    .expect("backend");

    let result = backend.close_workspace("does-not-exist").await;
    let _ = backend.close_all().await;
    assert!(result.is_ok());
}