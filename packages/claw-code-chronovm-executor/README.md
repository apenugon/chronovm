# `claw-code-chronovm-executor`

Pure-Rust (`#![forbid(unsafe_code)]`, `rustls-tls`, zero OpenSSL) `ToolExecutor` crate matching [`ultraworkers/claw-code`](https://github.com/ultraworkers/claw-code) (`rust/crates/runtime/src/conversation.rs`), backed by [ChronoVM](https://chronovm.com) bare-metal AMD Zen 5 Linux 6.12 KVM microVMs.

## Features
- Implements `ToolExecutor::execute(&mut self, tool_name, input)` for `"bash"`/`"shell"`/`"run_command"`, lossless UTF-8/base64 `"read_file"` & `"write_file"`, Merkle CoW `"checkpoint"` & `"fork"`, and `$0/hr` `"sleep"` & `"wake"`.
- Exposes `AsyncChronoVMExecutor` for direct async KVM microVM orchestration.
- Safe env lookup (`ChronoVMExecutorConfig::from_lookup`), `#![forbid(unsafe_code)]`, `reqwest` with `rustls-tls` only (zero OpenSSL).

## Live E2E Verified (`https://chronovm.com`)
- First `bash` (lazy provision + exec): `146.5 ms`
- Lossless UTF-8 + tab + emoji `write_file` + `read_file`: `127.8 ms`
- Merkle CoW `checkpoint()`: `65.9 ms` · `fork()`: `64.5 ms` (inherited state verified)
- `$0/hr` `sleep()` + `wake()`: `162.1 ms`
- `cargo test`: `30/30` passed · `cargo clippy --all-targets -- -D warnings`: `0` warnings

## Quickstart

```rust,no_run
use claw_code_chronovm_executor::{ChronoVMToolExecutor, ToolExecutor};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut exec = ChronoVMToolExecutor::from_env()?; // reads CHRONOVM_API_KEY
    let out = exec.execute("bash", r#"{"command":"uname -sr && nproc"}"#)?;
    println!("{out}");
    exec.destroy()?;
    Ok(())
}
```
