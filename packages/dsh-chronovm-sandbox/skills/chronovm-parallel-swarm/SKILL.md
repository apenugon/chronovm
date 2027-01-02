---
name: chronovm-parallel-swarm
description: Fan out N isolated evaluation, test, or code-fix branches in parallel on bare-metal AMD Zen 5 Linux microVMs — checkpoint the prepared environment once, CoW-fork N sandbox children (~11 ms each), run branches concurrently, and guarantee teardown of every forked sandbox.
---

# ChronoVM Parallel Swarm

Use this skill for **any workload that can be split into independent
branches**: parallel test suites, eval grids, candidate patches, A/B research
sweeps, or browser task swarms. ChronoVM's live Merkle CoW forks (~11.45 ms)
make checkpoint-once / fork-N the cheapest way to parallelize on bare-metal
AMD EPYC 9R45 (Zen 5) Linux 6.12 microVMs.

## Workflow

### 1. Prepare once

Boot **one** sandbox (see the `chronovm-microvm-sandbox` skill for auth and
boot details), install all shared dependencies, and warm everything the
branches need.

### 2. Checkpoint once

Call `vm_checkpoint` on the prepared sandbox. This single snapshot becomes the
parent for every fork — install cost is paid exactly once per session.

### 3. Fork N children

Call `vm_fork` N times from that checkpoint, once per branch. Forks are
copy-on-write: N=16 children start in well under a second total and share the
parent's pages until written. Size each child to the branch's real needs;
Pro/Founding tiers allow up to 32-vCPU burst children.

### 4. Run branches in parallel

Dispatch each branch's work via `vm_exec` concurrently (one in-flight exec per
child is fine; the MCP server and the host both multiplex). Collect results by
reading branch output files back out of each child rather than merging stdout
streams.

### 5. Merge results

Merge clean file diffs / result artifacts back to the orchestrator (~50 ms 3-way
merge). Keep merge logic deterministic: each branch writes to its own output
path so merges never conflict.

### 6. GUARANTEED teardown

**Track every forked child ID in a list as you create it, and stop every one
of them** with `vm_stop` in a finally-style cleanup step — including branches
that crashed, timed out, or were abandoned. Do not stop the parent checkpoint
if you plan more forks from it in this session; do stop it (or `vm_sleep` it)
at the very end. A leaked child burns per-second billing and a concurrency
slot indefinitely.

## Sizing guidance

| Swarm size | Recommendation |
| --- | --- |
| 2–8 branches | Trial key or Free plan; 2 vCPU children |
| 9–32 branches | Builder ($29/mo, 8 concurrent) or Pro (32 concurrent, 32-vCPU burst) |
| CI/eval grids | Checkpoint in CI, fork per test case, stop per test case |

## Failure handling

- If a fork fails to boot, retry from the same checkpoint once, then mark the
  branch failed and move on — never block the swarm on one child.
- If a branch hangs, `vm_exec` with a per-branch timeout, then `vm_stop` that
  child specifically; the rest of the swarm is unaffected.
- If the MCP connection drops, the plugin's reconnect policy retries
  automatically (5 attempts, backoff 1s → 15s); query live sandbox state
  before re-forking so you do not double-spend concurrency slots.