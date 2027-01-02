use herdr_chronovm_provider::{
    ChronoVmHerdrProvider, HerdrRemoteProvider, RemoteMachineSpec,
};

#[tokio::test]
#[ignore]
async fn live_herdr_pane_lifecycle() {
    let provider = ChronoVmHerdrProvider::from_api_key(
        std::env::var("CHRONOVM_API_KEY").unwrap_or_else(|_| "missing-key".to_string()),
    )
    .expect("provider");

    let result = async {
        let spec = RemoteMachineSpec::new("herdr-e2e-pane");
        provider.spawn_pane(&spec).await?;
        provider
            .write_pane_file("herdr-e2e-pane", "/workspace/e2e.txt", b"hello e2e")
            .await?;
        let bytes = provider
            .read_pane_file("herdr-e2e-pane", "/workspace/e2e.txt")
            .await?;
        assert_eq!(bytes, b"hello e2e");
        let out = provider
            .run_in_pane(
                "herdr-e2e-pane",
                "cat e2e.txt",
                Some("/workspace"),
                Some(30),
            )
            .await?;
        assert!(out.is_success());
        assert_eq!(out.stdout.trim(), "hello e2e");

        let snap = provider.snapshot_pane("herdr-e2e-pane").await?;
        let handoff = provider
            .fork_pane(&snap.ckpt_id, "herdr-e2e-fork", spec.vcpus, spec.mem_mib)
            .await?;
        assert_eq!(handoff.to_pane, "herdr-e2e-fork");
        let forked = provider
            .read_pane_file("herdr-e2e-fork", "/workspace/e2e.txt")
            .await?;
        assert_eq!(forked, b"hello e2e");

        provider.hibernate_idle_pane("herdr-e2e-pane").await?;
        provider.resume_pane("herdr-e2e-pane").await?;
        provider.close_pane("herdr-e2e-pane").await?;
        provider.close_pane("herdr-e2e-fork").await?;
        Ok::<(), herdr_chronovm_provider::Error>(())
    }
    .await;

    let _ = provider.engine().destroy_all_sandboxes().await;
    result.expect("live lifecycle");
}

#[tokio::test]
#[ignore]
async fn live_herdr_idempotent_close_unknown_pane() {
    let provider = ChronoVmHerdrProvider::from_api_key(
        std::env::var("CHRONOVM_API_KEY").unwrap_or_else(|_| "missing-key".to_string()),
    )
    .expect("provider");

    let result = provider.close_pane("does-not-exist").await;
    let _ = provider.engine().destroy_all_sandboxes().await;
    assert!(result.is_ok());
}