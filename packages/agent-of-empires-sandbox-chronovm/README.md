# agent-of-empires-sandbox-chronovm

Pure-Rust `SandboxBackend` adapter (**Adapter #68, 19th pure-Rust crate**) for
[agent-of-empires](https://github.com/search?q=agent-of-empires)
(`src/plugin/sandbox.rs` & `src/plugin/launch.rs`), backed by **ChronoVM**
bare-metal AMD Zen 5 / Linux 6.12 KVM microVMs.

The crate re-declares a minimal, self-contained mirror of AoE's core
`SandboxBackend` / `ResolvedLaunch` / `PreparedLaunch` types so downstream
code can depend on this single crate without pulling in the whole AoE
workspace — while implementing the full ChronoVM Edge lifecycle: create, exec,
file transfer, checkpoint, fork, sleep, wake and destroy.

- **Zero OpenSSL** — `reqwest` with `rustls-tls` only.
- **Zero `unsafe`** — `#![forbid(unsafe_code)]`.
- **Zero warnings** — `cargo clippy --all-targets -- -D warnings`.

## ChronoVM Edge REST

| Method | Path | Body |
| ------ | ---- | ---- |
| `POST`   | `/edge/v1/sandboxes`                 | `{"template","vcpus","mem_mib"}` (fork passes the checkpoint id as `template`) |
| `POST`   | `/edge/v1/sandboxes/{id}/exec`       | `{"command":"..."}` (field `command`, never `cmd`) |
| `POST`   | `/edge/v1/sandboxes/{id}/checkpoint` | `{}` (SINGULAR path) |
| `POST`   | `/edge/v1/sandboxes/{id}/sleep`      | `{}` |
| `POST`   | `/edge/v1/sandboxes/{id}/wake`       | `{}` |
| `DELETE` | `/edge/v1/sandboxes/{id}`            | — (404 is idempotent OK) |

Auth is `Authorization: Bearer <api_key>`; the base URL defaults to
`https://chronovm.com` (trailing `/` stripped).

## Exec framing

`exec` renders the env map into a deterministic, injection-safe prefix of
sorted POSIX `export KEY='escaped_val';` statements (keys validated against
`[A-Za-z_][A-Za-z0-9_]*`), then wraps the command with an exit sentinel:

```text
(export K='v'; cmd)
__rc=$?; printf '\n__AOE_CVM_EXIT__:%s\n' "$__rc"
```

Both the adapter's `__AOE_CVM_EXIT__:<code>` sentinel and ChronoVM's guest
daemon `__CMD_DONE__:<code>` marker are stripped from the clean stdout.
Precedence: `__AOE_CVM_EXIT__` > `__CMD_DONE__` > `daemon.exit_code` > `0`.

## File transfer

`write_file` / `read_file` always **base64 round-trip** payloads on the wire
(guest stdout strips raw `\t` and non-ASCII bytes), while the public APIs stay
plain bytes (`&[u8]` / `Vec<u8>`) and UTF-8 (`&str` / `String`) for
convenience. Writes are verified by reading the payload back.

## Usage

```rust
use std::collections::BTreeMap;
use std::path::PathBuf;

use agent_of_empires_sandbox_chronovm::backend::ChronoVmSandboxBackend;
use agent_of_empires_sandbox_chronovm::client::ChronoVmConfig;
use agent_of_empires_sandbox_chronovm::types::{ResolvedLaunch, SandboxBackend};

let cfg = ChronoVmConfig::new("https://chronovm.com", "cvm_your_key");
let backend = ChronoVmSandboxBackend::new(cfg)?;
assert_eq!(backend.name(), "chronovm");

let launch = ResolvedLaunch {
    program: PathBuf::from("/usr/bin/python3"),
    args: vec!["-c".into(), "print('hi')".into()],
    cwd: PathBuf::from("/workspace"),
    env: BTreeMap::new(),
};

let prepared = backend.prepare(&launch)?;      // injects CHRONOVM_* config
let output = backend.run_launch(&launch).await?; // lazy-provisions a microVM
println!("exit={} stdout={}", output.exit_code, output.stdout);
```

`ChronoVmSandboxBackend::from_env()` reads `CHRONOVM_API_KEY`,
`CHRONOVM_BASE_URL`, `CHRONOVM_TEMPLATE`, `CHRONOVM_VCPUS` and
`CHRONOVM_MEM_MIB` from the environment.

## `prepare()` semantics

`SandboxBackend::prepare` validates that `launch.program` is non-empty and
every env key is a valid POSIX identifier, then returns a `PreparedLaunch`
whose env preserves the user's variables while injecting the deterministic
ChronoVM configuration:

| Variable | Value |
| -------- | ----- |
| `CHRONOVM_BASE_URL`      | configured base URL |
| `CHRONOVM_TEMPLATE`      | `coding-agent` (default) |
| `CHRONOVM_VCPUS`         | `4` (default) |
| `CHRONOVM_MEM_MIB`       | `4096` (default) |
| `CHRONOVM_REMOTE_CWD`    | `launch.cwd` |
| `CHRONOVM_SANDBOX_PREFIX`| `aoe-sandbox-` |

## Tests

```bash
export PATH="$HOME/.rustup/toolchains/$(rustup show active-toolchain | awk '{print $1}')/bin:$PATH"
cargo test
cargo clippy --all-targets -- -D warnings
```

Live smoke test (needs a real API key):

```bash
CHRONOVM_API_KEY=cvm_... cargo test --test live_e2e -- --ignored
```