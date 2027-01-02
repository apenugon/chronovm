// Live end-to-end smoke test against the real ChronoVM Edge API.
// Gated on `CHRONOVM_API_KEY`; run with:
//   CHRONOVM_API_KEY=cvm_... cargo test --test live_e2e -- --ignored
//
// Exercises the full `SandboxOps` trait surface plus `SandboxHandle`
// superpowers: create -> exec -> write_file -> read_file -> checkpoint ->
// fork -> sleep/wake -> stop/remove, ALWAYS destroying every VM created.

use microsandbox_chronovm_backend::{
    ChronoVmConfig, ChronoVmSandboxOps, SandboxConfig, SandboxOps,
};

fn live_ops() -> Option<ChronoVmSandboxOps> {
    let api_key = std::env::var("CHRONOVM_API_KEY")
        .ok()
        .filter(|s| !s.trim().is_empty())?;
    let cfg = ChronoVmConfig::new(
        std::env::var("CHRONOVM_BASE_URL")
            .unwrap_or_else(|_| "https://chronovm.com".to_string()),
        api_key,
    );
    let ops = ChronoVmSandboxOps::new(cfg).expect("ops");
    Some(ops)
}

#[tokio::test]
#[ignore]
async fn live_sandbox_full_trait_lifecycle() {
    let Some(ops) = live_ops() else {
        eprintln!("CHRONOVM_API_KEY not set; skipping live smoke test");
        return;
    };

    // 1. create (running)
    let config = SandboxConfig {
        name: "msb-live".to_string(),
        ..Default::default()
    };
    let handle = ops.create(config, true).await.expect("create");
    let sandbox_id = handle.sandbox_id().to_string();

    // 2. exec
    let out = handle
        .exec("echo chronovm-msb-live-ok", Some(30))
        .await
        .expect("exec");
    assert_eq!(out.exit_code, 0, "stderr: {}", out.stderr);
    assert!(
        out.stdout.contains("chronovm-msb-live-ok"),
        "stdout: {}",
        out.stdout
    );

    // 3. write_file + read_file round-trip
    let content = "line one\nline two\nemoji \u{1f600}\n";
    handle
        .write_file("/work/msb-live.txt", content)
        .await
        .expect("write_file");
    let read_back = handle
        .read_file("/work/msb-live.txt")
        .await
        .expect("read_file");
    assert_eq!(read_back, content, "lossless round-trip");

    // 4. checkpoint
    let ckpt = handle.checkpoint().await.expect("checkpoint");
    assert!(!ckpt.is_empty());

    // 5. fork from checkpoint
    let forked_id = handle.fork().await.expect("fork");
    assert!(!forked_id.is_empty());

    // 6. sleep + wake
    handle.sleep().await.expect("sleep");
    handle.wake().await.expect("wake");

    // 7. stop (graceful) then remove — destroy the original VM.
    ops.stop("msb-live").await.expect("stop");
    ops.remove("msb-live").await.expect("remove");

    // 8. Destroy the forked VM too. The fork was created outside the local
    // registry, so destroy it by id via a fresh backend's public destroy.
    let _ = sandbox_id;
    ops.destroy_sandbox_by_id(&forked_id).await.expect("destroy fork");
}