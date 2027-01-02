# openshell-chronovm-isolation

Pure-Rust ChronoVM isolation backend for
[NVIDIA OpenShell](https://github.com/ai-openshell/openshell), implementing
the exact `IsolationBackend` trait from
`crates/openshell-isolation-interface/src/contract.rs` on top of
**ChronoVM** bare-metal AMD Zen 5 / Linux 6.12 KVM microVMs.

This is Pure-Rust crate #31 in the ChronoVM adapter ecosystem
(Adapter #31).

> [!IMPORTANT]
> ## Hosted Service Notice
>
> This backend talks to the **hosted ChronoVM Edge REST service** at
> `https://chronovm.com`. A free Starter tier (no credit card) is available
> at <https://chronovm.com/studio?tab=billing>.
>
> Self-hosted Edge is also supported: set `CHRONOVM_BASE_URL` to your own
> Edge endpoint. The wire contract is identical.

## The OpenShell `IsolationBackend` contract

This crate re-declares a minimal, self-contained mirror of the upstream
contract — so downstream code can depend on this single crate without
pulling in the whole OpenShell workspace:

```rust
#[async_trait]
pub trait IsolationBackend: Send + Sync {
    fn backend_name(&self) -> &'static str;
    async fn attach(&self, descriptor: &BackendDescriptor) -> Result<ResolvedWorkloadIdentity, BackendError>;
    async fn confirm_ready(&self, identity: &ResolvedWorkloadIdentity) -> Result<(), BackendError>;
    async fn exec(&self, identity: &ResolvedWorkloadIdentity, spec: &ExecSpec) -> Result<ExecOutcome, BackendError>;
    async fn write_file(&self, identity: &ResolvedWorkloadIdentity, path: &str, content: &str) -> Result<(), BackendError>;
    async fn read_file(&self, identity: &ResolvedWorkloadIdentity, path: &str) -> Result<String, BackendError>;
    async fn terminate(&self, identity: &ResolvedWorkloadIdentity) -> Result<(), BackendError>;
}
```

with the exact upstream error taxonomy:

```rust
pub enum BackendError {
    Descriptor(String), Denied(String), Unavailable(String),
    Unsupported(String), Attach(String), Confirm(String),
    Process(String), Terminated(String),
    // + setup-time variants: MissingApiKey, HttpSetup, Remote, Decode
}

pub enum BackendErrorKind { Invalid, Denied, Unavailable, Unsupported, Failed, Terminated }

pub enum ResolveError { NotFound, Failed(String) }
```

[`ChronoVmIsolationBackend`] implements the trait and adds ChronoVM
superpowers: `checkpoint_boundary()`, `fork_boundary()`,
`sleep_boundary()`, `wake_boundary()`.

## Quick start

```rust
use openshell_chronovm_isolation::{
    ChronoVmDescriptorPayload, ChronoVmIsolationBackend, ExecSpec, IsolationBackend,
};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let backend = ChronoVmIsolationBackend::from_env()?;

    // Mint a descriptor: JSON payload carrying provenance + optional
    // microVM sizing overrides.
    let payload = ChronoVmDescriptorPayload {
        source: Some("my-agent".to_string()),
        resource_digest: Some("sha256:...".to_string()),
        ..Default::default()
    };
    let identity = backend.attach(&payload.to_descriptor()).await?;

    backend.confirm_ready(&identity).await?;

    let outcome = backend
        .exec(&identity, &ExecSpec::from_argv(vec!["echo".into(), "hi".into()]))
        .await?;
    println!("exit={} stdout={}", outcome.exit_code, outcome.stdout);

    backend.write_file(&identity, "/work/notes.txt", "hello\n").await?;
    let content = backend.read_file(&identity, "/work/notes.txt").await?;
    assert_eq!(content, "hello\n");

    // ChronoVM superpowers.
    let ckpt = backend.checkpoint_boundary(&identity).await?;
    let fork = backend.fork_boundary(&identity).await?;
    backend.sleep_boundary(&identity).await?;
    backend.wake_boundary(&identity).await?;

    // ALWAYS clean up: terminate the attached VM and the fork.
    backend.terminate(&identity).await?;
    backend.destroy_sandbox_by_id(&fork).await?;
    Ok(())
}
```

## Descriptor identity rules

[`ResolvedWorkloadIdentity::new`] enforces the strict upstream validation:

- `uid == 0` → rejected (root)
- `gid == 0` → rejected (root group)
- `supplementary_gids.contains(&0)` → rejected
- empty (or whitespace-only) `source` / `resource_digest` → rejected
- `supplementary_gids` are deduplicated and sorted on construction

Serde deserialization routes through the same `TryFrom`/`new` path, so
invalid zero-UID descriptors **never bypass validation** — even when they
arrive as JSON over the wire.

## ChronoVM Edge REST wire contract

| Operation | Request |
|---|---|
| Create | `POST /edge/v1/sandboxes` `{"template","vcpus","mem_mib"}` |
| Exec | `POST /edge/v1/sandboxes/{id}/exec` `{"command": "..."}` |
| Checkpoint | `POST /edge/v1/sandboxes/{id}/checkpoint` `{}` (SINGULAR path) |
| Fork | `POST /edge/v1/sandboxes` with `template: <ckpt_id>` |
| Sleep / Wake | `POST /edge/v1/sandboxes/{id}/sleep` & `/wake` `{}` |
| Destroy | `DELETE /edge/v1/sandboxes/{id}` (404 is idempotent OK) |

Wire conventions enforced by this crate:

- **Sandbox ID resolution**: top-level `vm_id` → `sandbox_id` → `id` FIRST;
  `daemon.*` fields are only a last-resort fallback (they are internally
  tenant-prefixed).
- **Exec framing**: commands are wrapped with
  `printf '\n__OPENSHELL_CVM_EXIT__:%s\n' "$__rc"` — `%s` as a printf
  format with `$__rc` passed as a separate argv, never interpolated inside
  single quotes.
- **Timeout ordering**: `timeout <secs>` is applied BEFORE
  `cd <cwd> && ...` so the timeout wraps the whole pipeline.
- **File transfer**: base64 round-trip; writes create the parent directory
  with `mkdir -p "$(dirname ...)"`; ALL ASCII whitespace is stripped before
  base64 decode (Linux `base64` wraps at 76 columns).
- **No lock across `.await`**: attachment state is snapshotted and the guard
  dropped before every remote call (`clippy::await_holding_lock` clean).

## Environment

| Variable | Purpose |
|---|---|
| `CHRONOVM_API_KEY` | Bearer API key (required). Free key: <https://chronovm.com/studio?tab=billing> |
| `CHRONOVM_BASE_URL` | Override the Edge base URL (default `https://chronovm.com`) |

## Testing

```bash
# Unit / mock tests (no network required):
cargo test

# Live end-to-end smoke test (needs a real API key; ALWAYS terminates all
# created VMs, including forks):
CHRONOVM_API_KEY=cvm_... cargo test --test live_e2e -- --ignored
```

## Purity

- **Zero OpenSSL**: `reqwest` is built with `rustls-tls` only.
- **Zero `unsafe`** (not even in tests): `#![forbid(unsafe_code)]`.
- **Zero warnings** under `cargo clippy --all-targets -- -D warnings`.

## License

Apache-2.0