# ratatui-chronovm-harness

A small Rust client for running end-to-end [Ratatui](https://github.com/ratatui/ratatui) integration tests inside disposable Linux microVMs ([ChronoVM](https://chronovm.com)).

## Why (and when NOT to use this)

For widget layout and rendering tests, **use Ratatui's built-in `TestBackend` (with `insta`)** — it runs in-process in microseconds and needs zero external infrastructure.

This crate is only useful when you are testing a full TUI application end-to-end where `TestBackend` isn't enough:

- Your TUI spawns real subprocesses, shells, editors, or external CLIs and mutates filesystem/git state you don't want leaking onto the host or across parallel test cases.
- You want to compile a Ratatui app once inside a Linux VM, snapshot that warm Cargo build, and fork isolated copies of it to run different terminal dimensions (`COLUMNS`/`LINES`), `TERM`/`COLORTERM` settings, and input scripts in parallel.
- You are letting an AI coding agent edit and execute untrusted TUI branches and want kernel-level isolation per run.

> Note: The default command builder pipes scripted input over stdin and exports `COLUMNS`/`LINES`/`TERM`/`COLORTERM`. If your app checks `isatty(0)` or reads raw termios state directly, wrap your binary command with `script -qec ... /dev/null` (or a PTY runner like `expect`/`vt100`) inside the VM.

## Installation

```toml
[dependencies]
ratatui-chronovm-harness = { git = "https://github.com/apenugon/chronovm", package = "ratatui-chronovm-harness" }
tokio = { version = "1", features = ["macros", "rt-multi-thread"] }
```

Requires Rust 2024 (`rustc 1.85+`). Uses `reqwest` with `rustls-tls` (no OpenSSL dependency) and `#![forbid(unsafe_code)]`.

## Quick example

```rust,no_run
use ratatui_chronovm_harness::{
    ChronoVmRatatuiHarness, RatatuiKvmHarness, RatatuiWorkspaceSpec,
    TerminalColorProfile, TuiSnapshotSpec,
};

# async fn example() -> Result<(), ratatui_chronovm_harness::Error> {
let harness = ChronoVmRatatuiHarness::from_api_key("cvm_trk_demo_key")?;

// 1. Provision a Linux VM and copy in your test binary or scenario script.
harness
    .provision_workspace(
        &RatatuiWorkspaceSpec::new("ratatui-e2e", "/workspace")
            .with_env("CI", "true"),
    )
    .await?;

// 2. Run a single scenario with explicit terminal dimensions and color profile.
let outcome = harness
    .run_scenario(
        "ratatui-e2e",
        &TuiSnapshotSpec::new("smoke-80x24", "/workspace/target/debug/my-tui", "/workspace/out.txt")
            .with_size(80, 24)
            .with_color_profile(TerminalColorProfile::TrueColor)
            .with_keystrokes(vec!["q".into()]),
    )
    .await?;
assert!(outcome.is_success());

// 3. Snapshot the warm build once and fan out independent test cases in parallel.
let snap = harness.snapshot_build_workspace("ratatui-e2e", "warm-build").await?;
let report = harness
    .fanout_matrix_cow(
        "ratatui-e2e",
        &snap,
        &[
            TuiSnapshotSpec::new("narrow-mono", "/workspace/target/debug/my-tui", "/workspace/narrow.txt")
                .with_size(40, 10)
                .with_color_profile(TerminalColorProfile::Mono),
            TuiSnapshotSpec::new("wide-truecolor", "/workspace/target/debug/my-tui", "/workspace/wide.txt")
                .with_size(200, 50)
                .with_color_profile(TerminalColorProfile::TrueColor),
        ],
    )
    .await?;
assert!(report.all_passed());

// 4. Pause between CI runs or clean up.
harness.freeze_workspace("ratatui-e2e").await?;
harness.destroy_all().await?;
# Ok(())
# }
```

## Testing

```bash
# Offline unit tests & clippy:
cargo clippy --all-targets -- -D warnings
cargo test

# Live end-to-end tests against ChronoVM:
CHRONOVM_API_KEY=cvm_... cargo test --test live_e2e -- --ignored
```

## License

MIT
