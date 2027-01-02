// Live end-to-end smoke test against the real ChronoVM Edge API.
// Gated on `CHRONOVM_API_KEY`; run with:
//   CHRONOVM_API_KEY=cvm_... cargo test --test live_e2e -- --ignored

use std::collections::BTreeMap;
use std::path::PathBuf;

use agent_of_empires_sandbox_chronovm::backend::ChronoVmSandboxBackend;
use agent_of_empires_sandbox_chronovm::client::ChronoVmConfig;
use agent_of_empires_sandbox_chronovm::types::{ResolvedLaunch, SandboxBackend};

fn live_backend() -> Option<ChronoVmSandboxBackend> {
    let api_key = std::env::var("CHRONOVM_API_KEY").ok().filter(|s| !s.trim().is_empty())?;
    let cfg = ChronoVmConfig::new("https://chronovm.com", api_key);
    Some(ChronoVmSandboxBackend::new(cfg).expect("backend"))
}

#[tokio::test]
#[ignore]
async fn live_prepare_and_run_launch_echoes() {
    let Some(backend) = live_backend() else {
        eprintln!("CHRONOVM_API_KEY not set; skipping live smoke test");
        return;
    };

    let launch = ResolvedLaunch {
        program: PathBuf::from("/bin/echo"),
        args: vec!["chronovm-live-ok".to_string()],
        cwd: PathBuf::from("/tmp"),
        env: BTreeMap::new(),
    };
    let prepared = backend.prepare(&launch).expect("prepare");
    assert_eq!(prepared.env.get("CHRONOVM_SANDBOX_PREFIX").map(String::as_str), Some("aoe-sandbox-"));

    let out = backend.run_launch(&launch).await.expect("run_launch");
    assert_eq!(out.exit_code, 0, "stderr: {}", out.stderr);
    assert!(out.stdout.contains("chronovm-live-ok"), "stdout: {}", out.stdout);

    backend.destroy_active().await.ok();
}

#[tokio::test]
#[ignore]
async fn live_file_round_trip_checkpoint_fork_sleep_wake() {
    let Some(backend) = live_backend() else {
        eprintln!("CHRONOVM_API_KEY not set; skipping live smoke test");
        return;
    };

    let content = b"live round-trip \t byte \xf0\x9f\x98\x80\n";
    let sandbox_id = backend
        .create_sandbox(&agent_of_empires_sandbox_chronovm::client::CreateSandboxRequest {
            template: "coding-agent".to_string(),
            vcpus: 2,
            mem_mib: 2048,
        })
        .await
        .expect("create_sandbox");

    backend
        .write_file(&sandbox_id, "/tmp/aoe-live.bin", content)
        .await
        .expect("write_file");
    let read_back = backend.read_file(&sandbox_id, "/tmp/aoe-live.bin").await.expect("read_file");
    assert_eq!(read_back, content, "lossless byte round-trip");

    let ckpt = backend.checkpoint(&sandbox_id).await.expect("checkpoint");
    assert!(!ckpt.is_empty());

    let forked = backend.fork(&ckpt, Some(2), Some(2048)).await.expect("fork");
    assert!(!forked.is_empty());

    backend.sleep(&sandbox_id).await.expect("sleep");
    backend.wake(&sandbox_id).await.expect("wake");

    backend.destroy(&sandbox_id).await.ok();
    backend.destroy(&forked).await.ok();
}