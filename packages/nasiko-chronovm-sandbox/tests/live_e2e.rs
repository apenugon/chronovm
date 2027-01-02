// Live end-to-end smoke test against the real ChronoVM Edge API.
// Gated on `CHRONOVM_API_KEY`; run with:
//   CHRONOVM_API_KEY=cvm_... cargo test --test live_e2e -- --ignored
//
// Exercises the full `Sandbox` trait surface plus ChronoVM superpowers:
// create -> write_file -> read_file_raw -> read_file(range) -> list_dir ->
// exec -> checkpoint -> fork -> sleep/wake -> ALWAYS destroy both VMs.

use nasiko_chronovm_sandbox::{ChronoVmSandbox, Sandbox};

fn live_sandbox() -> Option<ChronoVmSandbox> {
    let api_key = std::env::var("CHRONOVM_API_KEY")
        .ok()
        .filter(|s| !s.trim().is_empty())?;
    let sandbox = ChronoVmSandbox::from_api_key(api_key).expect("sandbox");
    Some(sandbox)
}

#[tokio::test]
#[ignore]
async fn live_sandbox_full_trait_lifecycle() {
    let Some(sandbox) = live_sandbox() else {
        eprintln!("CHRONOVM_API_KEY not set; skipping live smoke test");
        return;
    };

    // 1. write_file
    let content = "line one\nline two\nline three\nemoji \u{1f600}\n";
    sandbox
        .write_file("nasiko-live.txt", content)
        .await
        .expect("write_file");

    // 2. read_file_raw — verbatim round-trip.
    let raw = sandbox
        .read_file_raw("nasiko-live.txt")
        .await
        .expect("read_file_raw");
    assert_eq!(raw, content, "lossless round-trip");

    // 3. read_file with range — Nasiko display format.
    let ranged = sandbox
        .read_file("nasiko-live.txt", Some((2, 3)))
        .await
        .expect("read_file range");
    assert_eq!(ranged, "2: line two\n3: line three\n");

    // 4. list_dir — the file we just wrote must appear.
    let listing = sandbox.list_dir("", Some(3)).await.expect("list_dir");
    assert!(
        listing.contains("nasiko-live.txt"),
        "listing: {listing}"
    );

    // 5. exec — run a command and check the exit code.
    let out = sandbox
        .exec("echo chronovm-nasiko-live-ok", Some(30))
        .await
        .expect("exec");
    assert_eq!(out.exit_code, 0, "stderr: {}", out.stderr);
    assert!(
        out.stdout.contains("chronovm-nasiko-live-ok"),
        "stdout: {}",
        out.stdout
    );

    // 6. checkpoint
    let ckpt = sandbox.checkpoint().await.expect("checkpoint");
    assert!(!ckpt.is_empty());

    // 7. fork from checkpoint
    let forked = sandbox.fork_from_checkpoint(&ckpt).await.expect("fork");
    assert!(!forked.is_empty());

    // 8. sleep + wake
    sandbox.sleep().await.expect("sleep");
    sandbox.wake().await.expect("wake");

    // 9. destroy BOTH VMs (original + forked).
    let mgr = sandbox.manager();
    let original = mgr.active_sandbox_id().expect("active id");
    mgr.destroy(&original).await.expect("destroy original");
    mgr.destroy(&forked).await.expect("destroy forked");
}

#[tokio::test]
#[ignore]
async fn live_exec_timeout_and_path_traversal() {
    let Some(sandbox) = live_sandbox() else {
        eprintln!("CHRONOVM_API_KEY not set; skipping live smoke test");
        return;
    };

    // Path traversal is rejected locally (no VM round-trip needed).
    let err = sandbox.read_file_raw("../etc/passwd").await.unwrap_err();
    assert!(err.contains("escapes"), "err: {err}");

    // Timeout-wrapped exec still works.
    let out = sandbox
        .exec("echo timeout-ok", Some(10))
        .await
        .expect("exec with timeout");
    assert_eq!(out.exit_code, 0);
    assert!(out.stdout.contains("timeout-ok"));

    let _ = sandbox.destroy().await;
}