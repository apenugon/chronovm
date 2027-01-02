# treesitter-chronovm-harness

**Pure-Rust community adapter crate for [tree-sitter/tree-sitter](https://github.com/tree-sitter/tree-sitter)** (incremental parsing system written in Rust/C): compile untrusted `grammar.js` and C/C++ scanner parsers inside hardware-isolated bare-metal AMD Zen 5 Linux 6.12 KVM microVMs, snapshot warm grammar build workspaces once via Merkle CoW, fan out parallel `tree-sitter test` / `parse` / `highlight` / `fuzz` corpus sweeps up to 32 vCPU **without re-generating the parser per leg**, and freeze warm workspaces at `$0/hr`.

## Overview

Every grammar cold start re-runs `tree-sitter generate` (Node + `grammar.js`) and recompiles the C/C++ scanner/parser — per corpus leg, per contributor PR. Untrusted grammars make that worse: third-party `grammar.js` and `src/scanner.c` are arbitrary build scripts that should not run on your host. This crate gives you:

- **Hardware isolation**: every grammar workspace is a real KVM microVM — untrusted third-party grammars, contributor PRs, and long `fuzz` sweeps never touch your host.
- **Warm once, fork many**: generate the parser once in a single microVM, capture a Merkle CoW checkpoint in ~7 ms, then fan out N parallel `tree-sitter test` / `parse` / `highlight` / `fuzz` corpus sweeps in ~11 ms each (up to 32 vCPU Pro burst) — each fork is copy-on-write, so the generated parser is never mutated.
- **`$0/hr` freezing**: idle warm grammar workspaces sleep at zero cost between sweeps and wake in milliseconds.
- **`TreeSitterKvmHarness` trait / `ChronoVmTreeSitterHarness`**: `provision_workspace`, `sync_grammar_file`, `read_workspace_file`, `run_job` (POSIX `export` env + cwd + `tree-sitter generate/test/parse/highlight/fuzz` rendering), `snapshot_grammar_workspace`, `fanout_corpus_cow` (N parallel CoW branches from isolated engine clones via `clone_for_parallel()`, each registered on **both** the parent engine and the parent domain tracker map), `freeze_workspace`, `wake_workspace`, `destroy_workspace`, `destroy_all`.
- **`ChronoVmEngine` + `ChronoVmClient` helpers**: the Edge REST machinery — sentinel-framed exit codes (`__TREESITTER_CVM_EXIT__:`), base64 file transport, idempotent destroy (404 = success), `rustls-tls` (zero OpenSSL), `#![forbid(unsafe_code)]`, zero `.unwrap()`/`.expect()` in `src/`.

## Quickstart

### Zero-Signup Trial Key (~7 ms)

```bash
curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
  -H "Content-Type: application/json" \
  -d '{"agent_name":"treesitter-grammars","purpose":"corpus-sweeps"}'
```

Returns a `cvm_trk_*` key good for ~30+ real KVM microVM runs (24h TTL, `$0.25` credit, 1 concurrent 2-vCPU/2-GiB VM).

### Installation

```toml
[dependencies]
treesitter-chronovm-harness = { git = "https://github.com/apenugon/chronovm", package = "treesitter-chronovm-harness" }
tokio = { version = "1", features = ["full"] }
```

### Warm a Grammar, Then Sweep the Corpus in Parallel

```rust,no_run
use treesitter_chronovm_harness::{
    ChronoVmTreeSitterHarness, TreeSitterAction, TreeSitterJobSpec, TreeSitterKvmHarness,
    TreeSitterWorkspaceSpec,
};

# async fn example() -> Result<(), treesitter_chronovm_harness::Error> {
let harness = ChronoVmTreeSitterHarness::from_api_key("cvm_trk_demo_key")?;

// Provision a warm grammar workspace microVM (template defaults to "coding-agent").
let ws = harness
    .provision_workspace(&TreeSitterWorkspaceSpec::new(
        "tree-sitter-python",
        "tree-sitter-python",
    ))
    .await?;

// Sync the untrusted grammar.js into the microVM.
harness
    .sync_grammar_file("tree-sitter-python", "module.exports = grammar({ name: 'python' });\n")
    .await?;

// Warm-build the parser from the grammar (rendered with safe POSIX quoting).
harness
    .run_job(
        "tree-sitter-python",
        &TreeSitterJobSpec::new("generate-0", TreeSitterAction::Generate)
            .with_timeout(900),
    )
    .await?;

// Read a generated artifact back out.
let _parser = harness
    .read_workspace_file("tree-sitter-python", "/workspace/src/parser.c")
    .await?;

// Snapshot the warm grammar workspace, then fan out the corpus sweep matrix.
let snap = harness
    .snapshot_grammar_workspace("tree-sitter-python", "after-generate")
    .await?;
let report = harness
    .fanout_corpus_cow(
        "tree-sitter-python",
        &snap,
        &[
            TreeSitterJobSpec::new("suite", TreeSitterAction::Test)
                .with_target("/workspace/test/corpus"),
            TreeSitterJobSpec::new("corpus", TreeSitterAction::Fuzz)
                .with_target("/workspace/test/corpus")
                .with_timeout(3600),
        ],
    )
    .await?;
assert!(report.all_passed());

// Freeze at $0/hr while the sweeps run elsewhere.
harness.freeze_workspace("tree-sitter-python").await?;
harness.destroy_all().await?;
# Ok(())
# }
```

## Domain Types

| Type | Purpose |
| --- | --- |
| `TreeSitterWorkspaceSpec` | workspace_id, grammar_name, workdir, template (default `coding-agent`), vcpus, mem_mib, env vars |
| `TreeSitterJobSpec` | job_id, action, runner_cmd, filter, target_paths, abi_version, stat_only, cwd, env, timeout |
| `build_treesitter_command` | POSIX-quoted `tree-sitter <action> [--abi N] [--stat] [--filter F] [targets…]` rendering |
| `TreeSitterAction` | `Generate` · `Test` · `Parse` · `Highlight` · `Fuzz` (+ `is_corpus_sweep()` / `requires_generated_parser()`) |
| `TreeSitterArtifactKind` | Conventional guest artifact paths (`src/parser.c`, `corpus`, …) |
| `TreeSitterEnvReason` | Why the grammar runs in a microVM (`untrusted_grammars`, `untrusted_fuzzing`, …) |
| `TreeSitterJobOutcome` | Per-job exit code, stdout/stderr, duration, sandbox/workspace ids |
| `TreeSitterFanoutReport` | Aggregated CoW fanout report with `all_passed()` + `retally()` |
| `TreeSitterWorkspaceSnapshot` | Merkle CoW checkpoint + dedup cache key (`treesitter:<grammar>:<ws>:<key>`) |
| `TreeSitterKvmHarness` / `ChronoVmTreeSitterHarness` | The harness lifecycle trait and ChronoVM backend |
| `ChronoVmEngine` / `ChronoVmClient` | Edge REST engine (exec, base64 R/W, checkpoint, fork, sleep/wake, destroy) |

## Testing

```bash
# Unit tests (no network required)
cargo test

# Live E2E against a real ChronoVM microVM (needs CHRONOVM_API_KEY)
CHRONOVM_API_KEY=cvm_trk_... cargo test --test live_e2e -- --ignored
```

The live tests install a tiny `/usr/local/bin/tree-sitter` shim inside the `coding-agent` microVM that echoes `tree-sitter-ok: action=<action>` on stdout and writes `src/parser.c` on `generate`, then verify exit 0, `.trim()`-checked stdout, 2× CoW fanout, freeze/wake, `destroy_all`, and idempotent unknown destroy.

## License

MIT