//! Live end-to-end tests against a real ChronoVM microVM.
//!
//! Run with:
//! ```bash
//! CHRONOVM_API_KEY=cvm_trk_... cargo test --test live_e2e -- --ignored
//! ```
//!
//! Both tests install a tiny `/usr/local/bin/typst` executable shim inside the
//! warm `coding-agent` microVM before calling `compile_document` /
//! `fanout_batch_cow`, so real `typst compile --format ...` commands pass
//! end-to-end with exit 0 and `.trim()`-checked stdout.

use typst_chronovm_compiler::{
    ChronoVmTypstCompiler, TypstCompileSpec, TypstFormat, TypstKvmCompiler, TypstWorkspaceSpec,
};

/// The typst shim: a POSIX shell script that accepts `typst compile --format
/// fmt [flags] input output` and echoes a deterministic success line naming
/// the format and output path.
#[allow(dead_code)]
const TYPST_SHIM: &str = r#"#!/bin/sh
# tiny typst shim for E2E testing
format="pdf"
while [ $# -gt 0 ]; do
  case "$1" in
    compile) shift ;;
    --format) format="$2"; shift 2 ;;
    --root|--font-path|--input|--ppi) shift 2 ;;
    --*) shift ;;
    *) break ;;
  esac
done
input="$1"
output="$2"
if [ -n "$input" ] && [ -n "$output" ]; then
  mkdir -p "$(dirname "$output")"
  printf 'typst-artifact:%s\n' "$format" > "$output"
  echo "typst-compile-ok: $format $output"
  exit 0
fi
echo "typst-shim: unsupported invocation: $*"
exit 1
"#;

const SHIM_INSTALL_SCRIPT: &str = r#"cat > /usr/local/bin/typst <<'TYPST_SHIM_EOF'
#!/bin/sh
format="pdf"
while [ $# -gt 0 ]; do
  case "$1" in
    compile) shift ;;
    --format) format="$2"; shift 2 ;;
    --root|--font-path|--input|--ppi) shift 2 ;;
    --*) shift ;;
    *) break ;;
  esac
done
input="$1"
output="$2"
if [ -n "$input" ] && [ -n "$output" ]; then
  mkdir -p "$(dirname "$output")"
  printf 'typst-artifact:%s\n' "$format" > "$output"
  echo "typst-compile-ok: $format $output"
  exit 0
fi
echo "typst-shim: unsupported invocation: $*"
exit 1
TYPST_SHIM_EOF
chmod +x /usr/local/bin/typst"#;

/// Full lifecycle: provision_workspace -> sync_document -> install typst shim
/// -> compile_document -> read_artifact -> snapshot_font_cache ->
/// fanout_batch_cow (2 branches) -> freeze/wake -> destroy_all.
#[tokio::test]
#[ignore]
async fn live_typst_full_lifecycle() {
    let compiler = ChronoVmTypstCompiler::from_api_key(
        std::env::var("CHRONOVM_API_KEY").unwrap_or_else(|_| "missing-key".to_string()),
    )
    .expect("compiler");

    let result = async {
        // Provision a warm workspace microVM.
        let ws = compiler
            .provision_workspace(
                &TypstWorkspaceSpec::new("typst-e2e-1", "/workspace")
                    .with_env("TYPST_FONT", "DejaVu"),
            )
            .await?;
        assert!(!ws.sandbox_id.is_empty());
        assert!(ws.is_ready());

        // Sync a .typ document into the microVM.
        compiler
            .sync_document(
                "typst-e2e-1",
                "report.typ",
                "= Hello World\n\nThis is a test document.",
            )
            .await?;

        // Install the typst shim.
        let sb = ws.sandbox_id.clone();
        compiler
            .engine()
            .exec_in(&sb, SHIM_INSTALL_SCRIPT, None, Some(60))
            .await?;

        // Compile a document to PDF.
        let outcome = compiler
            .compile_document(
                "typst-e2e-1",
                &TypstCompileSpec::new(
                    "job-0",
                    "/workspace/doc/report.typ",
                    "/workspace/output/report.pdf",
                    TypstFormat::Pdf,
                )
                .with_env("TYPST_ENV", "remote-kvm")
                .with_timeout(120),
            )
            .await?;
        assert_eq!(outcome.exit_code, 0, "stderr: {}", outcome.stderr);
        assert!(
            outcome.stdout.trim().contains("typst-compile-ok: pdf"),
            "stdout was: {}",
            outcome.stdout
        );

        // Read the compiled artifact back (just verify the call succeeds).
        let _artifact_bytes = compiler
            .read_artifact("typst-e2e-1", "/workspace/output/report.pdf")
            .await?;

        // Snapshot the warm workspace.
        let snap = compiler
            .snapshot_font_cache("typst-e2e-1", "after-doc-sync")
            .await?;
        assert!(!snap.checkpoint_id.is_empty());
        assert!(snap.cache_key.contains("after-doc-sync"));

        // Fan out 2 parallel CoW branches.
        let report = compiler
            .fanout_batch_cow(
                "typst-e2e-1",
                &snap,
                &[
                    TypstCompileSpec::new(
                        "compile-svg",
                        "/workspace/doc/report.typ",
                        "/workspace/output/report.svg",
                        TypstFormat::Svg,
                    ),
                    TypstCompileSpec::new(
                        "compile-png",
                        "/workspace/doc/report.typ",
                        "/workspace/output/report.png",
                        TypstFormat::Png,
                    ),
                ],
            )
            .await?;
        assert_eq!(report.outcomes.len(), 2);
        assert_eq!(report.passed, 2, "both fanout branches must pass");
        assert_eq!(report.failed, 0);
        assert!(report.all_passed());
        for r in &report.outcomes {
            assert!(r.is_success(), "branch {} failed: {}", r.job_id, r.stderr);
            assert!(
                r.stdout.trim().contains("typst-compile-ok:"),
                "branch {} stdout was: {}",
                r.job_id,
                r.stdout
            );
        }

        // Freeze at $0/hr, then wake.
        compiler.freeze_workspace("typst-e2e-1").await?;
        let frozen_ws = compiler.get_workspace("typst-e2e-1").await.expect("ws");
        assert!(frozen_ws.frozen);
        compiler.wake_workspace("typst-e2e-1").await?;
        let woke_ws = compiler.get_workspace("typst-e2e-1").await.expect("ws");
        assert!(!woke_ws.frozen);

        // Tear down.
        compiler.destroy_all().await?;
        assert_eq!(compiler.tracked_workspace_count().await, 0);
        Ok::<(), typst_chronovm_compiler::Error>(())
    }
    .await;

    if let Err(e) = result {
        // Best-effort cleanup on failure.
        let _ = compiler.destroy_all().await;
        panic!("live E2E failed: {e}");
    }
}

/// Parallel fanout-only lifecycle: provision -> install shim -> snapshot ->
/// fanout_batch_cow with 3 branches -> verify all pass -> freeze/wake ->
/// destroy_all + idempotent unknown destroy.
#[tokio::test]
#[ignore]
async fn live_typst_parallel_fanout() {
    let compiler = ChronoVmTypstCompiler::from_api_key(
        std::env::var("CHRONOVM_API_KEY").unwrap_or_else(|_| "missing-key".to_string()),
    )
    .expect("compiler");

    let result = async {
        // Provision.
        let ws = compiler
            .provision_workspace(&TypstWorkspaceSpec::new("typst-fanout-1", "/workspace"))
            .await?;
        assert!(!ws.sandbox_id.is_empty());

        // Install typst shim.
        compiler
            .engine()
            .exec_in(&ws.sandbox_id, SHIM_INSTALL_SCRIPT, None, Some(60))
            .await?;

        // Snapshot.
        let snap = compiler
            .snapshot_font_cache("typst-fanout-1", "fanout-ready")
            .await?;
        assert!(!snap.checkpoint_id.is_empty());

        // Fan out 3 branches across different formats.
        let report = compiler
            .fanout_batch_cow(
                "typst-fanout-1",
                &snap,
                &[
                    TypstCompileSpec::new(
                        "pdf",
                        "doc.typ",
                        "out.pdf",
                        TypstFormat::Pdf,
                    ),
                    TypstCompileSpec::new(
                        "svg",
                        "doc.typ",
                        "out.svg",
                        TypstFormat::Svg,
                    ),
                    TypstCompileSpec::new(
                        "png",
                        "doc.typ",
                        "out.png",
                        TypstFormat::Png,
                    ),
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
                trimmed.starts_with("typst-compile-ok:"),
                "{} stdout was: {}",
                r.job_id,
                trimmed
            );
        }

        // Freeze/wake cycle.
        compiler.freeze_workspace("typst-fanout-1").await?;
        compiler.wake_workspace("typst-fanout-1").await?;

        // Destroy all.
        compiler.destroy_all().await?;
        assert_eq!(compiler.tracked_workspace_count().await, 0);

        // Idempotent unknown destroy.
        compiler
            .destroy_workspace("never-existed-env")
            .await
            .expect("idempotent");

        Ok::<(), typst_chronovm_compiler::Error>(())
    }
    .await;

    if let Err(e) = result {
        let _ = compiler.destroy_all().await;
        panic!("live fanout E2E failed: {e}");
    }
}