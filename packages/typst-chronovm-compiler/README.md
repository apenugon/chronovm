# typst-chronovm-compiler

**Pure-Rust community adapter crate for [typst/typst](https://github.com/typst/typst)** (modern Rust markup-based typesetting system): compile untrusted user/agent `.typ` documents, packages, and font bundles inside hardware-isolated bare-metal AMD Zen 5 Linux 6.12 KVM microVMs, snapshot warm font/package caches once via Merkle CoW, fan out parallel batch PDF/SVG/PNG document compilation up to 32 vCPU, and freeze warm compiler workspaces at `$0/hr` between runs.

## Overview

Warming Typst compiler workspaces locally is slow and per-branch. This crate gives you:

- **Hardware isolation**: every workspace is a real KVM microVM — untrusted `.typ` documents, packages, and font bundles never touch your host.
- **Snapshot once, fork many**: warm the workspace (fonts + deps install) in a single microVM, capture a Merkle CoW checkpoint in ~7 ms, then fan out N parallel batch compile branches for PDF/SVG/PNG/HTML output in ~11 ms each (up to 32 vCPU Pro burst).
- **`$0/hr` freezing**: idle workspaces sleep at zero cost between compile runs and wake in milliseconds.
- **`TypstKvmCompiler` trait / `ChronoVmTypstCompiler`**: `provision_workspace`, `sync_document`, `read_artifact`, `compile_document` (POSIX `export` env + cwd + `typst compile --format` rendering), `snapshot_font_cache`, `fanout_batch_cow` (N parallel CoW branches from isolated engine clones, each registered on **both** the parent engine and the parent domain tracker map), `freeze_workspace`, `wake_workspace`, `destroy_workspace`, `destroy_all`.
- **`ChronoVmEngine` + `ChronoVmClient` helpers**: the Edge REST machinery — sentinel-framed exit codes (`__TYPST_CVM_EXIT__:`), base64 file transport, idempotent destroy (404 = success), `rustls-tls` (zero OpenSSL), `#![forbid(unsafe_code)]`, zero `.unwrap()`/`.expect()` in `src/`.

## Quickstart

### Zero-Signup Trial Key (~7 ms)

```bash
curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
  -H "Content-Type: application/json" \
  -d '{"agent_name":"typst-compiler","purpose":"document compilation"}'
```

Returns a `cvm_trk_*` key good for ~30+ real KVM microVM runs (24h TTL, `$0.25` credit, 1 concurrent 2-vCPU/2-GiB VM).

### Installation

```toml
[dependencies]
typst-chronovm-compiler = { git = "https://github.com/apenugon/chronovm", package = "typst-chronovm-compiler" }
tokio = { version = "1", features = ["full"] }
```

### Compile Documents in a Warm Workspace MicroVM

```rust,no_run
use typst_chronovm_compiler::{
    ChronoVmTypstCompiler, TypstCompileSpec, TypstFormat, TypstKvmCompiler, TypstWorkspaceSpec,
};

# async fn example() -> Result<(), typst_chronovm_compiler::Error> {
let compiler = ChronoVmTypstCompiler::from_api_key("cvm_trk_demo_key")?;

// Provision a warm workspace microVM (template defaults to "coding-agent").
let ws = compiler
    .provision_workspace(
        &TypstWorkspaceSpec::new("typst-docs-1", "/workspace")
            .with_env("TYPST_FONT", "DejaVu"),
    )
    .await?;

// Sync a .typ document into the microVM.
compiler
    .sync_document("typst-docs-1", "report.typ", "= Hello World\n\nThis is a test.")
    .await?;

// Compile to PDF.
let outcome = compiler
    .compile_document(
        "typst-docs-1",
        &TypstCompileSpec::new(
            "job-0",
            "/workspace/doc/report.typ",
            "/workspace/output/report.pdf",
            TypstFormat::Pdf,
        )
        .with_timeout(120),
    )
    .await?;
assert!(outcome.is_success());

// Read the compiled artifact back.
let bytes = compiler
    .read_artifact("typst-docs-1", "/workspace/output/report.pdf")
    .await?;

// Snapshot the warm workspace (Merkle CoW checkpoint).
let snap = compiler.snapshot_font_cache("typst-docs-1", "after-sync").await?;

// Fan out parallel CoW branches — up to 32 concurrent batch compiles.
let report = compiler
    .fanout_batch_cow(
        "typst-docs-1",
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
            TypstCompileSpec::new(
                "compile-html",
                "/workspace/doc/report.typ",
                "/workspace/output/report.html",
                TypstFormat::Html,
            ),
        ],
    )
    .await?;
assert!(report.all_passed());

// Freeze idle at $0/hr; wake on demand.
compiler.freeze_workspace("typst-docs-1").await?;
compiler.wake_workspace("typst-docs-1").await?;

// Tear everything down idempotently.
compiler.destroy_all().await?;
# Ok(())
# }
```

## Domain Model

| Type | Purpose |
| --- | --- |
| `TypstFormat` | `Pdf` / `Svg` / `Png` / `Html` output format selection |
| `TypstWorkspaceSpec` | `workspace_id`, `workdir`, `template`, `vcpus`, `mem_mib`, `env_vars` + builder/validation |
| `TypstCompileSpec` | `job_id`, `input_path`, `output_path`, `format`, `root_dir`, `font_paths`, `inputs`, `ppi`, `cwd`, `env`, `timeout_secs` |
| `build_typst_command(format, input, output, root, fonts, inputs)` | renders `typst compile --format ... input output` with safe POSIX quoting |
| `TypstCompileOutcome` | `job_id`, `format`, `workspace_id`, `sandbox_id`, `output_path`, `exit_code`, `stdout`, `stderr`, `duration_ms` |
| `TypstBatchReport` | `checkpoint_id`, `outcomes`, `passed`, `failed` + `retally()`/`all_passed()` |
| `TypstWorkspaceSnapshot` | `workspace_id`, `checkpoint_id`, `cache_key` for CoW dedup |
| `TypstWorkspace` | live workspace handle with `is_ready()` / `env_pairs()` |
| `derive_cache_key(files)` | deterministic FNV-1a content key for warm-snapshot reuse |

## Tests

```bash
# 132 offline unit tests (no network required)
cargo test --test unit_test

# 2 live end-to-end tests against a real ChronoVM microVM
CHRONOVM_API_KEY=cvm_trk_... cargo test --test live_e2e -- --ignored
```

The live tests install a tiny `/usr/local/bin/typst` executable shim inside the
`coding-agent` template before exercising `compile_document` and
`fanout_batch_cow`, verifying exit 0, `.trim()`-checked stdout, freeze/wake,
`destroy_all`, and idempotent unknown destroy.

## License

Apache-2.0