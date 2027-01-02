// Live end-to-end smoke test against the real ChronoVM Edge API.
// Gated on `CHRONOVM_API_KEY`; run with:
//   CHRONOVM_API_KEY=cvm_... cargo test --test live_e2e -- --ignored

use std::collections::BTreeMap;

use nemoclaw_chronovm_backend::{Backend, ChronoVmConfig, ChronoVmNemoClawBackend};

fn live_backend() -> Option<ChronoVmNemoClawBackend> {
    let api_key = std::env::var("CHRONOVM_API_KEY").ok().filter(|s| !s.trim().is_empty())?;
    let cfg = ChronoVmConfig::new("https://chronovm.com", api_key);
    Some(ChronoVmNemoClawBackend::new(cfg).expect("backend"))
}

#[tokio::test]
#[ignore]
async fn live_sandbox_lifecycle() {
    let Some(backend) = live_backend() else {
        eprintln!("CHRONOVM_API_KEY not set; skipping live smoke test");
        return;
    };

    // Plan and ensure a sandbox
    let mut desired = BTreeMap::new();
    desired.insert("template".to_string(), "coding-agent".to_string());
    desired.insert("vcpus".to_string(), "2".to_string());
    desired.insert("mem_mib".to_string(), "2048".to_string());
    desired.insert("state".to_string(), "running".to_string());

    let _plan = backend.plan("sandbox", &desired).await.expect("plan");
    let result = backend.ensure("sandbox", &desired, None).await.expect("ensure");
    let vm_id = result
        .state()
        .and_then(|r| r.get("vm_id").cloned())
        .expect("vm_id");

    // Execute a command
    let out = backend.exec(&vm_id, "echo chronovm-live-ok").await.expect("exec");
    assert_eq!(out.exit_code, 0, "stderr: {}", out.stderr);
    assert!(out.stdout.contains("chronovm-live-ok"), "stdout: {}", out.stdout);

    // File round-trip
    let content = b"live round-trip \t byte \xf0\x9f\x98\x80\n";
    backend.write_file(&vm_id, "/tmp/nemoclaw-live.bin", content).await.expect("write_file");
    let read_back = backend.read_file(&vm_id, "/tmp/nemoclaw-live.bin").await.expect("read_file");
    assert_eq!(read_back, content, "lossless byte round-trip");

    // Checkpoint
    let ckpt = backend.checkpoint(&vm_id).await.expect("checkpoint");
    assert!(!ckpt.is_empty());

    // Fork
    let forked = backend.fork(&ckpt, Some(2), Some(2048)).await.expect("fork");
    assert!(!forked.is_empty());

    // Sleep and wake
    backend.sleep(&vm_id).await.expect("sleep");
    backend.wake(&vm_id).await.expect("wake");

    // Destroy
    backend.destroy(&vm_id).await.expect("destroy");
    backend.destroy(&forked).await.expect("destroy");
}

#[tokio::test]
#[ignore]
async fn live_checkpoint_resource_kind() {
    let Some(backend) = live_backend() else {
        eprintln!("CHRONOVM_API_KEY not set; skipping live smoke test");
        return;
    };

    // Create a sandbox first
    let mut sandbox_desired = BTreeMap::new();
    sandbox_desired.insert("template".to_string(), "coding-agent".to_string());
    sandbox_desired.insert("vcpus".to_string(), "2".to_string());
    sandbox_desired.insert("mem_mib".to_string(), "2048".to_string());

    let sandbox_mut = backend.ensure("sandbox", &sandbox_desired, None).await.expect("ensure sandbox");
    let vm_id = sandbox_mut
        .state()
        .and_then(|r| r.get("vm_id").cloned())
        .expect("vm_id");

    // Ensure a checkpoint resource
    let mut ckpt_desired = BTreeMap::new();
    ckpt_desired.insert("sandbox_id".to_string(), vm_id.clone());

    let ckpt_mut = backend.ensure("checkpoint", &ckpt_desired, None).await.expect("ensure checkpoint");
    let ckpt_id = ckpt_mut
        .state()
        .and_then(|r| r.get("ckpt_id").cloned())
        .expect("ckpt_id");
    assert!(!ckpt_id.is_empty());

    // Read the checkpoint
    let mut prior = BTreeMap::new();
    prior.insert("ckpt_id".to_string(), ckpt_id.clone());
    let read = backend.read("checkpoint", &prior).await.expect("read");
    assert!(read.is_some());

    // Remove the checkpoint (no-op)
    let remove_mut = backend.remove("checkpoint", &ckpt_desired).await.expect("remove checkpoint");
    assert!(remove_mut.state().is_some());

    // Cleanup sandbox
    backend.destroy(&vm_id).await.expect("destroy");
}