//! Live E2E integration tests for RTK ChronoVM proxy with real KVM microVMs.

use rtk_chronovm_proxy::{
    ChronoVmRtkProxy, CompactionProfile, RtkCommandSpec, RtkForkSpec,
    RtkProxyBackend, RtkSessionSpec,
};

/// Full E2E test: open_session -> upload_file -> run_compacted -> download_file
/// -> snapshot -> fork parallel branches -> sleep/wake -> close_all + idempotent close.
#[tokio::test]
#[ignore]
async fn test_live_full_workflow() {
    // Zero-signup trial key:
    //   curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
    //     -H "Content-Type: application/json" \
    //     -d '{"agent_name":"rtk-proxy","purpose":"e2e-test"}'
    let api_key = std::env::var("CHRONOVM_API_KEY")
        .unwrap_or_else(|_| "cvm_trk_demo_key".to_string());

    let backend = ChronoVmRtkProxy::from_api_key(&api_key)
        .expect("backend build should succeed");

    // Open a session with a test command that produces ANSI-colored, repetitive output.
    let session = backend
        .open_session(
            &RtkSessionSpec::new("e2e-session-1", "/workspace")
                .with_env("TERM", "xterm-256color"),
        )
        .await
        .expect("open_session should succeed");

    assert!(!session.sandbox_id.is_empty());
    assert!(session.is_ready());

    // Upload a test file.
    let test_content = b"fn main() {\n    println!(\"Hello from RTK E2E test!\");\n}\n";
    backend
        .upload_file("e2e-session-1", "/workspace/test.rs", test_content)
        .await
        .expect("upload_file should succeed");

    // Run a command that generates verbose, repetitive output with ANSI codes.
    let result = backend
        .run_compacted(
            "e2e-session-1",
            &RtkCommandSpec::new(
                r#"printf '\033[32mCompiling test\033[0m\n\033[32mCompiling test\033[0m\n\033[32mCompiling test\033[0m\n\n\nFinished\n'"#,
            )
            .with_cwd("/workspace")
            .with_env("RUST_LOG", "debug")
            .with_timeout(60)
            .with_profile(CompactionProfile::Aggressive),
        )
        .await
        .expect("run_compacted should succeed");

    assert!(result.is_success());
    assert!(result.stats.raw_bytes > 0);
    assert!(result.stats.savings_pct > 0.0, "expected token savings > 0, got {}", result.stats.savings_pct);

    // Download the file back.
    let downloaded = backend
        .download_file("e2e-session-1", "/workspace/test.rs")
        .await
        .expect("download_file should succeed");

    assert_eq!(downloaded, test_content);

    // Snapshot the session.
    let ckpt_id = backend
        .snapshot_session("e2e-session-1")
        .await
        .expect("snapshot_session should succeed");

    assert!(!ckpt_id.is_empty());

    // Fork two parallel CoW branches.
    let branches = backend
        .fork_parallel_sessions(
            "e2e-session-1",
            &RtkForkSpec::new(
                &ckpt_id,
                vec!["e2e-branch-a".to_string(), "e2e-branch-b".to_string()],
            ),
        )
        .await
        .expect("fork_parallel_sessions should succeed");

    assert_eq!(branches.len(), 2);

    // Run a command on a forked branch.
    let branch_result = backend
        .run_compacted(
            "e2e-branch-a",
            &RtkCommandSpec::new("echo 'forked branch output'"),
        )
        .await
        .expect("run_compacted on forked branch should succeed");

    assert!(branch_result.is_success());

    // Sleep (freeze) and wake the original session.
    backend
        .sleep_session("e2e-session-1")
        .await
        .expect("sleep_session should succeed");

    let frozen_session = backend
        .get_session("e2e-session-1")
        .await
        .expect("session should still be tracked");
    assert!(!frozen_session.is_ready());

    backend
        .wake_session("e2e-session-1")
        .await
        .expect("wake_session should succeed");

    let resumed_session = backend
        .get_session("e2e-session-1")
        .await
        .expect("session should still be tracked after wake");
    assert!(resumed_session.is_ready());

    // Close all sessions (including forks).
    backend.close_all().await.expect("close_all should succeed");

    // Idempotent close of unknown session should not fail.
    backend
        .close_session("unknown-session-xyz")
        .await
        .expect("close_session on unknown should be idempotent");
}

/// Minimal live smoke test: open a session, run a simple command, verify compaction.
#[tokio::test]
#[ignore]
async fn test_live_smoke() {
    let api_key = std::env::var("CHRONOVM_API_KEY")
        .unwrap_or_else(|_| "cvm_trk_demo_key".to_string());

    let backend = ChronoVmRtkProxy::from_api_key(&api_key)
        .expect("backend build should succeed");

    let _session = backend
        .open_session(&RtkSessionSpec::new("smoke-session", "/workspace"))
        .await
        .expect("open_session should succeed");

    let result = backend
        .run_compacted(
            "smoke-session",
            &RtkCommandSpec::new("printf 'line1\\nline2\\nline3\\n'")
                .with_profile(CompactionProfile::Default),
        )
        .await
        .expect("run_compacted should succeed");

    assert!(result.is_success());
    assert!(result.compacted_stdout.contains("line1"));

    backend.close_all().await.expect("close_all should succeed");
}