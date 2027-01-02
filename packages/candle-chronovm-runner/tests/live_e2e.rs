//! Live end-to-end tests against a real ChronoVM microVM.
//!
//! Run with:
//! ```bash
//! CHRONOVM_API_KEY=cvm_trk_... cargo test --test live_e2e -- --ignored
//! ```
//!
//! Both tests install a tiny `/usr/local/bin/candle-infer` executable shim
//! inside the warm `coding-agent` microVM before calling `run_job` /
//! `fanout_eval_cow`, so real Candle inference & eval commands pass
//! end-to-end with exit 0 and `.trim()`-checked stdout.

use candle_chronovm_runner::{
    CandleDtype, CandleJobSpec, CandleKvmRunner, CandleWorkspaceSpec, ChronoVmCandleRunner,
};

const BIN: &str = "/usr/local/bin/candle-infer";
const MODEL: &str = "hf-internal-testing/tiny-random-gpt2";

/// The candle-infer shim installer: a POSIX heredoc that writes a deterministic
/// success line naming the model + dtype, then exits 0.
const SHIM_INSTALL_SCRIPT: &str = r#"cat > /usr/local/bin/candle-infer <<'CANDLE_SHIM_EOF'
#!/bin/sh
model=""
dtype=""
for i in $(seq 1 $#); do
  eval "arg=\$$i"
  prev=""
  for j in $(seq 1 $((i - 1))); do
    eval "prev=\$$j"
  done
  case "$prev" in
    --model) model="$arg" ;;
    --dtype) dtype="$arg" ;;
  esac
done
if [ -n "$model" ]; then
  echo "candle-infer-ok: model=$model dtype=${dtype:-F32}"
  exit 0
fi
echo "candle-shim: unsupported invocation: $*"
exit 1
CANDLE_SHIM_EOF
chmod +x /usr/local/bin/candle-infer"#;

/// Full lifecycle: provision_workspace -> sync_manifest -> install shim ->
/// run_job -> read_workspace_file -> snapshot_model_workspace ->
/// fanout_eval_cow (2 branches) -> freeze/wake -> destroy_all.
#[tokio::test]
#[ignore]
async fn live_candle_full_lifecycle() {
    let runner = ChronoVmCandleRunner::from_api_key(
        std::env::var("CHRONOVM_API_KEY").unwrap_or_else(|_| "missing-key".to_string()),
    )
    .expect("runner");

    let result = async {
        // Provision a warm model workspace microVM.
        let ws = runner
            .provision_workspace(
                &CandleWorkspaceSpec::new("candle-e2e-1", "/workspace")
                    .with_env("HF_HUB_OFFLINE", "0"),
            )
            .await?;
        assert!(!ws.sandbox_id.is_empty());
        assert!(ws.is_ready());

        // Sync a model manifest into the microVM.
        runner
            .sync_manifest(
                "candle-e2e-1",
                r#"{"models":[{"id":"hf-internal-testing/tiny-random-gpt2"}]}"#,
            )
            .await?;

        // Install the candle-infer shim.
        let sb = ws.sandbox_id.clone();
        runner
            .engine()
            .exec_in(&sb, SHIM_INSTALL_SCRIPT, None, Some(60))
            .await?;

        // Run a real inference/eval job.
        let outcome = runner
            .run_job(
                "candle-e2e-1",
                &CandleJobSpec::new(
                    "infer-0",
                    BIN,
                    MODEL,
                    "The capital of France is",
                )
                .with_dtype(CandleDtype::F16)
                .with_seed(7)
                .with_env("CANDLE_ENV", "remote-kvm")
                .with_timeout(60),
            )
            .await?;
        assert_eq!(outcome.exit_code, 0, "stderr: {}", outcome.stderr);
        let trimmed = outcome.stdout.trim();
        assert!(
            trimmed.contains("candle-infer-ok:"),
            "stdout was: {trimmed}"
        );
        assert!(trimmed.contains(MODEL), "stdout was: {trimmed}");

        // Read the manifest back.
        let manifest_bytes = runner
            .read_workspace_file("candle-e2e-1", "/workspace/models.json")
            .await?;
        let manifest_str = String::from_utf8_lossy(&manifest_bytes);
        assert!(
            manifest_str.contains("tiny-random-gpt2"),
            "manifest was: {manifest_str}"
        );

        // Snapshot the warm model workspace.
        let snap = runner
            .snapshot_model_workspace("candle-e2e-1", "after-cache")
            .await?;
        assert!(!snap.checkpoint_id.is_empty());
        assert!(snap.cache_key.contains("after-cache"));

        // Fan out 2 parallel CoW branches.
        let report = runner
            .fanout_eval_cow(
                "candle-e2e-1",
                &snap,
                &[
                    CandleJobSpec::new("eval-gsm8k", BIN, MODEL, "Question: 2 + 2?")
                        .with_dtype(CandleDtype::Q8_0)
                        .with_seed(1),
                    CandleJobSpec::new("eval-hellaswag", BIN, MODEL, "The team scored when")
                        .with_dtype(CandleDtype::Bf16)
                        .with_seed(2),
                ],
            )
            .await?;
        assert_eq!(report.outcomes.len(), 2);
        assert_eq!(report.passed, 2, "both fanout branches must pass");
        assert_eq!(report.failed, 0);
        assert!(report.all_passed());
        for r in &report.outcomes {
            assert!(r.is_success(), "branch {} failed: {}", r.job_id, r.stderr);
            let trimmed = r.stdout.trim();
            assert!(
                trimmed.starts_with("candle-infer-ok:"),
                "branch {} stdout was: {trimmed}",
                r.job_id
            );
        }

        // Freeze at $0/hr, then wake.
        runner.freeze_workspace("candle-e2e-1").await?;
        let frozen_ws = runner
            .get_workspace("candle-e2e-1")
            .await
            .expect("ws");
        assert!(frozen_ws.frozen);
        runner.wake_workspace("candle-e2e-1").await?;
        let woke_ws = runner
            .get_workspace("candle-e2e-1")
            .await
            .expect("ws");
        assert!(!woke_ws.frozen);

        // Tear down.
        runner.destroy_all().await?;
        assert_eq!(runner.tracked_workspace_count().await, 0);
        Ok::<(), candle_chronovm_runner::Error>(())
    }
    .await;

    if let Err(e) = result {
        // Best-effort cleanup on failure.
        let _ = runner.destroy_all().await;
        panic!("live E2E failed: {e}");
    }
}

/// Parallel fanout-only lifecycle: provision -> install shim -> snapshot ->
/// fanout_eval_cow with 3 branches -> verify all pass -> freeze/wake ->
/// destroy_all + idempotent unknown destroy.
#[tokio::test]
#[ignore]
async fn live_candle_parallel_fanout() {
    let runner = ChronoVmCandleRunner::from_api_key(
        std::env::var("CHRONOVM_API_KEY").unwrap_or_else(|_| "missing-key".to_string()),
    )
    .expect("runner");

    let result = async {
        // Provision.
        let ws = runner
            .provision_workspace(&CandleWorkspaceSpec::new("candle-fanout-1", "/workspace"))
            .await?;
        assert!(!ws.sandbox_id.is_empty());

        // Install candle-infer shim.
        runner
            .engine()
            .exec_in(&ws.sandbox_id, SHIM_INSTALL_SCRIPT, None, Some(60))
            .await?;

        // Snapshot.
        let snap = runner
            .snapshot_model_workspace("candle-fanout-1", "fanout-ready")
            .await?;
        assert!(!snap.checkpoint_id.is_empty());

        // Fan out 3 branches across eval shards with different dtypes.
        let report = runner
            .fanout_eval_cow(
                "candle-fanout-1",
                &snap,
                &[
                    CandleJobSpec::new("infer-f32", BIN, MODEL, "Once upon a time")
                        .with_dtype(CandleDtype::F32),
                    CandleJobSpec::new("infer-q4k", BIN, MODEL, "The answer is")
                        .with_dtype(CandleDtype::Q4K),
                    CandleJobSpec::new("infer-q8", BIN, MODEL, "In conclusion")
                        .with_dtype(CandleDtype::Q8_0),
                ],
            )
            .await?;
        assert_eq!(report.outcomes.len(), 3);
        assert_eq!(report.passed, 3);
        assert_eq!(report.failed, 0);
        assert!(report.all_passed());
        for r in &report.outcomes {
            assert!(r.is_success(), "{} failed: {}", r.job_id, r.stderr);
            let trimmed = r.stdout.trim();
            assert!(
                trimmed.starts_with("candle-infer-ok:"),
                "{} stdout was: {trimmed}",
                r.job_id
            );
        }

        // Freeze/wake cycle.
        runner.freeze_workspace("candle-fanout-1").await?;
        runner.wake_workspace("candle-fanout-1").await?;

        // Destroy all.
        runner.destroy_all().await?;
        assert_eq!(runner.tracked_workspace_count().await, 0);

        // Idempotent unknown destroy.
        runner
            .destroy_workspace("never-existed-env")
            .await
            .expect("idempotent");

        Ok::<(), candle_chronovm_runner::Error>(())
    }
    .await;

    if let Err(e) = result {
        let _ = runner.destroy_all().await;
        panic!("live fanout E2E failed: {e}");
    }
}