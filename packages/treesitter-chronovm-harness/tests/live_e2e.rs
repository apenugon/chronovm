//! Live end-to-end tests against a real ChronoVM microVM.
//!
//! Run with:
//! ```bash
//! CHRONOVM_API_KEY=cvm_trk_... cargo test --test live_e2e -- --ignored
//! ```
//!
//! Both tests install a tiny `/usr/local/bin/tree-sitter` executable shim
//! inside the warm `coding-agent` microVM before calling `run_job` /
//! `fanout_corpus_cow`, so real `tree-sitter generate/test/parse/fuzz`
//! invocations pass end-to-end with exit 0, `.trim()`-checked stdout, and an
//! artifact file that is read back afterwards.

use treesitter_chronovm_harness::{
    ChronoVmTreeSitterHarness, TreeSitterAction, TreeSitterJobSpec, TreeSitterKvmHarness,
    TreeSitterWorkspaceSpec,
};

/// The tree-sitter shim install script: writes a POSIX shell script to
/// `/usr/local/bin/tree-sitter` that accepts
/// `generate|test|parse|highlight|fuzz [--abi N] [--stat] [--filter F] [target …]`,
/// echoes a deterministic `tree-sitter-ok:` line, AND writes a generated-parser
/// marker file the test reads back afterwards.
const TS_SHIM_INSTALL_SCRIPT: &str = r#"cat > /usr/local/bin/tree-sitter <<'TS_SHIM_EOF'
#!/bin/sh
# tiny tree-sitter shim for E2E testing
action="test"
for arg in "$@"; do
  case "$arg" in
    generate|test|parse|highlight|fuzz)
      action="$arg"
      ;;
  esac
done
mkdir -p /workspace/src
if [ "$action" = "generate" ]; then
  echo "generated parser for $action" > /workspace/src/parser.c
fi
echo "tree-sitter-ok: action=$action"
exit 0
TS_SHIM_EOF
chmod +x /usr/local/bin/tree-sitter"#;

/// Full lifecycle: provision_workspace -> sync_grammar_file -> install shim ->
/// run_job (generate + test) -> read_workspace_file -> snapshot_grammar_workspace
/// -> fanout_corpus_cow (2 branches) -> freeze/wake -> destroy_all.
#[tokio::test]
#[ignore]
async fn live_treesitter_full_lifecycle() {
    let harness = ChronoVmTreeSitterHarness::from_api_key(
        std::env::var("CHRONOVM_API_KEY").unwrap_or_else(|_| "missing-key".to_string()),
    )
    .expect("harness");

    let result = async {
        // Provision a warm grammar workspace microVM.
        let ws = harness
            .provision_workspace(
                &TreeSitterWorkspaceSpec::new("treesitter-e2e-1", "tree-sitter-python")
                    .with_env("CI", "true"),
            )
            .await?;
        assert!(!ws.sandbox_id.is_empty());
        assert!(ws.is_ready());
        assert_eq!(ws.grammar_name, "tree-sitter-python");
        assert_eq!(ws.grammar_js_path, "/workspace/grammar.js");

        // Sync the untrusted grammar.js into the microVM.
        harness
            .sync_grammar_file(
                "treesitter-e2e-1",
                "module.exports = grammar({ name: 'python' });\n",
            )
            .await?;

        // Install the tree-sitter shim.
        harness
            .engine()
            .exec_in(&ws.sandbox_id, TS_SHIM_INSTALL_SCRIPT, None, Some(60))
            .await?;

        // Warm-build the parser from the grammar (generate).
        let generate = harness
            .run_job(
                "treesitter-e2e-1",
                &TreeSitterJobSpec::new("generate-0", TreeSitterAction::Generate)
                    .with_runner("/usr/local/bin/tree-sitter")
                    .with_env("RUST_BACKTRACE", "0")
                    .with_timeout(120),
            )
            .await?;
        assert_eq!(generate.exit_code, 0, "stderr: {}", generate.stderr);
        assert!(
            generate.stdout.trim().contains("tree-sitter-ok:"),
            "stdout was: {}",
            generate.stdout
        );

        // Run the corpus test suite in the same warm workspace.
        let test = harness
            .run_job(
                "treesitter-e2e-1",
                &TreeSitterJobSpec::new("suite-0", TreeSitterAction::Test)
                    .with_runner("/usr/local/bin/tree-sitter")
                    .with_target("/workspace/test/corpus")
                    .with_timeout(120),
            )
            .await?;
        assert_eq!(test.exit_code, 0, "stderr: {}", test.stderr);
        assert!(
            test.stdout.trim().contains("tree-sitter-ok: action=test"),
            "stdout was: {}",
            test.stdout
        );

        // Read the shim-written generated parser back out.
        let artifact_bytes = harness
            .read_workspace_file("treesitter-e2e-1", "/workspace/src/parser.c")
            .await?;
        let artifact_str = String::from_utf8_lossy(&artifact_bytes);
        assert!(
            artifact_str.contains("generated parser"),
            "artifact was: {artifact_str}"
        );

        // Snapshot the warm grammar workspace.
        let snap = harness
            .snapshot_grammar_workspace("treesitter-e2e-1", "after-generate")
            .await?;
        assert!(!snap.checkpoint_id.is_empty());
        assert!(snap.cache_key.contains("after-generate"));
        assert!(snap.cache_key.contains("tree-sitter-python"));

        // Fan out 2 parallel CoW branches: test + fuzz corpus sweeps.
        let report = harness
            .fanout_corpus_cow(
                "treesitter-e2e-1",
                &snap,
                &[
                    TreeSitterJobSpec::new("suite-fanout", TreeSitterAction::Test)
                        .with_runner("/usr/local/bin/tree-sitter")
                        .with_filter("basic"),
                    TreeSitterJobSpec::new("corpus-fanout", TreeSitterAction::Fuzz)
                        .with_runner("/usr/local/bin/tree-sitter")
                        .with_target("/workspace/test/corpus"),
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
                r.stdout.trim().contains("tree-sitter-ok:"),
                "branch {} stdout was: {}",
                r.job_id,
                r.stdout
            );
        }

        // Freeze at $0/hr, then wake.
        harness.freeze_workspace("treesitter-e2e-1").await?;
        let frozen_ws = harness
            .get_workspace("treesitter-e2e-1")
            .await
            .expect("ws");
        assert!(frozen_ws.frozen);
        harness.wake_workspace("treesitter-e2e-1").await?;
        let woke_ws = harness
            .get_workspace("treesitter-e2e-1")
            .await
            .expect("ws");
        assert!(!woke_ws.frozen);

        // Tear down.
        harness.destroy_all().await?;
        assert_eq!(harness.tracked_workspace_count().await, 0);
        Ok::<(), treesitter_chronovm_harness::Error>(())
    }
    .await;

    if let Err(e) = result {
        // Best-effort cleanup on failure.
        let _ = harness.destroy_all().await;
        panic!("live E2E failed: {e}");
    }
}

/// Parallel fanout-only lifecycle: provision -> sync grammar -> install shim ->
/// snapshot -> fanout_corpus_cow with 3 branches (test/parse/highlight) ->
/// verify all pass -> freeze/wake -> destroy_all + idempotent unknown destroy.
#[tokio::test]
#[ignore]
async fn live_treesitter_parallel_fanout() {
    let harness = ChronoVmTreeSitterHarness::from_api_key(
        std::env::var("CHRONOVM_API_KEY").unwrap_or_else(|_| "missing-key".to_string()),
    )
    .expect("harness");

    let result = async {
        // Provision.
        let ws = harness
            .provision_workspace(&TreeSitterWorkspaceSpec::new(
                "treesitter-fanout-1",
                "tree-sitter-json",
            ))
            .await?;
        assert!(!ws.sandbox_id.is_empty());

        // Sync the grammar and install the shim.
        harness
            .sync_grammar_file(
                "treesitter-fanout-1",
                "module.exports = grammar({ name: 'json' });\n",
            )
            .await?;
        harness
            .engine()
            .exec_in(&ws.sandbox_id, TS_SHIM_INSTALL_SCRIPT, None, Some(60))
            .await?;

        // Snapshot the warm grammar workspace once.
        let snap = harness
            .snapshot_grammar_workspace("treesitter-fanout-1", "fanout-ready")
            .await?;
        assert!(!snap.checkpoint_id.is_empty());

        // Fan out 3 branches across the corpus-sweep matrix.
        let report = harness
            .fanout_corpus_cow(
                "treesitter-fanout-1",
                &snap,
                &[
                    TreeSitterJobSpec::new("test", TreeSitterAction::Test)
                        .with_runner("/usr/local/bin/tree-sitter"),
                    TreeSitterJobSpec::new("parse", TreeSitterAction::Parse)
                        .with_runner("/usr/local/bin/tree-sitter")
                        .with_target("/workspace/example.json"),
                    TreeSitterJobSpec::new("highlight", TreeSitterAction::Highlight)
                        .with_runner("/usr/local/bin/tree-sitter")
                        .with_target("/workspace/example.json"),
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
                trimmed.starts_with("tree-sitter-ok:"),
                "{} stdout was: {}",
                r.job_id,
                trimmed
            );
        }

        // Every forked branch must be resolvable on the parent engine registry.
        let engine_count = harness.engine().tracked_sandbox_count().await;
        assert!(
            engine_count >= 4,
            "parent engine should track parent + 3 branches, got {engine_count}"
        );
        for idx in 0..3 {
            let branch_id = format!("treesitter-fanout-1-fanout-{idx}");
            assert!(
                harness.get_workspace(&branch_id).await.is_some(),
                "branch {branch_id} missing from domain tracker"
            );
            let resolved = harness.engine().resolve_sandbox_id(&branch_id).await;
            assert_ne!(resolved, branch_id, "branch {branch_id} unresolved");
        }

        // Freeze/wake cycle.
        harness.freeze_workspace("treesitter-fanout-1").await?;
        harness.wake_workspace("treesitter-fanout-1").await?;

        // Destroy all.
        harness.destroy_all().await?;
        assert_eq!(harness.tracked_workspace_count().await, 0);

        // Idempotent unknown destroy.
        harness
            .destroy_workspace("never-existed-workspace")
            .await
            .expect("idempotent");

        Ok::<(), treesitter_chronovm_harness::Error>(())
    }
    .await;

    if let Err(e) = result {
        let _ = harness.destroy_all().await;
        panic!("live fanout E2E failed: {e}");
    }
}