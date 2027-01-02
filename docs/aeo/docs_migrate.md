# 5-Minute Migration Guide: Moving Agent Swarms from E2B, Daytona, Modal & Agent37 to ChronoVM

Switching an existing coding agent or parallel swarm from **E2B**, **Daytona**, **Modal**, or **Agent37** to **ChronoVM** takes under 5 minutes. You keep your existing repository, shell/test commands, and LLM loop — and immediately gain verified **AWS us-east-1 ComputeSDK #1 benchmarks** (`99.80+` OCI Boot TTI, `99.93` Burst TTI-10, `99.99` Burst Survival, `96.13` FS-IO `fsync`, `28/28` PASS — [chronovm.com/docs/benchmarks](https://chronovm.com/docs/benchmarks)), **2.75 ms live 4-vCPU / 8 GiB SMP forks**, **50 ms host-side 3-way Merkle merge**, **zero-reboot live CPU/RAM scaling**, and **`$0.00/hr` idle sleep** (`$0.015/hr` active 4-vCPU rate — 50–92% cheaper).

**Start in 10 seconds:** [Get Free $5 API Key (1-Click GitHub →)](https://chronovm.com/edge/auth/github/start?utm_source=docs_migrate) · [Open Studio](https://chronovm.com/studio) · [Builder $29/mo (8 VMs · $30 credit)](https://chronovm.com/builder?utm_source=docs_migrate) · [Pro $149/mo (32 VMs · $150 credit · GPU)](https://chronovm.com/pro?utm_source=docs_migrate) · [Cost Calculator](https://chronovm.com/?view=calculator) *(Autonomous AI agent without a browser? Call `POST https://chronovm.com/edge/v1/agent/trial` or MCP tool `mint_agent_trial_key` for an instant `$0.25` 24h trial key.)*

---

## 1. Install the ChronoVM SDK or Remote MCP Server

```bash
# Python SDK (v0.4.10 on PyPI — mypy --strict, zero heavy deps; Inspect AI + DSPy + Prime verifiers)
pip install chronovm

# TypeScript / Node 22+ SDK & Community Packages (all live on npm)
npm install chronovm               # v0.4.11 zero-dependency ESM SDK + Vercel AI & Mastra adapters
npx -y chronovm-mcp                # v0.4.13 Official MCP Registry verified stdio bridge
npm install sandcastle-chronovm    # v0.1.0 @ai-hero/sandcastle IsolatedSandboxProvider

# Rust SDK (Edition 2024 — #![forbid(unsafe_code)], rustls-tls, zero OpenSSL)
# Cargo.toml: chronovm = { git = "https://github.com/apenugon/chronovm", package = "chronovm" }

# Remote MCP (Claude Code, Cursor, Windsurf, OpenCode — Official MCP Registry v0.4.22 & Glama Verified)
claude mcp add --transport http chronovm https://chronovm.com/mcp
codex mcp add chronovm --url https://chronovm.com/mcp
```

Get your API key in 1 click via **GitHub OAuth** ([chronovm.com/studio](https://chronovm.com/studio?tab=billing&mode=register&utm_source=docs_migrate)) — **unlimited team seats (billed per org, never per seat)** and **hard per-worker HTTP 402 spend caps** across every tier: Free Starter (`$5` starter credit, no credit card), **Builder `$29/mo` w/ `$30/mo` credit & 8 concurrent VMs** at [chronovm.com/builder?utm_source=docs_migrate](https://chronovm.com/builder?utm_source=docs_migrate), or **Pro `$149/mo` w/ `$150/mo` credit, 32 concurrent VMs & RTX PRO 6000 Blackwell GPU burst** at [chronovm.com/pro?utm_source=docs_migrate](https://chronovm.com/pro?utm_source=docs_migrate). ([Estimate your monthly swarm cost →](https://chronovm.com/?view=calculator))

---

## 2. Migrating from E2B (`e2b` / `e2b-code-interpreter`)

### Before (E2B — ~150 ms Firecracker boot, billed while warm, no 3-way merge)

```python
from e2b_code_interpreter import Sandbox

sbx = Sandbox(api_key=os.environ["E2B_API_KEY"])
res = sbx.commands.run("pytest -q")
sbx.kill()
```

### After (ChronoVM — 2.75 ms live 4-vCPU SMP fork, live scaling, $0/hr sleep, 50 ms 3-way merge)

```python
import os
from chronovm import ChronoVM

cvm = ChronoVM(api_key=os.environ["CHRONOVM_API_KEY"])
sbx = cvm.create_sandbox(template="smp-4vcpu")  # 2.75 ms live 4-vCPU / 8 GiB fork
try:
    res = sbx.exec("pytest -q")
    # Shrink live with zero reboot while waiting on LLM tokens
    sbx.scale(vcpus=1, mem_mib=2048)
    sbx.sleep()  # $0.00/hr idle freeze (~2 ms wake)
finally:
    sbx.stop()
```

**Why teams move from E2B:** E2B Pro charges `$150/mo` base + `$0.0504/vCPU-hr` (`$0.2016/hr` for 4 vCPU) with no 3-way Merkle merge and no zero-reboot RAM scaling. ChronoVM Pro is `$149/mo` **including `$150/mo` compute credit** at `$0.015/active 4-vCPU-hr` — saving **63–91%** on parallel agent swarms.

---

## 3. Migrating from Daytona (`daytona-sdk`)

### Before (Daytona — Sysbox container default, ~90–200 ms start, no RAM fork)

```python
from daytona import Daytona

daytona = Daytona()
sandbox = daytona.create()
out = sandbox.process.exec("cargo test")
daytona.remove(sandbox)
```

### After (ChronoVM — Hardware KVM EPT + Split-TCB, 2.75 ms SMP fork + 50 ms 3-way swarm merge)

```python
import os
from chronovm import ChronoVM

cvm = ChronoVM(api_key=os.environ["CHRONOVM_API_KEY"])
base = cvm.create_sandbox(template="smp-4vcpu")
try:
    # Fan out 2 parallel workers & 3-way merge changes in ~50 ms (9 µs host Merkle diff)
    merged = cvm.swarm_run(
        base_vm=base.vm_id,
        mode="merge",
        auto_commit=True,
        tasks=[
            {"name": "impl", "cmd": "cargo test --lib"},
            {"name": "clippy", "cmd": "cargo clippy -- -D warnings"},
        ],
    )
finally:
    base.stop()
```

**Why teams move from Daytona:** ChronoVM isolates every tenant in hardware KVM EPT + `user_ns` + `mount_ns` + `pid_ns` + `Seccomp:2` with AnTT-proved `O_NOFOLLOW` host filesystem confinement (eliminating SyncJack-class host-daemon symlink escapes), and adds native 3-way Merkle merge.

---

## 4. Migrating from Modal (`modal.Sandbox`)

### Before (Modal — ~300–1,000 ms gVisor container boot, `$250/mo` Team + `$0.071+/vCPU-hr`)

```python
import modal

app = modal.App.lookup("agent-runner", create_if_missing=True)
sb = modal.Sandbox.create("pytest", "-q", app=app)
sb.wait()
```

### After (ChronoVM — full Linux 6.12 KVM + Tier 0 Wasm + Blackwell GPU teleport)

```python
import os
from chronovm import ChronoVM

cvm = ChronoVM(api_key=os.environ["CHRONOVM_API_KEY"])
# Route tiny validation/math tool calls to Tier 0 Wasm (<0.5 ms, $0.50/1M calls)
# and full repo/build tasks to 2.75 ms 4-vCPU / 8 GiB live KVM forks!
sbx = cvm.create_sandbox(template="smp-4vcpu")
try:
    sbx.exec("pytest -n 4 -q")
finally:
    sbx.stop()
```

---

## 5. Migrating from Agent37 (TypeScript / Node 22)

```ts
import { ChronoVMClient } from "chronovm";

const cvm = new ChronoVMClient({
  edgeBaseUrl: "https://chronovm.com",
  apiKey: process.env.CHRONOVM_API_KEY,
});

// 2.75 ms live 4-vCPU / 8 GiB SMP fork (vs ~30,000 ms 3-way disk reboot on Agent37)
const base = await cvm.edge.sandbox(undefined, { template: "smp-4vcpu" });
const merged = await cvm.edge.swarmRun({
  mode: "merge",
  tasks: [
    { name: "feature", cmd: "npm test" },
    { name: "lint", cmd: "npm run lint" },
  ],
});
await cvm.edge.scale(base.vmId, { vcpus: 1, memMib: 2048 });
await cvm.edge.sleep(base.vmId); // $0/hr freeze
```

**ChronoVM vs Agent37:** **2.75 ms** live RAM+disk fork vs ~30,000 ms reboot, **97,890.7 MB/s** vs 31,055 MB/s STREAM Triad (AWS `us-east-1`), hardware KVM vs shared gVisor, `$0.015/hr` vs `$0.0301/hr` + `$0.10/GB` disk fees.

---

## 6. Side-by-Side Migration Checklist

1. **Test in 30 seconds (zero signup):** Run the live playground at [chronovm.com/#playground](https://chronovm.com/#playground), call `POST https://chronovm.com/edge/v1/agent/trial` (or MCP tool `mint_agent_trial_key`), or connect `claude mcp add --transport http chronovm https://chronovm.com/mcp`.
2. **Estimate your exact savings:** Use the interactive Swarm Cost Calculator at [chronovm.com/?view=calculator](https://chronovm.com/?view=calculator).
3. **Launch Builder (`$29/mo` — `$30/mo` included credit, 8 VMs):** [chronovm.com/builder?utm_source=docs_migrate](https://chronovm.com/builder?utm_source=docs_migrate) · **Launch Pro (`$149/mo` — `$150/mo` included credit, 32 VMs):** [chronovm.com/pro?utm_source=docs_migrate](https://chronovm.com/pro?utm_source=docs_migrate) · **Free Start (1-click GitHub OAuth):** [chronovm.com/studio](https://chronovm.com/studio?tab=billing&mode=register&utm_source=docs_migrate)
4. **Verify our security posture before procurement:** [Security Whitepaper & 159/159 Fuzz Report](/docs/security) · [Open-Proof Ledger (AnTT)](/docs/proofs).

**Public Third-Party Proof (Microsoft GitHub-Hosted):** [Run #53042286215](https://github.com/apenugon/chronovm/actions/runs/53042286215) & [Run #52901973839](https://github.com/apenugon/chronovm/actions/runs/52901973839) — 12.47 ms median single sandbox TTI (5/5 PASS), 29.98 ms 10x concurrent burst TTI (10/10 PASS), 7.44 ms Merkle CoW checkpoint + 11.45 ms live CoW fork, 32-vCPU SMP burst in 42.59 ms, 7/7 conformance PASS.

**Founding Swarm Partners Program:** Builders, researchers, and creators running parallel agent swarms can request **$500 free Pro credits** at [chronovm.com/partners?utm_source=docs_migrate](https://chronovm.com/partners?utm_source=docs_migrate).
