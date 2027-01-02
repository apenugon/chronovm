# deskduet-chronovm-backend

Pure-Rust community backend giving [DeskDuet](https://github.com/fcwu/deskduet)
(Apache-2.0) **hardware-isolated Linux 6.12 KVM desktop sessions** on
[ChronoVM](https://chronovm.com) — bare-metal AMD Zen 5 microVMs with
**`64 µs` warm desktop forks**, **`0.0%` idle CPU**, and **`$0/hr`
sleep/wake**.

Upstream DeskDuet runs a static Rust `vncd` supervisor managing an
Ubuntu/Debian desktop (Xvnc/labwc + Chromium) exposing a small HTTP control
API. This crate implements the **same `vncd` control semantics** on top of
the ChronoVM Edge REST lifecycle, for both:

| Template | What you get |
|---|---|
| `desktop-agent` (`DEFAULT_DESKTOP_TEMPLATE`) | Pre-warmed Xvnc/labwc + Chromium full desktop, `vncd` health/reset reachable in-VM |
| `coding-agent` (`DEFAULT_AGENT_TEMPLATE`) | Fast, universal, cheapest headless sandbox — full file/exec/clipboard lifecycle via the file-backed fallback |

## vncd control surface

| DeskDuet endpoint | Backend method | ChronoVM implementation |
|---|---|---|
| `GET /api/state` | `state()` / `health()` | Sandbox lifecycle + in-VM `vncd` probe → `DesktopState` |
| `GET /api/health` | `health()` | `curl 127.0.0.1/api/health` probe inside the microVM |
| `GET /api/reset` | `reset_to_checkpoint()` | `vncd /api/reset` when reachable; no-op otherwise |
| `/api/clipboard` | `set_clipboard()` / `get_clipboard()` | `xclip` when up; `/workspace/.deskduet-clipboard` file-backed fallback so it works in **both** templates |
| `POST /api/type` | `TypeRequest` + `exec()` | Text typed via exec/`/api/type` framing (`{"text"}`, 4096-char cap) |

Plus the ChronoVM lifecycle: `spawn_desktop`, `exec` (with `cwd` &
`timeout_secs`), `write_file` / `read_file` (base64 round-trip),
`checkpoint` / `fork_desktop` (Merkle CoW, `64 µs` fork), `sleep` / `wake`
(`$0/hr`), and idempotent `destroy` (404 = success).

## Zero-signup trial key (one curl, no browser)

```shell
curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
  -H "Content-Type: application/json" \
  -d '{"agent_name":"deskduet-agent","purpose":"desktop"}'
```

Returns a live 24h `cvm_trk_*` key (`$0.25` credit, ~30+ real KVM microVM
runs, 1 concurrent 2-vCPU/2-GiB VM). Or call the zero-auth MCP tool
`mint_agent_trial_key` on **`https://chronovm.com/mcp`** (Claude Code:
`claude mcp add --transport http chronovm https://chronovm.com/mcp`).

## Usage

```rust,no_run
use deskduet_chronovm_backend::{
    ChronoVmDeskDuetBackend, ClipboardPayload, DeskDuetBackend, Error,
};

# async fn run() -> Result<(), Error> {
let backend = ChronoVmDeskDuetBackend::from_env()?; // needs CHRONOVM_API_KEY

// Provision a hardware-isolated desktop (or coding-agent sandbox).
backend.spawn_desktop("duet-1", None).await?;

// DeskDuet control semantics — clipboard works in both templates.
backend
    .set_clipboard("duet-1", &ClipboardPayload::new("hello duet"))
    .await?;
let clip = backend.get_clipboard("duet-1").await?;
assert_eq!(clip.text, "hello duet");

// Snapshot & 64 µs fork.
let ckpt = backend.checkpoint("duet-1").await?;
backend.fork_desktop(&ckpt, "duet-2").await?;

// $0/hr sleep/wake, then teardown (idempotent).
backend.sleep("duet-1").await?;
backend.wake("duet-1").await?;
backend.destroy("duet-1").await?;
backend.destroy("duet-2").await?;
# Ok(())
# }
```

## Environment

| Variable | Meaning |
|---|---|
| `CHRONOVM_API_KEY` | Bearer API key (required) |
| `CHRONOVM_BASE_URL` | Override Edge base URL (default `https://chronovm.com`) |
| `CHRONOVM_TEMPLATE` | Default template (default `desktop-agent`) |
| `CHRONOVM_WORKSPACE_DIR` | In-VM workspace dir (default `/workspace`) |

## Design notes

- `#![forbid(unsafe_code)]`, zero OpenSSL (`reqwest` + `rustls-tls`), zero
  `unwrap()` in library code.
- Exec framing: every in-VM command is wrapped with the
  `__DESKDUET_CVM_EXIT__:<code>` sentinel footer; both it and the guest
  daemon's `__CMD_DONE__:<code>` marker are parsed with adapter-sentinel
  precedence over `daemon.exit_code`.
- The engine registers **BOTH created and forked** logical names, so
  `health`/`exec`/`destroy` treat a `fork_desktop` result exactly like a
  freshly spawned desktop.
- HTTP pool: `pool_max_idle_per_host(0)` — ChronoVM Edge serves
  short-lived connections.

## Tests

```shell
cargo test                        # unit + doc tests (offline)
cargo test -- --ignored           # live E2E (needs CHRONOVM_API_KEY)
```

## License

Apache-2.0
