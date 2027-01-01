# `reformed-agent-chronovm`

Pure-Rust ChronoVM `TerminalBackend` adapter matching [`yungSNAT/reformed-agent`](https://github.com/yungSNAT/reformed-agent)'s `hermes_core::TerminalBackend` contract (`execute_command`, `read_file`, `write_file`, `file_exists`) plus ChronoVM-native live CoW `checkpoint()` and `destroy()`.

- **Bare-metal AMD Zen 5 Linux 6.12 KVM microVMs:** ~85–165 ms sandbox create, 2.75 ms live Merkle CoW fork, up to 32 vCPU / 64 GiB, `$0/hr` paused idle.
- **Pure Rust (`reqwest` + `rustls-tls` + `tokio`):** zero OpenSSL dependency, safe UTF-8 output truncation, POSIX-safe shell quoting.

## Get a Free $5 Hobby API Key

Claim an instant API key with **$5 free hobby credit** (no credit card required):
👉 **[https://chronovm.com/studio?tab=billing&mode=register&utm_source=reformed_agent_chronovm](https://chronovm.com/studio?tab=billing&mode=register&utm_source=reformed_agent_chronovm)**

## Verification

```bash
cargo test
CHRONOVM_API_KEY="cvm_..." cargo test -- --ignored --nocapture
```
