# Prime Intellect `verifiers` v1 × ChronoVM RLVR CoW-Branching Swarm

Run parallel RLVR / GRPO trajectories in [`PrimeIntellect-ai/verifiers`](https://github.com/PrimeIntellect-ai/verifiers) v1 on bare-metal AMD Zen 5 Linux 6.12 KVM microVMs using ChronoVM's native `CustomRuntimeConfig` backend (`chronovm.adapters.prime_verifiers.ChronoVMBackend`) with **`SUPPORTS_MEMORY_SNAPSHOTS = True`**.

## Zero-Upstream Setup (TOML Config)

```bash
pip install "chronovm>=0.4.9" verifiers
export CHRONOVM_API_KEY="cvm_..."   # Free $5 starter key: https://chronovm.com/studio?tab=billing&mode=register
```

```toml
[env.agent.runtime]
type = "custom"
import_path = "chronovm.adapters.prime_verifiers.ChronoVMBackend"
region = "us-east-1"
vcpus = 4
memory_mb = 4096
```

## Official `verifiers` Runtime Contract Suite (`22/22` PASS)

Verified against `PrimeIntellect-ai/verifiers`'s full 22-test runtime contract suite (`tests/unit/test_runtimes.py`) over public HTTPS (`https://chronovm.com`):

```bash
CHRONOVM_API_KEY="cvm_..." pytest tests/unit/test_runtimes.py \
  --runtime '{"type": "custom", "import_path": "chronovm.adapters.prime_verifiers.ChronoVMBackend", "region": "us-east-1"}' -v
# => 22 passed in 7.77s
```

Passes every applicable contract check including separate `stdout`/`stderr` + closed stdin (`test_run`), interactive stdin/stdout/stderr/kill process handles (`test_exec`), detached background services (`test_run_background`), binary file round-trip & workdir placement (`test_files`), live `python:3.12-alpine` OCI image boot (`test_task_images`), and concurrent background starts.

## Runnable 10× Parallel CoW-Fork Rollout Demo

```bash
CHRONOVM_API_KEY="cvm_..." python3 examples/prime-verifiers-rlvr/rlvr_verifiers.py
```

Verified live end-to-end against `PrimeIntellect-ai/verifiers` v1 (`0.5.3.dev21`) over public HTTPS (`https://chronovm.com`):
- **Backend resolution:** `CustomRuntimeConfig` → `ChronoVMBackend` (`SUPPORTS_MEMORY_SNAPSHOTS = True`, `SUPPORTS_TASK_IMAGES = True`, `SUPPORTS_STOP_CONFIRMATION = True`)
- **Parent microVM boot:** `117.6 ms` (full public HTTPS RTT)
- **Live full-state Merkle CoW `snapshot()`:** `71.1 ms`
- **Live CoW fork (`restore_config` → `provision_backend`):** `75.6 ms` min (`10/10` isolated parallel 32-vCPU KVM rollouts + `verify_stopped()` PASS in `5.02 s` total wall time)
