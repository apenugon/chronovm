//! Live E2E tests for the Obscura ChronoVM runner crate.
//!
//! These tests require a live ChronoVM API key (set `CHRONOVM_API_KEY`).
//! Run with: `cargo test -- --ignored`

use obscura_chronovm_runner::*;

/// Full lifecycle test: start_session -> upload_seed -> download_artifact ->
/// run_script -> checkpoint_auth_state -> fork_crawl_branch -> sleep -> wake
/// -> destroy.
#[tokio::test]
#[ignore]
async fn test_full_crawl_lifecycle() {
    let Ok(api_key) = std::env::var("CHRONOVM_API_KEY") else {
        eprintln!("CHRONOVM_API_KEY not set, skipping live test");
        return;
    };

    let engine = ChronoVmEngine::from_api_key(api_key).expect("engine build");
    let runner = ChronoVmObscuraRunner::arc(engine);

    // 1. Start a crawl session.
    let spec = CrawlSessionSpec {
        name: "live-test-session".to_string(),
        template: DEFAULT_TEMPLATE.to_string(),
        vcpus: DEFAULT_VCPUS,
        mem_mib: DEFAULT_MEM_MIB,
        ssrf_policy: SsrfPolicy::StrictPublicOnly,
    };
    let sandbox_id = runner.start_session(&spec).await.expect("start_session");
    assert!(!sandbox_id.is_empty());

    // 2. Upload a seed file (cookies or config).
    runner
        .upload_seed(
            "live-test-session",
            "/workspace/seed.txt",
            b"seed_data_12345\n",
        )
        .await
        .expect("upload_seed");

    // 3. Download the seed back (round-trip verification).
    let artifact = runner
        .download_artifact(
            "live-test-session",
            "/workspace/seed.txt",
            "text/plain",
        )
        .await
        .expect("download_artifact");
    assert_eq!(artifact.bytes, b"seed_data_12345\n");

    // 4. Run a simple script.
    let outcome = runner
        .run_script(
            "live-test-session",
            "cat /workspace/seed.txt",
            None,
            Some(30),
        )
        .await
        .expect("run_script");
    assert!(outcome.is_success());
    assert!(outcome.stdout.contains("seed_data_12345"));

    // 5. Capture auth-state checkpoint.
    let ckpt_id = runner
        .checkpoint_auth_state("live-test-session")
        .await
        .expect("checkpoint_auth_state");
    assert!(!ckpt_id.is_empty());

    // 6. Fork a crawl branch from the checkpoint.
    let branch_sandbox_id = runner
        .fork_crawl_branch(&ckpt_id, "live-test-branch", DEFAULT_TEMPLATE, DEFAULT_VCPUS, DEFAULT_MEM_MIB)
        .await
        .expect("fork_crawl_branch");
    assert!(!branch_sandbox_id.is_empty());

    // 7. Verify the fork has the seed file.
    let fork_artifact = runner
        .download_artifact(
            "live-test-branch",
            "/workspace/seed.txt",
            "text/plain",
        )
        .await
        .expect("download from fork");
    assert_eq!(fork_artifact.bytes, b"seed_data_12345\n");

    // 8. Sleep the session.
    runner
        .sleep_session("live-test-session")
        .await
        .expect("sleep_session");

    // 9. Wake the session.
    runner
        .wake_session("live-test-session")
        .await
        .expect("wake_session");

    // 10. Destroy both sessions.
    runner
        .destroy_session("live-test-session")
        .await
        .expect("destroy_session");
    runner
        .destroy_session("live-test-branch")
        .await
        .expect("destroy_branch");

    // 11. Verify everything is destroyed.
    runner
        .engine()
        .destroy_all_sandboxes()
        .await
        .expect("destroy_all");
}

/// Parallel crawl-branch fanout test: fork N branches from a single checkpoint,
/// run a script on each, collect outcomes, and clean up.
#[tokio::test]
#[ignore]
async fn test_parallel_branch_fanout() {
    let Ok(api_key) = std::env::var("CHRONOVM_API_KEY") else {
        eprintln!("CHRONOVM_API_KEY not set, skipping live test");
        return;
    };

    let engine = ChronoVmEngine::from_api_key(api_key).expect("engine build");
    let runner = ChronoVmObscuraRunner::arc(engine);

    // Start a base session and checkpoint it.
    let spec = CrawlSessionSpec {
        name: "fanout-base".to_string(),
        template: DEFAULT_TEMPLATE.to_string(),
        vcpus: DEFAULT_VCPUS,
        mem_mib: DEFAULT_MEM_MIB,
        ssrf_policy: SsrfPolicy::StrictPublicOnly,
    };
    runner.start_session(&spec).await.expect("start_session");

    // Upload a marker file so we can verify it in each branch.
    runner
        .upload_seed(
            "fanout-base",
            "/workspace/marker.txt",
            b"parallel_test_marker\n",
        )
        .await
        .expect("upload_seed");

    let ckpt_id = runner
        .checkpoint_auth_state("fanout-base")
        .await
        .expect("checkpoint");

    // Run 3 parallel branches.
    let branches = vec![
        ("fanout-branch-1", "cat /workspace/marker.txt"),
        ("fanout-branch-2", "cat /workspace/marker.txt"),
        ("fanout-branch-3", "cat /workspace/marker.txt"),
    ];

    let outcomes = runner
        .run_parallel_branches(&ckpt_id, &branches)
        .await
        .expect("run_parallel_branches");

    assert_eq!(outcomes.len(), 3);
    for outcome in &outcomes {
        assert!(outcome.is_success());
        assert!(outcome.stdout.contains("parallel_test_marker"));
    }

    // Clean up.
    runner
        .destroy_session("fanout-base")
        .await
        .expect("destroy base");
    for (name, _) in &branches {
        runner.destroy_session(name).await.expect("destroy branch");
    }
    runner
        .engine()
        .destroy_all_sandboxes()
        .await
        .expect("destroy all");
}

/// Idempotent destroy test: destroying an unknown session succeeds.
#[tokio::test]
#[ignore]
async fn test_idempotent_destroy() {
    let Ok(api_key) = std::env::var("CHRONOVM_API_KEY") else {
        eprintln!("CHRONOVM_API_KEY not set, skipping live test");
        return;
    };

    let engine = ChronoVmEngine::from_api_key(api_key).expect("engine build");
    let runner = ChronoVmObscuraRunner::arc(engine);

    // Destroy an unknown session (should succeed, not error).
    runner
        .destroy_session("nonexistent-session")
        .await
        .expect("destroy unknown");

    // Destroy it again (idempotent).
    runner
        .destroy_session("nonexistent-session")
        .await
        .expect("destroy unknown again");
}