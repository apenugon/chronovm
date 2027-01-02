# microsandbox-chronovm-backend

Pure-Rust ChronoVM backend for [superradcompany/microsandbox](https://github.com/superradcompany/microsandbox)'s
`SandboxOps` trait, backed by **ChronoVM** bare-metal AMD Zen 5 / Linux 6.12
KVM microVMs.

This is Pure-Rust crate #28 in the ChronoVM adapter family. It mirrors the
style of the existing [`nasiko-chronovm-sandbox`](../nasiko-chronovm-sandbox)
and [`smolvm-chronovm-backend`](../smolvm-chronovm-backend) crates: zero
OpenSSL, zero `unsafe`, zero warnings.

## Hosted service notice

This backend talks to the hosted ChronoVM Edge REST service at
<https://chronovm.com>. A free Starter tier (no credit card) is available at
<https://chronovm.com/studio?tab=billing>. Self-hosted Edge is also supported
via [`CHRONOVM_BASE_URL_ENV`].

## ChronoVM Edge REST

Every sandbox lifecycle call goes through the ChronoVM Edge REST API
(default base URL `https://chronovm.com`, overridable via `CHRONOVM_BASE_URL`
or [`ChronoVmConfig::base_url`]):

- `POST   /edge/v1/sandboxes`                  — create (`{"template","vcpus","mem_mib"}`; forking passes the checkpoint id as `template`)
- `POST   /edge/v1/sandboxes/{id}/exec`        — run a shell command (field `command`)
- `POST   /edge/v1/sandboxes/{id}/checkpoint`  — Merkle CoW checkpoint (SINGULAR path, body `{}`)
- `POST   /edge/v1/sandboxes/{id}/sleep`       — hibernate, `$0/hr` (body `{}`)
- `POST   /edge/v1/sandboxes/{id}/wake`        — resume (body `{}`)
- `DELETE /edge/v1/sandboxes/{id}`             — destroy (404 is idempotent OK)

## Trait contract

This crate re-declares a minimal, self-contained mirror of microsandbox's core
sandbox types and the `SandboxOps` trait contract (so downstream code can
depend on this single crate without pulling in the whole microsandbox
workspace):

```rust
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

pub enum SandboxStatus { Created, Running, Sleeping, Stopped }

pub trait SandboxOps: Send + Sync {
    fn default_stop_timeout(&self) -> Duration;
    fn create<'a>(&'a self, config: SandboxConfig, start: bool) -> BoxFuture<'a, Result<SandboxHandle, Error>>;
    fn create_detached<'a>(&'a self, config: SandboxConfig) -> BoxFuture<'a, Result<SandboxHandle, Error>>;
    fn start<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Result<SandboxHandle, Error>>;
    fn start_detached<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Result<SandboxHandle, Error>>;
    fn start_identified<'a>(&'a self, name: &'a str, identity: SandboxIdentity) -> BoxFuture<'a, Result<SandboxHandle, Error>>;
    fn get<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Result<SandboxRecord, Error>>;
    fn list<'a>(&'a self) -> BoxFuture<'a, Result<Vec<SandboxRecord>, Error>>;
    fn stop<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Result<(), Error>>;
    fn kill<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Result<(), Error>>;
    fn remove<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Result<(), Error>>;
}
```

`SandboxHandle` additionally exposes `exec`, `write_file`, `read_file`, plus
ChronoVM superpowers: `checkpoint`, `fork`, `sleep`, `wake`.

## Wire conventions

- **Sandbox ID resolution**: top-level `vm_id` → `sandbox_id` → `id` →
  `daemon.vm_id` → `daemon.sandbox_id`. The live Edge puts the public id at
  top-level `vm_id`; `daemon.vm_id` is internally tenant-prefixed.
- **Exec framing**: commands are wrapped with the `__MSB_CVM_EXIT__:<code>`
  sentinel footer. `timeout <secs>` is applied BEFORE `cd <cwd> && ...`.
- **File transfer**: `write_file` / `read_file` base64 round-trip payloads
  on the wire. Writes create the parent directory with
  `mkdir -p "$(dirname ...)"`. All base64 payloads are decoded leniently
  (Linux `base64` wraps at 76 columns, so ALL ASCII whitespace is stripped
  before decoding).

## Purity

- **Zero OpenSSL**: `reqwest` is built with `rustls-tls` only.
- **Zero `unsafe`** (not even in tests): `#![forbid(unsafe_code)]`.
- **Zero warnings** under `cargo clippy --all-targets -- -D warnings`.

## Testing

- `cargo test` runs the unit and mock-HTTP-server test suite (30+ tests).
- `CHRONOVM_API_KEY=cvm_... cargo test --test live_e2e -- --ignored`
  exercises the full lifecycle against the live Edge API, ALWAYS destroying
  every VM it creates.