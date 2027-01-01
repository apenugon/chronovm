# `zeroclaw-chronovm` — Bare-Metal Zen 5 KVM MicroVM Backend for ZeroClaw

Pure-Rust, zero-OpenSSL (`reqwest` + `rustls-tls`) execution backend modeled on [`zeroclaw-labs/zeroclaw`](https://github.com/zeroclaw-labs/zeroclaw)'s `CodingCliExecutor` contract (`crates/zeroclaw-tools/src/coding_cli.rs`).

## Features

- **Hardware KVM isolation per command/session:** Runs coding CLIs inside bare-metal AMD Zen 5 Linux 6.12 KVM microVMs (~80–115 ms create, ~12–120 ms copy-on-write forks, `$0/hr` auto-sleep).
- **Byte-exact `stdout`/`stderr` & exit code:** Nonce-framed base64 transport preserves binary stdout/stderr and exact guest exit codes.
- **Built-in checkpoint & fork:** Snapshot installed toolchains (`checkpoint`) and branch parallel sessions (`fork`).

## Quick Start

1. Get a free Starter API key (**$5 credit (~330 active VM hours), no card required**) at [chronovm.com/studio](https://chronovm.com/studio?tab=billing&mode=register&utm_source=zeroclaw).
2. Export `CHRONOVM_API_KEY`:

```bash
export CHRONOVM_API_KEY="cvm_..."
cargo test
```
