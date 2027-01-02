# ChronoVM Cookbook #18 — Inspect AI Parallel Eval Swarm on Zen 5 KVM microVMs


**Start in 10 seconds:** [Get Free $5 API Key (1-Click GitHub →)](https://chronovm.com/edge/auth/github/start?utm_source=cookbook_inspect_ai) · [Open Studio](https://chronovm.com/studio) · [Builder $29/mo (8 VMs · $30 credit)](https://chronovm.com/builder?utm_source=cookbook_inspect_ai) · [Pro $149/mo (32 VMs · $150 credit · GPU)](https://chronovm.com/pro?utm_source=cookbook_inspect_ai) · [Cost Calculator](https://chronovm.com/?view=calculator)

Zero-dependency, `mypy --strict`-clean Python cookbook: run 4 deterministic Inspect AI evaluation tasks in parallel across hardware-isolated ChronoVM bare-metal AMD Zen 5 KVM microVMs, using **only the Python 3.10+ stdlib** (`urllib.request`, `concurrent.futures`, `dataclasses`). Python is required here (Inspect AI is a Python framework) and every function, class, and method carries complete type annotations.

## Verified Zen 5 Benchmarks

From the latest verified public GitHub-hosted runs (#52926065715 & #52926671722):

| Metric | Value |
|---|---:|
| Single sandbox TTI | **12.47 ms** |
| 10× concurrent burst TTI | **29.98 ms** |
| Merkle CoW checkpoint | **7.44 ms** |
| Live Merkle CoW fork | **11.45 ms** |
| 32-vCPU burst | **42.59 ms** |
| SQLite fsync | **1.23 ms / 162,601 commits/s** |
| Active compute | **$0.015/hr** |
| Idle freeze (`sleep()`) | **$0.00/hr** |

## How it maps to Inspect AI `SandboxEnvironment`

`eval_swarm.py` implements a lightweight `ChronoVMSandboxEnvironment` adapter that mirrors Inspect AI's plugin lifecycle, with HTTP done via `urllib.request` against `https://chronovm.com/edge/v1/sandboxes`:

| Inspect AI hook | Adapter method | ChronoVM Edge API call |
|---|---|---|
| `sample_init` | `ChronoVMSandboxEnvironment.sample_init()` | `POST /edge/v1/sandboxes` |
| `exec` | `exec(cmd)` | `POST /edge/v1/sandboxes/{id}/exec` |
| `read_file` | `read_file(path)` | `POST .../exec` with `cat` |
| `write_file` | `write_file(path, contents)` | `POST .../exec` with base64 write |
| — (checkpoint/fork) | `checkpoint()` / `fork(ckpt_id)` | `POST .../{id}/checkpoint`, `POST /edge/v1/sandboxes {"template": ckpt_id}` |
| `sample_cleanup` | `sample_cleanup()` | `DELETE /edge/v1/sandboxes/{id}` |

A `ThreadPoolExecutor` fans out the 4 benchmark tasks (arithmetic oracle, SQLite fsync durability, Merkle fork integrity, idle-freeze cost model), each in its own forked microVM, then grades deterministically (exit code + stdout sentinel) and emits a versioned JSON result schema with SHA-256 receipts.

## Quickstart

Dry-run — full orchestration, JSON schema, and grading validated locally, **zero network calls**:

```bash
python3 eval_swarm.py --dry-run
```

Live — one forked microVM per task against the ChronoVM Edge API:

```bash
export CHRONOVM_API_KEY="cvm_..."   # get a key at https://chronovm.com
python3 eval_swarm.py
```

Options: `--workers N` (parallel worker count, default 4). Falls back to dry-run automatically when `CHRONOVM_API_KEY` is unset. Exits 0 when all tasks pass.

## Founding Swarm Partners

Running parallel agent or eval swarms? Founding Swarm Partners get **$500 in free Pro credits** — builders, researchers, and creators shaping the reference eval-fleet patterns.

👉 [Apply at chronovm.com/partners](https://chronovm.com/partners)