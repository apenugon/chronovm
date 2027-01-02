//! Live end-to-end tests against ChronoVM. Run with `cargo test -- --ignored`.

use rust_anything_chronovm_harness::*;

#[tokio::test]
#[ignore = "requires CHRONOVM_API_KEY and live ChronoVM access"]
async fn live_full_differential_lifecycle() {
    let harness = ChronoVmRustAnythingHarness::from_api_key(
        ChronoVmConfig::from_lookup(API_KEY_ENV).expect("set CHRONOVM_API_KEY"),
    )
    .expect("engine");

    let base_name = "rust-anything-live-e2e";
    harness.prepare_base(base_name).await.expect("prepare_base");
    harness
        .upload_fixture(base_name, "/workspace/input.txt", b"parity input\n")
        .await
        .expect("upload_fixture");
    let downloaded = harness
        .download_fixture(base_name, "/workspace/input.txt")
        .await
        .expect("download_fixture");
    assert_eq!(downloaded, b"parity input\n");

    let base_ckpt = harness.snapshot_base(base_name).await.expect("snapshot_base");

    let matching = harness
        .run_differential_pair(
            &base_ckpt,
            "matching-case",
            "printf 'same\\n'",
            "printf 'same\\n'",
        )
        .await
        .expect("matching run_differential_pair");
    assert!(matching.is_match());
    assert_eq!(matching.verdict, ParityVerdict::ExactMatch);

    let diverging = harness
        .run_differential_pair(
            &base_ckpt,
            "diverging-case",
            "printf 'original\\n'",
            "printf 'rust-port\\n'",
        )
        .await
        .expect("diverging run_differential_pair");
    assert!(!diverging.is_match());
    match diverging.verdict {
        ParityVerdict::StdoutMismatch { original, port } => {
            assert_eq!(original.trim(), "original");
            assert_eq!(port.trim(), "rust-port");
        }
        other => panic!("expected StdoutMismatch, got {other:?}"),
    }

    harness.sleep_base(base_name).await.expect("sleep_base");
    harness.wake_base(base_name).await.expect("wake_base");
    harness.destroy_base(base_name).await.expect("destroy_base");

    // Branch VMs are destroyed by run_differential_pair; ensure no tracked names remain.
    assert_eq!(harness.engine().tracked_sandbox_count().await, 0);
    harness.engine().destroy_all_sandboxes().await.expect("destroy_all");
}

#[tokio::test]
#[ignore = "requires CHRONOVM_API_KEY and live ChronoVM access"]
async fn live_destroy_unknown_sandbox_is_idempotent() {
    let harness = ChronoVmRustAnythingHarness::from_api_key(
        ChronoVmConfig::from_lookup(API_KEY_ENV).expect("set CHRONOVM_API_KEY"),
    )
    .expect("engine");

    let unknown = "rust-anything-does-not-exist-rustany";
    harness.engine().destroy_sandbox(unknown).await.expect("destroy unknown by id");
    harness.destroy_base(unknown).await.expect("destroy unknown by logical name");
    assert_eq!(harness.engine().tracked_sandbox_count().await, 0);
}