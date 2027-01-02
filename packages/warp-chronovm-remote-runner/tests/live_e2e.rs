// Live end-to-end test: requires `CHRONOVM_API_KEY` environment variable.
// Tests the full remote runner lifecycle against the live ChronoVM Edge service.
//
// Run with:
//   CHRONOVM_API_KEY=cvm_... cargo test --test live_e2e -- --ignored --nocapture

use warp_chronovm_remote_runner::{
    client::ChronoVmConfig,
    config::{OrchestrationConfig, OrchestrationExecutionMode, RunAgentTask},
    runner::ChronoVmWarpRunner,
};

#[tokio::test]
#[ignore]
async fn live_full_lifecycle_provision_run_destroy() {
    // Skip if no API key is available.
    let api_key = match std::env::var("CHRONOVM_API_KEY") {
        Ok(key) if !key.trim().is_empty() => key.trim().to_string(),
        _ => {
            eprintln!("Skipping live E2E test: CHRONOVM_API_KEY not set");
            return;
        }
    };

    let base_url = std::env::var("CHRONOVM_BASE_URL")
        .unwrap_or_else(|_| "https://chronovm.com".to_string());

    let cfg = ChronoVmConfig::new(base_url, api_key);
    let runner = ChronoVmWarpRunner::new(cfg).expect("runner");

    // 1. Provision a remote environment.
    let orchestration = OrchestrationConfig::new_local("claude-3-5-sonnet", "warp-agent");
    let provisioned = runner
        .provision_remote_env(&orchestration)
        .await
        .expect("provision");

    let sandbox_id = match provisioned.execution_mode {
        OrchestrationExecutionMode::Remote { ref environment_id, .. } => environment_id.clone(),
        _ => panic!("expected Remote mode"),
    };
    eprintln!("Provisioned sandbox: {sandbox_id}");

    // 2. Run a simple task.
    let task = RunAgentTask::new("analyze")
        .with_command("echo 'hello from warp runner'")
        .with_timeout_ms(10_000);
    let output = runner
        .run_task(&provisioned, &task)
        .await
        .expect("run_task");
    eprintln!("Task exit code: {}", output.exit_code);
    eprintln!("Task stdout: {}", output.stdout);
    assert_eq!(output.exit_code, 0);
    assert!(output.stdout.contains("hello from warp runner"));

    // 3. Destroy the sandbox (teardown).
    runner.destroy(&sandbox_id).await.expect("destroy");
    eprintln!("Destroyed sandbox: {sandbox_id}");
}

#[tokio::test]
#[ignore]
async fn live_file_io_round_trip() {
    let api_key = match std::env::var("CHRONOVM_API_KEY") {
        Ok(key) if !key.trim().is_empty() => key.trim().to_string(),
        _ => {
            eprintln!("Skipping live E2E test: CHRONOVM_API_KEY not set");
            return;
        }
    };

    let base_url = std::env::var("CHRONOVM_BASE_URL")
        .unwrap_or_else(|_| "https://chronovm.com".to_string());

    let cfg = ChronoVmConfig::new(base_url, api_key);
    let runner = ChronoVmWarpRunner::new(cfg).expect("runner");

    let orchestration = OrchestrationConfig::new_local("model", "harness");
    let provisioned = runner
        .provision_remote_env(&orchestration)
        .await
        .expect("provision");

    let sandbox_id = match provisioned.execution_mode {
        OrchestrationExecutionMode::Remote { environment_id, .. } => environment_id,
        _ => panic!("expected Remote mode"),
    };

    // Write a file with tabs and non-ASCII content.
    let content = b"tab\there\temoji \xf0\x9f\x98\x80\n";
    runner
        .write_file(&sandbox_id, "/work/data.txt", content)
        .await
        .expect("write_file");

    // Read it back.
    let decoded = runner
        .read_file(&sandbox_id, "/work/data.txt")
        .await
        .expect("read_file");
    assert_eq!(decoded, content);

    runner.destroy(&sandbox_id).await.expect("destroy");
}

#[tokio::test]
#[ignore]
async fn live_checkpoint_and_fork() {
    let api_key = match std::env::var("CHRONOVM_API_KEY") {
        Ok(key) if !key.trim().is_empty() => key.trim().to_string(),
        _ => {
            eprintln!("Skipping live E2E test: CHRONOVM_API_KEY not set");
            return;
        }
    };

    let base_url = std::env::var("CHRONOVM_BASE_URL")
        .unwrap_or_else(|_| "https://chronovm.com".to_string());

    let cfg = ChronoVmConfig::new(base_url, api_key);
    let runner = ChronoVmWarpRunner::new(cfg).expect("runner");

    let orchestration = OrchestrationConfig::new_local("model", "harness");
    let provisioned = runner
        .provision_remote_env(&orchestration)
        .await
        .expect("provision");

    let sandbox_id = match provisioned.execution_mode {
        OrchestrationExecutionMode::Remote { environment_id, .. } => environment_id,
        _ => panic!("expected Remote mode"),
    };

    // Take a checkpoint.
    let ckpt_id = runner.checkpoint(&sandbox_id).await.expect("checkpoint");
    eprintln!("Checkpoint: {ckpt_id}");

    // Fork a new sandbox from the checkpoint.
    let forked = runner
        .fork_env(&ckpt_id, 2, 2048)
        .await
        .expect("fork");
    eprintln!("Forked: {forked}");

    // Cleanup both.
    runner.destroy(&sandbox_id).await.expect("destroy original");
    runner.destroy(&forked).await.expect("destroy fork");
}