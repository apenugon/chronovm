//! Live end-to-end tests against a real ChronoVM microVM.
//!
//! Run with:
//! ```bash
//! CHRONOVM_API_KEY=cvm_trk_... cargo test --test live_e2e -- --ignored
//! ```
//!
//! Both tests install a tiny `/usr/local/bin/hyperfine` executable shim inside the
//! warm `coding-agent` microVM before calling `run_bench` / `fanout_benches_cow`,
//! so real `hyperfine` commands pass end-to-end with exit 0 and `.trim()`-checked
//! `hyperfine-ok:` stdout, AND write the `--export-json` file read later.

use hyperfine_chronovm_bench::{
    ChronoVmHyperfineBench, HyperfineBenchSpec, HyperfineExportFormat, HyperfineKvmBench,
    HyperfineWorkspaceSpec,
};

/// The hyperfine shim install script: writes a POSIX shell script to
/// `/usr/local/bin/hyperfine` that accepts `--warmup N`, `--min-runs N`,
/// `--prepare CMD`, `--shell=none`, `--export-json PATH`, `--export-markdown PATH`,
/// `--export-csv PATH`, and any number of positional command arguments, echoes a
/// deterministic `hyperfine-ok:` line, AND writes the `--export-json` file the
/// test reads back afterwards.
const HYPERFINE_SHIM_INSTALL_SCRIPT: &str = r#"cat > /usr/local/bin/hyperfine <<'HYPERFINE_SHIM_EOF'
#!/bin/sh
# tiny hyperfine shim for E2E testing
export_path=""
mkdir -p /workspace/.hyperfine/results
for arg in "$@"; do
  case "$arg" in
    --warmup|--min-runs|--prepare)
      skip_next=1
      ;;
    --shell=none) ;;
    --export-json|--export-markdown|--export-csv)
      export_arg=1
      ;;
    *)
      if [ "${skip_next:-0}" = "1" ]; then
        skip_next=0
      elif [ "${export_arg:-0}" = "1" ]; then
        export_arg=0
        export_path="$arg"
      fi
      ;;
  esac
done
[ -z "$export_path" ] && export_path="/workspace/.hyperfine/results/hyperfine-results.json"
mkdir -p "$(dirname "$export_path")"
echo "hyperfine-ok: export=$export_path" > "$export_path"
echo "hyperfine-ok: export=$export_path"
exit 0
HYPERFINE_SHIM_EOF
chmod +x /usr/local/bin/hyperfine"#;

/// Full lifecycle: provision_workspace -> sync_bench_script -> install
/// hyperfine shim -> run_bench (baseline) -> run_bench (candidate) ->
/// read_export_file -> snapshot_bench_workspace -> fanout_benches_cow (2
/// branches) -> freeze/wake -> destroy_all.
#[tokio::test]
#[ignore]
async fn live_hyperfine_full_lifecycle() {
    let bench = ChronoVmHyperfineBench::from_api_key(
        std::env::var("CHRONOVM_API_KEY").unwrap_or_else(|_| "missing-key".to_string()),
    )
    .expect("bench");

    let result = async {
        // Provision a warm benchmark workspace microVM.
        let ws = bench
            .provision_workspace(&HyperfineWorkspaceSpec::new("hyperfine-e2e-1", "/workspace").with_env(
                "CI",
                "true",
            ))
            .await?;
        assert!(!ws.sandbox_id.is_empty());
        assert!(ws.is_ready());

        // Sync a bench script into the microVM.
        bench
            .sync_bench_script(
                "hyperfine-e2e-1",
                "/workspace/run_bench.sh",
                "#!/bin/sh\n./target/release/microbench --iterations 1000\n",
            )
            .await?;

        // Install the hyperfine shim.
        let sb = ws.sandbox_id.clone();
        bench
            .engine()
            .exec_in(&sb, HYPERFINE_SHIM_INSTALL_SCRIPT, None, Some(60))
            .await?;

        // Run a real baseline benchmark.
        let baseline = bench
            .run_bench(
                "hyperfine-e2e-1",
                &HyperfineBenchSpec::new("baseline", "/usr/local/bin/hyperfine", "sleep 0.1")
                    .with_warmup(1)
                    .with_min_runs(5)
                    .with_export_format(HyperfineExportFormat::Json)
                    .with_export_path("/workspace/.hyperfine/results/hyperfine-results.json")
                    .with_timeout(120),
            )
            .await?;
        assert_eq!(baseline.exit_code, 0, "stderr: {}", baseline.stderr);
        assert!(
            baseline.stdout.trim().contains("hyperfine-ok:"),
            "stdout was: {}",
            baseline.stdout
        );

        // Run a candidate benchmark with Markdown export.
        let candidate = bench
            .run_bench(
                "hyperfine-e2e-1",
                &HyperfineBenchSpec::new("candidate", "/usr/local/bin/hyperfine", "sleep 0.05")
                    .with_export_format(HyperfineExportFormat::Markdown)
                    .with_export_path("/workspace/.hyperfine/results/candidate.md"),
            )
            .await?;
        assert_eq!(candidate.exit_code, 0, "stderr: {}", candidate.stderr);
        assert!(
            candidate.stdout.trim().contains("hyperfine-ok:"),
            "stdout was: {}",
            candidate.stdout
        );

        // Read the shim-written export file back.
        let export_bytes = bench
            .read_export_file(
                "hyperfine-e2e-1",
                "/workspace/.hyperfine/results/hyperfine-results.json",
            )
            .await?;
        let export_str = String::from_utf8_lossy(&export_bytes);
        assert!(export_str.contains("hyperfine-ok:"), "export was: {export_str}");

        // Snapshot the warm benchmark workspace.
        let snap = bench
            .snapshot_bench_workspace("hyperfine-e2e-1", "after-warm")
            .await?;
        assert!(!snap.checkpoint_id.is_empty());
        assert!(snap.cache_key.contains("after-warm"));

        // Fan out 2 parallel CoW branches: baseline + candidate.
        let report = bench
            .fanout_benches_cow(
                "hyperfine-e2e-1",
                &snap,
                &[
                    HyperfineBenchSpec::new("baseline", "/usr/local/bin/hyperfine", "sleep 0.1")
                        .with_export_format(HyperfineExportFormat::Json),
                    HyperfineBenchSpec::new("candidate", "/usr/local/bin/hyperfine", "sleep 0.05")
                        .with_export_format(HyperfineExportFormat::Markdown)
                        .with_export_path("/workspace/.hyperfine/results/candidate.md"),
                ],
            )
            .await?;
        assert_eq!(report.outcomes.len(), 2);
        assert_eq!(report.passed, 2, "both fanout branches must pass");
        assert_eq!(report.failed, 0);
        assert!(report.all_passed());
        for r in &report.outcomes {
            assert!(r.is_success(), "branch {} failed: {}", r.bench_id, r.stderr);
            assert!(
                r.stdout.trim().contains("hyperfine-ok:"),
                "branch {} stdout was: {}",
                r.bench_id,
                r.stdout
            );
        }

        // Freeze at $0/hr, then wake.
        bench.freeze_workspace("hyperfine-e2e-1").await?;
        let frozen_ws = bench.get_workspace("hyperfine-e2e-1").await.expect("ws");
        assert!(frozen_ws.frozen);
        bench.wake_workspace("hyperfine-e2e-1").await?;
        let woke_ws = bench.get_workspace("hyperfine-e2e-1").await.expect("ws");
        assert!(!woke_ws.frozen);

        // Tear down.
        bench.destroy_all().await?;
        assert_eq!(bench.tracked_workspace_count().await, 0);
        Ok::<(), hyperfine_chronovm_bench::Error>(())
    }
    .await;

    if let Err(e) = result {
        // Best-effort cleanup on failure.
        let _ = bench.destroy_all().await;
        panic!("live E2E failed: {e}");
    }
}

/// Parallel fanout-only lifecycle: provision -> install shim -> snapshot ->
/// fanout_benches_cow with 3 branches -> verify all pass -> freeze/wake ->
/// destroy_all + idempotent unknown destroy.
#[tokio::test]
#[ignore]
async fn live_hyperfine_parallel_fanout() {
    let bench = ChronoVmHyperfineBench::from_api_key(
        std::env::var("CHRONOVM_API_KEY").unwrap_or_else(|_| "missing-key".to_string()),
    )
    .expect("bench");

    let result = async {
        // Provision.
        let ws = bench
            .provision_workspace(&HyperfineWorkspaceSpec::new("hyperfine-fanout-1", "/workspace"))
            .await?;
        assert!(!ws.sandbox_id.is_empty());

        // Install hyperfine shim.
        bench
            .engine()
            .exec_in(&ws.sandbox_id, HYPERFINE_SHIM_INSTALL_SCRIPT, None, Some(60))
            .await?;

        // Snapshot.
        let snap = bench
            .snapshot_bench_workspace("hyperfine-fanout-1", "fanout-ready")
            .await?;
        assert!(!snap.checkpoint_id.is_empty());

        // Fan out 3 branches across the A/B commit matrix.
        let report = bench
            .fanout_benches_cow(
                "hyperfine-fanout-1",
                &snap,
                &[
                    HyperfineBenchSpec::new("baseline", "/usr/local/bin/hyperfine", "sleep 0.1")
                        .with_warmup(1)
                        .with_min_runs(3),
                    HyperfineBenchSpec::new("candidate-a", "/usr/local/bin/hyperfine", "sleep 0.05")
                        .with_export_format(HyperfineExportFormat::Json),
                    HyperfineBenchSpec::new("candidate-b", "/usr/local/bin/hyperfine", "sleep 0.02")
                        .with_export_format(HyperfineExportFormat::Csv),
                ],
            )
            .await?;
        assert_eq!(report.outcomes.len(), 3);
        assert_eq!(report.passed, 3);
        assert_eq!(report.failed, 0);
        assert!(report.all_passed());
        for r in &report.outcomes {
            assert!(r.is_success(), "{} failed: {}", r.bench_id, r.stderr);
            let trimmed = r.stdout.trim();
            assert!(
                trimmed.starts_with("hyperfine-ok:"),
                "{} stdout was: {}",
                r.bench_id,
                trimmed
            );
        }

        // Freeze/wake cycle.
        bench.freeze_workspace("hyperfine-fanout-1").await?;
        bench.wake_workspace("hyperfine-fanout-1").await?;

        // Destroy all.
        bench.destroy_all().await?;
        assert_eq!(bench.tracked_workspace_count().await, 0);

        // Idempotent unknown destroy.
        bench
            .destroy_workspace("never-existed-bench")
            .await
            .expect("idempotent");

        Ok::<(), hyperfine_chronovm_bench::Error>(())
    }
    .await;

    if let Err(e) = result {
        let _ = bench.destroy_all().await;
        panic!("live fanout E2E failed: {e}");
    }
}