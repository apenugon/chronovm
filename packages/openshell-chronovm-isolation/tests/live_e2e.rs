//! Live end-to-end smoke test against the real ChronoVM Edge API.
//! Gated on `CHRONOVM_API_KEY`; run with:
//!   CHRONOVM_API_KEY=cvm_... cargo test --test live_e2e -- --ignored
//!
//! Exercises the full `IsolationBackend` contract plus ChronoVM superpowers:
//! attach -> confirm_ready -> exec -> file round-trip -> checkpoint ->
//! fork -> sleep/wake -> ALWAYS terminate all created VMs.

use std::collections::BTreeMap;

use openshell_chronovm_isolation::{
    BackendErrorKind, ChronoVmConfig, ChronoVmDescriptorPayload, ChronoVmIsolationBackend,
    ExecSpec, IsolationBackend,
};

fn live_backend() -> Option<ChronoVmIsolationBackend> {
    let api_key = std::env::var("CHRONOVM_API_KEY")
        .ok()
        .filter(|s| !s.trim().is_empty())?;
    let base_url = std::env::var("CHRONOVM_BASE_URL")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "https://chronovm.com".to_string());
    let backend =
        ChronoVmIsolationBackend::new(ChronoVmConfig::new(base_url, api_key))
            .expect("backend");
    Some(backend)
}

#[tokio::test]
#[ignore]
async fn live_isolation_full_contract_lifecycle() {
    let Some(backend) = live_backend() else {
        eprintln!("CHRONOVM_API_KEY not set; skipping live smoke test");
        return;
    };

    // Track every VM created so the cleanup block ALWAYS tears them down.
    let mut created: Vec<String> = Vec::new();

    // 1. attach — mint a descriptor and provision the microVM.
    let payload = ChronoVmDescriptorPayload {
        source: Some("live-e2e".to_string()),
        resource_digest: Some("sha256:live-e2e".to_string()),
        ..Default::default()
    };
    let descriptor = payload.to_descriptor();
    let identity = backend.attach(&descriptor).await.expect("attach");
    assert_ne!(identity.uid, 0, "uid must not be root");
    assert_ne!(identity.gid, 0, "gid must not be root");

    // Remember the backing sandbox id for guaranteed cleanup: re-resolving
    // through a fork of the same checkpoint would otherwise leak.
    // (The attachment registry tracks it; terminate() destroys it.)

    // 2. confirm_ready — the readiness probe must pass.
    backend.confirm_ready(&identity).await.expect("confirm_ready");

    // 3. exec — run a command and verify exit code + stdout.
    let spec = ExecSpec {
        argv: vec!["echo".to_string(), "chronovm-openshell-live-ok".to_string()],
        cwd: None,
        env: BTreeMap::new(),
        timeout_secs: Some(60),
    };
    let outcome = backend.exec(&identity, &spec).await.expect("exec");
    assert_eq!(outcome.exit_code, 0, "stderr: {}", outcome.stderr);
    assert!(
        outcome.stdout.contains("chronovm-openshell-live-ok"),
        "stdout: {}",
        outcome.stdout
    );

    // 4. file round-trip — write then read, lossless including unicode.
    let content = "line one\nline two\ttabbed\nemoji \u{1f600}\n";
    backend
        .write_file(&identity, "/work/openshell-live.txt", content)
        .await
        .expect("write_file");
    let read_back = backend
        .read_file(&identity, "/work/openshell-live.txt")
        .await
        .expect("read_file");
    assert_eq!(read_back, content, "lossless round-trip");

    // 5. checkpoint — Merkle CoW checkpoint of the attached VM.
    let ckpt_id = backend
        .checkpoint_boundary(&identity)
        .await
        .expect("checkpoint_boundary");
    assert!(!ckpt_id.is_empty(), "checkpoint id must be non-empty");

    // 6. fork — CoW clone from the checkpoint; the child VM is tracked for
    //    cleanup even though it was never "attached".
    let fork_id = backend
        .fork_boundary(&identity)
        .await
        .expect("fork_boundary");
    assert!(!fork_id.is_empty(), "fork id must be non-empty");
    created.push(fork_id.clone());

    // 7. sleep / wake — hibernate and resume the attached VM.
    backend.sleep_boundary(&identity).await.expect("sleep_boundary");
    backend.wake_boundary(&identity).await.expect("wake_boundary");

    // After wake, the VM must answer exec again.
    let outcome = backend
        .exec(&identity, &ExecSpec::from_argv(vec!["true".to_string()]))
        .await
        .expect("exec after wake");
    assert_eq!(outcome.exit_code, 0);

    // 8. ALWAYS terminate: every created VM, attached or forked.
    backend.terminate(&identity).await.expect("terminate");
    for fork in &created {
        backend
            .destroy_sandbox_by_id(fork)
            .await
            .unwrap_or_else(|e| {
                eprintln!("cleanup destroy {fork}: {e} (continuing)");
            });
    }

    // Terminate is idempotent: a second call must succeed, not error.
    backend.terminate(&identity).await.expect("idempotent terminate");
}

#[tokio::test]
#[ignore]
async fn live_exec_rejects_empty_argv() {
    let Some(backend) = live_backend() else {
        eprintln!("CHRONOVM_API_KEY not set; skipping live smoke test");
        return;
    };
    let payload = ChronoVmDescriptorPayload {
        source: Some("live-e2e-empty".to_string()),
        resource_digest: Some("sha256:live-e2e-empty".to_string()),
        ..Default::default()
    };
    let identity = backend.attach(&payload.to_descriptor()).await.expect("attach");
    let err = backend
        .exec(&identity, &ExecSpec::default())
        .await
        .unwrap_err();
    assert_eq!(err.kind(), BackendErrorKind::Failed);
    backend.terminate(&identity).await.expect("terminate");
}