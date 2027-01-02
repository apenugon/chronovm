// Live end-to-end smoke test against the real ChronoVM Edge API.
// Gated on `CHRONOVM_API_KEY`; run with:
//   CHRONOVM_API_KEY=cvm_... cargo test --test live_e2e -- --ignored

use smolvm_chronovm_backend::{
    ChronoVmConfig, ChronoVmPodBackend, PodBackend, ProcessSpec, Stdio,
};

fn live_backend() -> Option<ChronoVmPodBackend> {
    let api_key = std::env::var("CHRONOVM_API_KEY")
        .ok()
        .filter(|s| !s.trim().is_empty())?;
    let cfg = ChronoVmConfig::new("https://chronovm.com", api_key);
    Some(ChronoVmPodBackend::new(cfg).expect("backend"))
}

#[tokio::test]
#[ignore]
async fn live_pod_lifecycle() {
    let Some(backend) = live_backend() else {
        eprintln!("CHRONOVM_API_KEY not set; skipping live smoke test");
        return;
    };

    // Boot a sandbox.
    let sandbox_id = backend
        .create_sandbox_raw("base", 2, 2048)
        .await
        .expect("create_sandbox");
    assert!(!sandbox_id.is_empty());

    // Create a container with a default command.
    let spec = ProcessSpec {
        bundle: "/tmp/bundle".to_string(),
        rootfs: "/tmp/rootfs".to_string(),
        stdio: Stdio::default(),
        exec_spec: Some(
            serde_json::to_vec(&serde_json::json!({
                "args": ["echo", "chronovm-pod-live-ok"]
            }))
            .expect("serialize")
        ),
    };
    backend
        .create_container("test-pod", spec)
        .await
        .expect("create_container");

    // Start the container.
    backend
        .start("test-pod", None)
        .await
        .expect("start");

    // Exec a command and check exit.
    let (stdout, stderr, code) = backend
        .exec_command(&sandbox_id, "echo chronovm-pod-live-ok")
        .await
        .expect("exec_command");
    assert_eq!(code, 0, "stderr: {}", stderr);
    assert!(
        stdout.contains("chronovm-pod-live-ok"),
        "stdout: {}",
        stdout
    );

    // Create an exec and wait for it.
    let exec_spec = ProcessSpec {
        bundle: "/tmp/bundle".to_string(),
        rootfs: "/tmp/rootfs".to_string(),
        stdio: Stdio::default(),
        exec_spec: Some(
            serde_json::to_vec(&serde_json::json!({
                "args": ["echo", "exec-test"]
            }))
            .expect("serialize")
        ),
    };
    backend
        .create_exec("test-pod", "exec-1", exec_spec)
        .await
        .expect("create_exec");
    backend
        .start("test-pod", Some("exec-1"))
        .await
        .expect("start exec");

    let watch = backend
        .wait_channel("test-pod", Some("exec-1"))
        .await
        .expect("wait_channel");
    // Kill the exec to trigger exit.
    backend
        .kill("test-pod", Some("exec-1"), 9, false)
        .await
        .expect("kill");
    let info = *watch.borrow();
    assert!(info.is_some(), "exec should have exited");

    // Checkpoint.
    let ckpt = backend
        .checkpoint_pod(&sandbox_id)
        .await
        .expect("checkpoint");
    assert!(!ckpt.is_empty());

    // Fork from checkpoint.
    let forked = backend
        .fork_pod(&ckpt, 2, 2048)
        .await
        .expect("fork");
    assert!(!forked.is_empty());

    // Verify fork is alive via exec.
    let (_, _, fork_code) = backend
        .exec_command(&forked, "echo fork-alive")
        .await
        .expect("fork exec");
    assert_eq!(fork_code, 0);

    // Sleep and wake the fork.
    backend.sleep_pod(&forked).await.expect("sleep");
    backend.wake_pod(&forked).await.expect("wake");

    // Delete exec and container.
    backend
        .delete("test-pod", Some("exec-1"))
        .await
        .expect("delete exec");
    backend
        .delete("test-pod", None)
        .await
        .expect("delete container");

    // Destroy both sandboxes.
    backend.destroy(&sandbox_id).await.expect("destroy");
    backend.destroy(&forked).await.expect("destroy");
}

#[tokio::test]
#[ignore]
async fn live_exec_with_oci_spec() {
    let Some(backend) = live_backend() else {
        eprintln!("CHRONOVM_API_KEY not set; skipping live smoke test");
        return;
    };

    // Boot a sandbox.
    let sandbox_id = backend
        .create_sandbox_raw("base", 2, 2048)
        .await
        .expect("create_sandbox");

    // Create a container with a custom command.
    let spec = ProcessSpec {
        bundle: "/tmp/bundle".to_string(),
        rootfs: "/tmp/rootfs".to_string(),
        stdio: Stdio::default(),
        exec_spec: Some(
            serde_json::to_vec(&serde_json::json!({
                "args": ["sh", "-c", "echo oci-spec-test"],
                "cwd": "/tmp",
                "env": ["TEST=1"]
            }))
            .expect("serialize")
        ),
    };
    backend
        .create_container("oci-test", spec)
        .await
        .expect("create_container");
    backend
        .start("oci-test", None)
        .await
        .expect("start");

    // Exec a simple command.
    let (stdout, _, code) = backend
        .exec_command(&sandbox_id, "echo oci-live-ok")
        .await
        .expect("exec");
    assert_eq!(code, 0);
    assert!(stdout.contains("oci-live-ok"));

    // Cleanup.
    backend
        .delete("oci-test", None)
        .await
        .expect("delete");
    backend.destroy(&sandbox_id).await.expect("destroy");
}