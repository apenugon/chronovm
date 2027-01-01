# `cua-contrib-chronovm`

Pure-Rust ChronoVM provider matching [`trycua/cua`](https://github.com/trycua/cua)'s `cua_sandbox_core::Provider` contract (`libs/cua/crates/cua-contrib/src/{daytona,e2b,modal}.rs`) backed by **[ChronoVM](https://chronovm.com)** bare-metal AMD Zen 5 Linux 6.12 KVM microVMs.

- **Full `Provider` lifecycle:** `name`, `capabilities`, `check_configured`, `create`, `get`, `list`, `delete`, `endpoint` (`/edge/app/{port}-{vm_id}/`), `$0/hr` `suspend` (`/sleep`), `resume` (`/wake`), `keep_alive`, plus live Merkle CoW `checkpoint()`.
- **Pure Rust (`reqwest` + `rustls-tls` + `tokio`):** zero OpenSSL dependency, up to 32 vCPU / 64 GiB SMP, ~12.5 ms public TTI.

## Get a Free $5 Hobby API Key

Claim an instant API key with **$5 free hobby credit** (no credit card required):
👉 **[https://chronovm.com/studio?tab=billing&mode=register&utm_source=cua_contrib_chronovm](https://chronovm.com/studio?tab=billing&mode=register&utm_source=cua_contrib_chronovm)**

## Verification

```bash
cargo test --lib
CHRONOVM_API_KEY="cvm_..." cargo test --lib -- --ignored --nocapture
```
