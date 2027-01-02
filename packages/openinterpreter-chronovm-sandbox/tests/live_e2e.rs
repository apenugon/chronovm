// Live end-to-end smoke test against the real ChronoVM Edge API.
// Gated on `CHRONOVM_API_KEY`; run with:
//   CHRONOVM_API_KEY=cvm_... cargo test --test live_e2e -- --ignored

use openinterpreter_chronovm_sandbox::{
    ChronoVmConfig, ChronoVmSandboxManager, CommandSpec, SandboxPolicy,
};
use std::collections::BTreeMap;

fn live_manager() -> Option<ChronoVmSandboxManager> {
    let api_key = std::env::var("CHRONOVM_API_KEY")
        .ok()
        .filter(|s| !s.trim().is_empty())?;
    let cfg = ChronoVmConfig::new("https://chronovm.com", api_key);
    Some(ChronoVmSandboxManager::new(cfg).expect("manager"))
}

#[tokio::test]
#[ignore]
async fn live_sandbox_lifecycle() {
    let Some(mgr) = live_manager() else {
        eprintln!("CHRONOVM_API_KEY not set; skipping live smoke test");
        return;
    };

    // Provision a sandbox lazily.
    let vm_id = mgr.ensure_sandbox().await.expect("ensure_sandbox");
    assert!(!vm_id.is_empty());

    // Execute a command via the CommandSpec + SandboxPolicy surface.
    let spec = CommandSpec::new("echo").with_args(vec!["chronovm-live-ok".to_string()]);
    let policy = SandboxPolicy::full_access();
    let out = mgr.execute(&spec, &policy).await.expect("execute");
    assert_eq!(out.exit_code, 0, "stderr: {}", out.stderr);
    assert!(
        out.stdout.contains("chronovm-live-ok"),
        "stdout: {}",
        out.stdout
    );

    // File round-trip.
    let content = b"live round-trip \t byte \xf0\x9f\x98\x80\n";
    mgr.write_file(&vm_id, "/tmp/oi-live.bin", content)
        .await
        .expect("write_file");
    let read_back = mgr
        .read_file(&vm_id, "/tmp/oi-live.bin")
        .await
        .expect("read_file");
    assert_eq!(read_back, content, "lossless byte round-trip");

    // Checkpoint.
    let ckpt = mgr.checkpoint(&vm_id).await.expect("checkpoint");
    assert!(!ckpt.is_empty());

    // Fork.
    let forked = mgr.fork(&ckpt, 2, 2048).await.expect("fork");
    assert!(!forked.is_empty());

    // Sleep and wake.
    mgr.sleep(&vm_id).await.expect("sleep");
    mgr.wake(&vm_id).await.expect("wake");

    // Destroy both.
    mgr.destroy(&vm_id).await.expect("destroy");
    mgr.destroy(&forked).await.expect("destroy");
}

#[tokio::test]
#[ignore]
async fn live_env_allowlist_and_cwd() {
    let Some(mgr) = live_manager() else {
        eprintln!("CHRONOVM_API_KEY not set; skipping live smoke test");
        return;
    };

    let mut env = BTreeMap::new();
    env.insert("OI_LIVE_VAR".to_string(), "oi-live-value".to_string());
    let spec = CommandSpec::new("printenv")
        .with_args(vec!["OI_LIVE_VAR".to_string()])
        .with_env(env)
        .with_cwd("/tmp")
        .with_timeout_ms(30_000);
    let mut policy = SandboxPolicy::full_access();
    policy.env_allowlist = vec!["OI_LIVE_VAR".to_string()];

    let out = mgr.execute(&spec, &policy).await.expect("execute");
    assert_eq!(out.exit_code, 0, "stderr: {}", out.stderr);
    assert!(
        out.stdout.contains("oi-live-value"),
        "stdout: {}",
        out.stdout
    );

    let _ = mgr.destroy_active().await;
}