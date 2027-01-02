# openinterpreter-chronovm-sandbox

Pure-Rust ChronoVM sandbox backend for
[OpenInterpreter](https://github.com/openinterpreter/openinterpreter) (`★69,184`),
implementing the `SandboxManager` / `SandboxSelection` / `SandboxPolicy`
remote sandboxing contract on top of **ChronoVM** bare-metal AMD Zen 5 /
Linux 6.12 KVM microVMs.

This is the 23rd pure-Rust crate in the ChronoVM adapter ecosystem
(Adapter #73).

> [!IMPORTANT]
> ## Hosted Service Notice
>
> This backend talks to the **hosted ChronoVM Edge REST service** at
> `https://chronovm.com`. A free Starter tier (no credit card) is available
> at <https://chronovm.com/studio?tab=billing>.
>
> Self-hosted Edge is also supported: set `CHRONOVM_BASE_URL` to your own
> Edge endpoint. The wire contract is identical.

## Quick start

```rust
use openinterpreter_chronovm_sandbox::{
    ChronoVmConfig, ChronoVmSandboxManager, CommandSpec, SandboxPolicy,
};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let cfg = ChronoVmConfig::new("https://chronovm.com", std::env::var("CHRONOVM_API_KEY")?);
    let mgr = ChronoVmSandboxManager::new(cfg)?;

    // Lazily provisions a KVM microVM on first call, reuses on subsequent calls.
    let spec = CommandSpec::new("echo").with_args(vec!["hello".to_string()]);
    let policy = SandboxPolicy::full_access();
    let out = mgr.execute(&spec, &policy).await?;
    println!("stdout: {} (exit {})", out.stdout, out.exit_code);

    mgr.destroy_active().await?;
    Ok(())
}
```

## Sandbox selection

OpenInterpreter's policy contract offers four backends. ChronoVM implements
the KVM-backed variant and maps the others onto KVM microVMs with varying
degrees of restriction:

| Selection              | Template used | Writable roots | Network | Env allowlist |
|------------------------|---------------|----------------|---------|---------------|
| `ChronoVmKvm`          | `coding-agent`| yes            | yes     | enforced      |
| `ReadOnly`             | `read-only`   | no             | no      | enforced      |
| `WorkspaceWrite`       | `read-only`   | yes (roots)    | no      | enforced      |
| `DangerFullAccess`     | `coding-agent`| yes            | yes     | enforced      |

## ChronoVM Edge REST

Every sandbox lifecycle call goes through the ChronoVM Edge REST API
(default base URL `https://chronovm.com`, overridable via `CHRONOVM_BASE_URL`
or [`ChronoVmConfig::base_url`]):

| Method | Path                                       | Body                                          |
|--------|--------------------------------------------|-----------------------------------------------|
| POST   | `/edge/v1/sandboxes`                       | `{"template","vcpus","mem_mib"}`              |
| POST   | `/edge/v1/sandboxes/{id}/exec`             | `{"command": "..."}`                          |
| POST   | `/edge/v1/sandboxes/{id}/checkpoint`       | `{}` (SINGULAR path)                          |
| POST   | `/edge/v1/sandboxes/{id}/sleep`            | `{}`                                          |
| POST   | `/edge/v1/sandboxes/{id}/wake`             | `{}`                                          |
| DELETE | `/edge/v1/sandboxes/{id}`                  | — (404 is idempotent OK)                      |

## Wire conventions

- **Sandbox ID resolution**: top-level `vm_id` → `sandbox_id` → `id` →
  `daemon.vm_id` → `daemon.sandbox_id`. The live Edge puts the public id at
  top-level `vm_id`; `daemon.vm_id` is internally tenant-prefixed.
- **Exec framing**: commands are wrapped with the `__OI_CVM_EXIT__:<code>`
  sentinel footer. Both the adapter sentinel and ChronoVM's guest daemon
  `__CMD_DONE__:<code>` marker are stripped from clean stdout. Precedence:
  `__OI_CVM_EXIT__` > `__CMD_DONE__` > `daemon.exit_code` > `0`.
- **Env allowlist**: when `policy.env_allowlist` is non-empty, every key in
  `spec.env` must be in the allowlist, otherwise
  [`ChronoVmError::InvalidPolicy`] is returned. Invalid POSIX keys
  (`[A-Za-z_][A-Za-z0-9_]*`) are rejected with
  [`ChronoVmError::InvalidEnvKey`].
- **File transfer**: `write_file` / `read_file` base64 round-trip payloads
  on the wire (guest stdout strips raw `\t` and non-ASCII bytes). Writes
  create the parent directory with `mkdir -p "$(dirname ...)"`.

## Purity

- **Zero OpenSSL**: `reqwest` is built with `rustls-tls` only.
- **Zero `unsafe`** (not even in tests): `#![forbid(unsafe_code)]`.
- **Zero warnings** under `cargo clippy --all-targets -- -D warnings`.

## Testing

```bash
# Pure helpers + mock HTTP server (no network, no API key).
cargo test

# Live smoke test against the real ChronoVM Edge.
CHRONOVM_API_KEY=cvm_... cargo test --test live_e2e -- --ignored
```

## License

Apache-2.0