# Agent Swarm: 2 ms Live Fork + 50 ms 3-Way Merkle Merge + Live Zero-Reboot Scaling

This runnable example shows why coding-agent swarms run on ChronoVM instead of container/Firecracker sandboxes:

1. Fork a **4-vCPU / 8 GiB Linux 6.12** base environment in **`2.75 ms`** (`95%` shared Merkle RAM).
2. Fan out **parallel agents** with **revocable per-worker LLM spend caps** (`cvm_wrk_*`, hard HTTP `402`).
3. **3-way Merkle merge** disjoint file edits across agents in **`~50 ms`** (`9 us` host diff, zero `git merge`).
4. **Live scale** CPU (`4 -> 1 -> 4`) and RAM (`8 GiB -> 2 GiB -> 8 GiB` via `virtio-balloon` `MADV_DONTNEED`) with zero reboot.
5. **Auto-sleep** at **`$0.00/hr`** between LLM turns.

```bash
export CHRONOVM_API_KEY="your-key-from-chronovm.com/studio"
python3 swarm_merge.py
```

Start free with `$5` credit (no card) via 1-click GitHub OAuth at https://chronovm.com/studio?tab=billing&mode=register, scale to 8 concurrent VMs on **Builder (`$29/mo` with `$30` credit)** at https://chronovm.com/builder, or unlock 32 concurrent sandboxes, **up to 32 vCPU / 64 GiB live SMP** on bare-metal AMD Zen 5, and Blackwell GPU teleport on **Pro (`$149/mo` with `$150` credit)** at https://chronovm.com/pro.
