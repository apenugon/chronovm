//! Live end-to-end tests against the real ChronoVM Edge REST API.
//!
//! These tests hit `https://chronovm.com` and need a real API key:
//!
//! ```shell
//! export CHRONOVM_API_KEY=cvm_trk_...   # zero-signup trial:
//! # curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
//! #   -H "Content-Type: application/json" \
//! #   -d '{"agent_name":"deskduet-e2e","purpose":"eval"}'
//! cargo test --test live_e2e -- --ignored
//! ```
//!
//! They use the `coding-agent` template (fast, universal, cheapest) so the
//! full lifecycle — spawn → health → clipboard → file I/O → exec w/ cwd →
//! checkpoint → fork → sleep → wake → destroy — runs in seconds. Every
//! created sandbox is destroyed in the success AND failure paths.

use deskduet_chronovm_backend::{
    ChronoVmDeskDuetBackend, ClipboardPayload, DeskDuetBackend, DesktopState, Error,
    ChronoVmConfig, DEFAULT_AGENT_TEMPLATE, DEFAULT_BASE_URL,
};

/// Build a backend from `CHRONOVM_API_KEY`, panicking with a helpful message
/// when the key is absent.
fn live_backend() -> ChronoVmDeskDuetBackend {
    let api_key = std::env::var("CHRONOVM_API_KEY")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .expect("set CHRONOVM_API_KEY to run live E2E tests (free trial key: \
                  curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
                  -H 'Content-Type: application/json' -d '{\"agent_name\":\"deskduet\",\"purpose\":\"eval\"}')");
    ChronoVmDeskDuetBackend::new(
        deskduet_chronovm_backend::ChronoVmEngine::new(ChronoVmConfig::new(DEFAULT_BASE_URL, api_key)
            .with_template(DEFAULT_AGENT_TEMPLATE))
        .expect("engine builds"),
    )
}

/// Full lifecycle on the universal `coding-agent` template:
/// spawn -> health -> set/get clipboard -> write/read file -> exec w/ cwd ->
/// checkpoint -> fork_desktop -> read on fork -> sleep -> wake -> destroy +
/// idempotent destroy. Always destroys all created sandboxes.
#[tokio::test]
#[ignore]
async fn live_full_desktop_lifecycle_coding_agent() {
    let backend = live_backend();
    let engine = backend.engine().clone();

    // Provision.
    let sandbox_id = backend
        .spawn_desktop("duet-e2e-main", Some(DEFAULT_AGENT_TEMPLATE))
        .await
        .expect("spawn coding-agent desktop");
    assert!(sandbox_id.starts_with("sbx-"), "got sandbox id {sandbox_id}");

    // The failure path must still tear everything down.
    let result = async {
        // Health + state.
        let health = backend.health("duet-e2e-main").await?;
        assert!(health.ok, "health should be ok for a live sandbox");
        assert_eq!(health.sandbox_id, sandbox_id);
        assert_eq!(health.template, DEFAULT_AGENT_TEMPLATE);
        let state: DesktopState = backend.state("duet-e2e-main").await?;
        assert!(matches!(
            state,
            DesktopState::Running | DesktopState::Starting
        ));

        // Clipboard: set then get round-trips through the file-backed
        // fallback (no X11 bridge in coding-agent).
        let secret = "DeskDuet ✂ clipboard on ChronoVM 🚀";
        backend
            .set_clipboard("duet-e2e-main", &ClipboardPayload::new(secret))
            .await?;
        let clip = backend.get_clipboard("duet-e2e-main").await?;
        assert_eq!(clip.text, secret, "clipboard must round-trip");

        // File write/read round-trip incl. binary bytes.
        let bytes: Vec<u8> = (0u32..=255).map(|b| b as u8).collect();
        backend
            .write_file("duet-e2e-main", "/workspace/duet-e2e/blob.bin", &bytes)
            .await?;
        let read_back = backend
            .read_file("duet-e2e-main", "/workspace/duet-e2e/blob.bin")
            .await?;
        assert_eq!(read_back, bytes, "binary file must round-trip");

        // Exec with cwd + success and failure paths.
        let out = backend
            .exec(
                "duet-e2e-main",
                "echo hello-from-duet > marker.txt && cat marker.txt",
                Some("/workspace"),
                Some(30),
            )
            .await?;
        assert!(out.is_success(), "exec failed: {}", out.stderr);
        assert!(out.stdout.contains("hello-from-duet"));
        let fail = backend
            .exec("duet-e2e-main", "exit 3", None, Some(30))
            .await?;
        assert_eq!(fail.exit_code, 3, "non-zero exit must be framed");

        // Checkpoint (Merkle CoW) then fork into a NEW registered desktop.
        let ckpt = backend.checkpoint("duet-e2e-main").await?;
        assert!(!ckpt.is_empty());
        backend.fork_desktop(&ckpt, "duet-e2e-fork").await?;

        // The fork inherits the checkpointed filesystem: read the blob there.
        let on_fork = backend
            .read_file("duet-e2e-fork", "/workspace/duet-e2e/blob.bin")
            .await?;
        assert_eq!(on_fork, bytes, "fork must inherit checkpointed files");

        // $0/hr sleep, then wake.
        backend.sleep("duet-e2e-main").await?;
        assert_eq!(
            engine.template_for("duet-e2e-main").await.as_deref(),
            Some(DEFAULT_AGENT_TEMPLATE)
        );
        backend.wake("duet-e2e-main").await?;

        // Destroy everything + idempotent re-destroy.
        backend.destroy("duet-e2e-main").await?;
        backend.destroy("duet-e2e-fork").await?;
        backend.destroy("duet-e2e-main").await.expect("idempotent destroy");
        backend.destroy("duet-e2e-fork").await.expect("idempotent destroy");
        assert_eq!(engine.tracked_sandbox_count().await, 0);
        Ok::<(), Error>(())
    }
    .await;

    // Cleanup guarantee: even on failure, destroy everything we tracked.
    if let Err(e) = result {
        let _ = engine.destroy_all_sandboxes().await;
        panic!("live lifecycle failed: {e}");
    }
}

/// Sleep/wake + registry semantics of the forked desktop, isolated so a
/// flaky fork does not mask the lifecycle test. Also validates the
/// `/workspace/.deskduet-clipboard` fallback path constant against a real
/// sandbox and execs with a timeout.
#[tokio::test]
#[ignore]
async fn live_fork_registry_and_clipboard_fallback() {
    let backend = live_backend();
    let engine = backend.engine().clone();

    let result = async {
        backend
            .spawn_desktop("duet-e2e-base", Some(DEFAULT_AGENT_TEMPLATE))
            .await?;

        // Clipboard lands at the fallback file path.
        backend
            .set_clipboard("duet-e2e-base", &ClipboardPayload::new("forked-clipboard"))
            .await?;
        let ckpt = backend.checkpoint("duet-e2e-base").await?;
        backend.fork_desktop(&ckpt, "duet-e2e-clone").await?;

        // BOTH created and forked names are registered.
        assert_eq!(engine.tracked_sandbox_count().await, 2);
        assert_eq!(
            engine.tracked_sandbox_names().await,
            vec!["duet-e2e-base".to_string(), "duet-e2e-clone".to_string()]
        );

        // The clone inherited the clipboard file from the checkpoint.
        let clip = backend.get_clipboard("duet-e2e-clone").await?;
        assert_eq!(clip.text, "forked-clipboard");

        // Exec with cwd on the clone.
        let out = backend
            .exec("duet-e2e-clone", "pwd", Some("/workspace"), Some(15))
            .await?;
        assert!(out.is_success());
        assert!(out.stdout.trim().ends_with("workspace"), "pwd was {:?}", out.stdout);

        // Reset is a no-op success on a vncd-less coding sandbox.
        backend.reset_to_checkpoint("duet-e2e-clone").await?;

        // Sleep/wake the clone, then destroy both.
        backend.sleep("duet-e2e-clone").await?;
        backend.wake("duet-e2e-clone").await?;
        backend.destroy("duet-e2e-base").await?;
        backend.destroy("duet-e2e-clone").await?;
        assert_eq!(engine.tracked_sandbox_count().await, 0);
        Ok::<(), Error>(())
    }
    .await;

    if let Err(e) = result {
        let _ = engine.destroy_all_sandboxes().await;
        panic!("live fork/clipboard test failed: {e}");
    }
}
