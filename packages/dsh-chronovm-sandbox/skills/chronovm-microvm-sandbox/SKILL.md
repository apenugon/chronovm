---
name: chronovm-microvm-sandbox
description: Run untrusted code, tests, or browser flows in an isolated bare-metal Linux 6.12 KVM microVM via the ChronoVM Streamable HTTP MCP server. Covers zero-signup trial provisioning (mint_agent_trial_key), vm_fork/vm_exec execution, vm_checkpoint snapshots, vm_sleep/vm_wake idle parking, and mandatory vm_stop teardown with secret hygiene.
---

# ChronoVM MicroVM Sandbox

Use this skill whenever you need a **hardware-isolated Linux microVM** to run
untrusted code, tests, or a browser flow. ChronoVM provisions real KVM
microVMs on bare-metal AMD EPYC 9R45 (Zen 5) hosts over the Streamable HTTP
MCP endpoint `https://chronovm.com/mcp` (registered in this bundle as the
`chronovm` MCP server).

## 1. Authenticate (or start zero-signup)

- If `CHRONOVM_API_KEY` is set in the environment, the plugin attaches it as a
  `Bearer` header automatically — skip to step 2.
- Otherwise call the zero-auth MCP tool **`mint_agent_trial_key`** first. It
  returns a live 24h `cvm_trk_*` key with `$0.25` credit (~30+ real microVM
  runs, 1 concurrent 2-vCPU / 2-GiB VM, one mint per IP per 24h). Store it for
  the session; do not mint twice.

## 2. Boot or fork the sandbox

- **Fresh sandbox:** call `vm_fork` from a base checkpoint, or create one with
  `POST /edge/v1/sandboxes` semantics exposed via the MCP tools. Choose the
  smallest spec that fits the workload (2 vCPU / 2 GiB is enough for most
  evals).
- **From a prepared image:** fork the base VM once, install dependencies, and
  capture a checkpoint (step 3) so repeated runs boot in ~2 ms instead of
  re-installing.

## 3. Checkpoint after setup

Call **`vm_checkpoint`** immediately after the environment is ready (packages
installed, repo cloned, servers warm). Checkpoints are live Merkle CoW
snapshots (~7 ms) — the single most important step for fast repeat runs.

## 4. Execute with `vm_exec`

Run commands in the sandbox via `vm_exec` with an explicit timeout. Keep
tool-call payloads small; write large files into the sandbox rather than
piping them through repeated exec calls.

## 5. Park idle sandboxes

If you must pause work (human approval, waiting on an external event), call
**`vm_sleep`** — the VM freezes and bills **$0/hr**. Resume later with
**`vm_wake`** (state fully preserved). Prefer sleep over stop when the sandbox
may still be needed.

## 6. MANDATORY teardown — `vm_stop`

**Every sandbox you create or fork must end with `vm_stop`.** Keep a running
list of sandbox IDs for the session and tear down each one when the task
finishes, even on the failure path. Orphaned VMs burn credit and concurrency
slots. If a sandbox was forked, stop the fork; the parent checkpoint is not
billed.

## Secret hygiene

- Never echo `CHRONOVM_API_KEY` or any task secret into `vm_exec` command
  strings that get logged; export them inside the sandbox or write them to a
  file there.
- Do not bake secrets into checkpoints — a checkpoint snapshot persists
  whatever was in memory and on disk at capture time. Checkpoint only after
  installing dependencies, then inject secrets per-run.
- Trial keys (`cvm_trk_*`) are scoped to 24h and one IP; treat them like
  short-lived credentials, not long-term secrets.

## Quick reference

| MCP tool | Purpose | Cost note |
| --- | --- | --- |
| `mint_agent_trial_key` | Zero-signup 24h trial key | Free, $0.25 credit |
| `vm_fork` | Boot/fork a microVM | Per-second billing while awake |
| `vm_exec` | Run a command in the VM | Included in VM billing |
| `vm_checkpoint` | Merkle CoW snapshot | ~7 ms, charged once |
| `vm_sleep` / `vm_wake` | Freeze/resume | $0/hr while asleep |
| `vm_stop` | **Terminate (mandatory cleanup)** | Ends billing |