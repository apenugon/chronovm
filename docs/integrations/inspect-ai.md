# Using ChronoVM with Inspect AI & Harbor (Terminal-Bench Evals)

> **Official UK AISI Inspect AI Extension (Merged [`UKGovernmentBEIS/inspect_ai#7768`](https://github.com/UKGovernmentBEIS/inspect_ai/pull/7768)):** ChronoVM is officially listed under **Sandboxes** in the [Inspect AI Extensions Directory](https://inspect.aisi.org.uk/extensions.html#sandboxes). Run hardware-isolated Zen 5 KVM microVMs in 10 seconds with `pip install "chronovm>=0.4.10" inspect-ai` and `inspect eval my_eval.py --sandbox chronovm` — **[Get a Free `$5` Starter Key (No Card)](https://chronovm.com/edge/auth/github/start?utm_source=inspect_ai&utm_medium=docs)** · **[Builder (`$29/mo`)](https://chronovm.com/builder?utm_source=inspect_ai)** · **[Pro (`$149/mo`)](https://chronovm.com/pro?utm_source=inspect_ai)**.

[ChronoVM](https://chronovm.com) is **the fastest Linux microVM cloud for parallel agent swarms** — making it an ideal hardware-isolated execution backend for [Inspect AI](https://inspect.aisi.org.uk/) (`UKGovernmentBEIS/inspect_ai`) and [Harbor / Terminal-Bench](https://github.com/laude-institute/harbor) evaluation fleets.

> **Public Verified Proof** — [Microsoft GitHub-hosted Runs #52926065715](https://github.com/apenugon/chronovm/actions/runs/52926065715) & [#52926671722](https://github.com/apenugon/chronovm/actions/runs/52926671722): **`12.47 ms`** median single-sandbox TTI (`5/5 PASS`), **`29.98 ms`** `10×` concurrent burst TTI (`10/10 PASS`), `7.44 ms` Merkle CoW checkpoint + `11.45 ms` live CoW fork, `32-vCPU` SMP burst in `42.59 ms`, `1.23 ms` (`162,601` commits/s) SQLite `fsync`, `7/7` conformance PASS.
>
> **Runnable Zero-Dep Cookbook #18:** [`examples/inspect-ai-eval-swarm/`](https://github.com/apenugon/chronovm/tree/main/examples/inspect-ai-eval-swarm) (`python3 eval_swarm.py --dry-run` or live with `CHRONOVM_API_KEY`; CI-verified `mypy --strict`).

When running 50–500 parallel evaluation trials, shared Docker containers suffer from host kernel escape risks, cold-start storms, memory pressure, and root-level eval tampering. ChronoVM solves all four natively on bare-metal AMD Zen 5:

- **Hardware KVM isolation per trial:** Dedicated Linux 6.12 guest kernel + `user_ns` + `mount_ns` + `pid_ns` + `Seccomp:2` (no shared host kernel).
- **2.75 ms live RAM+disk trial forks (`95%` shared Merkle RAM):** Checkpoint a benchmark task image once, fork `N` parallel rollouts in milliseconds (`#1` Burst TTI-10: `41.4 ms`).
- **Unhackable host FUSE eval guardrails:** Lock `/tests` or grading scripts at the host FUSE layer (`POST /edge/v1/sandboxes/{id}/policy`) so even a `root` agent inside the guest cannot modify its own test suite.
- **`$0/hr` idle sleep + cryptographic SHA-256 receipts:** Pause trials during slow LLM reasoning calls at `$0.00/hr`, and export immutable execution receipts + `$0` shareable replays for every trajectory.

---

## Option 1: Built-In Inspect AI Entry-Point Plugin (`--sandbox chronovm`)

The `chronovm` Python package (`v0.4.10` on PyPI, zero mandatory deps, automatic `uv`/macOS TLS fallback) registers `[project.entry-points."inspect_ai"]` (`chronovm.adapters.inspect_ai_plugin`) with `@sandboxenv(name="chronovm")`:

```bash
pip install "chronovm>=0.4.10" inspect-ai
export CHRONOVM_API_KEY="cvm_..."   # Free $5 starter key: https://chronovm.com/edge/auth/github/start?utm_source=inspect_ai&utm_medium=docs (or zero-browser POST /edge/v1/agent/trial)
inspect eval my_eval.py --sandbox chronovm
```

Or subclass/customize `SandboxEnvironment` directly with host FUSE grading-path protection:

```python
from __future__ import annotations

import asyncio
import os
from typing import Any

from chronovm import ChronoVMClient
from inspect_ai.util import ExecResult, SandboxEnvironment, sandboxenv


@sandboxenv(name="chronovm")
class ChronoVMSandboxEnvironment(SandboxEnvironment):
    """Hardware-isolated bare-metal Zen 5 KVM microVM sandbox for Inspect AI evals."""

    def __init__(self, client: ChronoVMClient, vm_id: str) -> None:
        self._client = client
        self._vm_id = vm_id

    @classmethod
    async def sample_init(
        cls,
        task_name: str,
        config: Any,
        metadata: dict[str, str],
    ) -> dict[str, SandboxEnvironment]:
        client = ChronoVMClient(
            base_url=os.environ.get("CHRONOVM_URL", "https://chronovm.com"),
            api_key=os.environ["CHRONOVM_API_KEY"],
        )
        template = metadata.get("chronovm_template", "base")
        cpus = int(metadata.get("chronovm_cpus", "4"))
        vm = await asyncio.to_thread(
            client.fork_sandbox, template=template, cpus=cpus, memory_mib=8192
        )
        # Optionally lock grading paths at host FUSE layer (blocks guest root tampering)
        protected = metadata.get("protected_paths", "")
        if protected:
            paths = [p.strip() for p in protected.split(",") if p.strip()]
            await asyncio.to_thread(client.set_policy, vm.vm_id, protected_paths=paths)
        return {"default": cls(client, vm.vm_id)}

    @classmethod
    async def sample_cleanup(
        cls,
        task_name: str,
        config: Any,
        environments: dict[str, SandboxEnvironment],
        interrupted: bool,
    ) -> None:
        for env in environments.values():
            if isinstance(env, ChronoVMSandboxEnvironment):
                await asyncio.to_thread(env._client.stop_vm, env._vm_id)

    async def exec(
        self,
        cmd: list[str],
        input: str | bytes | None = None,
        cwd: str | None = None,
        env: dict[str, str] | None = None,
        user: str | None = None,
        timeout: int | None = None,
        timeout_retry: bool = True,
    ) -> ExecResult[str]:
        import shlex

        shell_cmd = " ".join(shlex.quote(c) for c in cmd)
        if cwd:
            shell_cmd = f"cd {shlex.quote(cwd)} && {shell_cmd}"
        res = await asyncio.to_thread(self._client.exec_sandbox, self._vm_id, shell_cmd)
        return ExecResult(
            success=(res.exit_code == 0),
            returncode=res.exit_code,
            stdout=res.stdout,
            stderr=res.stderr,
        )

    async def write_file(self, file: str, contents: str | bytes) -> None:
        import base64, shlex

        raw = contents.encode("utf-8") if isinstance(contents, str) else contents
        b64 = base64.b64encode(raw).decode("ascii")
        await asyncio.to_thread(
            self._client.exec_sandbox,
            self._vm_id,
            f"mkdir -p $(dirname {shlex.quote(file)}) && printf %s {shlex.quote(b64)} | base64 -d > {shlex.quote(file)}",
        )

    async def read_file(self, file: str, text: bool = True) -> Any:
        import shlex

        res = await asyncio.to_thread(
            self._client.exec_sandbox, self._vm_id, f"cat {shlex.quote(file)}"
        )
        return res.stdout if text else res.stdout.encode("utf-8")
```

Run your Inspect AI evaluation with `--sandbox chronovm`:

```bash
export CHRONOVM_API_KEY="cvm_..."
inspect eval my_benchmark.py --sandbox chronovm --max-samples 32
```

---

## Option 2: Parallel Harbor / Terminal-Bench & RLVR Rollout Fleets

For high-throughput Best-of-N rollouts (Terminal-Bench, SWE-bench, OSWorld, GRPO/RLVR), use ChronoVM's native Merkle checkpointing + host-side `9 µs` diffing so you never re-boot a container between episodes:

```python
from __future__ import annotations

import os
from concurrent.futures import ThreadPoolExecutor
from chronovm import ChronoVMClient

client = ChronoVMClient(
    base_url=os.environ.get("CHRONOVM_URL", "https://chronovm.com"),
    api_key=os.environ["CHRONOVM_API_KEY"],
)


def run_trial(task_ckpt: str, trial_idx: int, agent_cmd: str) -> dict[str, object]:
    vm = client.fork_sandbox(template=task_ckpt, cpus=8, memory_mib=16384)
    try:
        out = vm.exec(agent_cmd)
        ckpt = f"trial-{trial_idx}"
        vm.checkpoint(ckpt)
        diff = client.chronofs_diff(base_ckpt=task_ckpt, head_ckpt=ckpt)
        return {"trial": trial_idx, "exit_code": out.exit_code, "diff_files": diff}
    finally:
        vm.stop()


with ThreadPoolExecutor(max_workers=16) as pool:
    results = list(
        pool.map(lambda i: run_trial("tb-task-042", i, "python3 /agent/solve.py"), range(16))
    )
```

---

## Why Eval & Research Teams Choose Bare-Metal AMD Zen 5

| Metric (Bare-Metal AWS Zen 5) | ChronoVM | Impact on Large Eval Suites |
|---|---:|---|
| **Burst TTI-10 (`10×` parallel VMs)** | **41.4 ms (`99.93` `#1`)** | Zero boot queue across 32–128 concurrent samples |
| **CPU-Burst (up to `32` vCPU)** | **93.98 (`#1` worldwide)** | Fast compilation, test suites, and numerical workloads |
| **FS-IO (`fsync` durable writes)** | **96.13 (`#1` worldwide)** | Fast package installs, git checkouts, and SQLite evals |
| **Active 4-vCPU / 8 GiB KVM Rate** | **`$0.015/hr`** | 50–85% cheaper per 1,000 rollouts than container clouds |
| **Idle Wait Cost (`sleep()`)** | **`$0.00/hr`** | Pay zero while waiting on slow reasoning model tokens |

---

## Pricing & Quick Links

- **Free Starter (`$0/mo`):** `$5` starter credit via [1-click GitHub OAuth](https://chronovm.com/edge/auth/github/start?utm_source=inspect_ai&utm_medium=docs) (no credit card, 2 concurrent VMs)
- **Builder (`$29/mo`):** `$30/mo` included credit, 8 concurrent VMs, live zero-reboot scaling ([Start Builder](https://chronovm.com/builder))
- **Pro (`$149/mo`):** `$150/mo` included credit, 32 concurrent VMs, up to **32 vCPU / 64 GiB** live SMP, Blackwell GPU teleport ([Start Pro](https://chronovm.com/pro))
- **Scale (`$999/mo`):** `$1,000/mo` credit, 128 concurrent VMs, dedicated bare-metal fleet nodes
- **Founding Swarm Partners:** [$500 free Pro credits](https://chronovm.com/partners) for builders, researchers, and creators running parallel agent swarms
- **60-Second Public Verifier:** [`verify_live_public.py`](https://github.com/apenugon/chronovm/blob/main/examples/benchmark-swarm/verify_live_public.py) · **MCP Setup:** [`/docs/mcp`](/docs/mcp) · **RL/Eval Swarms:** [`/docs/rl-eval-swarms`](/docs/rl-eval-swarms)
