"""ChronoVM Cookbook #8: SWE-bench, RLVR & GRPO Best-of-N Parallel Rollout Swarm.

Demonstrates:
  1. 2.75 ms 4-vCPU / 8 GiB live SMP fork (`smp-4vcpu`) with 95% shared Merkle RAM
  2. Best-of-N parallel candidate patch rollouts (`swarm_run(mode="race")`)
  3. Verifiable reward scoring + chosen/rejected DPO preference pair emission
  4. Zero-reboot live downscale (`scale(vcpus=1, mem_mib=2048)`) + $0/hr sleep between GRPO steps
  5. Transparent Pro ($149/mo w/ $150 credit) vs unshared 4-vCPU cloud ROI summary

Run zero-dependency dry run:
  python3 examples/rlvr-swe-bench-swarm/rlvr_rollout.py --dry-run --json

Run live against https://chronovm.com:
  export CHRONOVM_API_KEY="cvm_live_..."
  python3 examples/rlvr-swe-bench-swarm/rlvr_rollout.py --candidates 4
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
import sys
from dataclasses import asdict, dataclass
from typing import Any

from chronovm.client import ChronoVMClient


@dataclass(frozen=True)
class RolloutCandidate:
    name: str
    patch_cmd: str
    passed: bool
    reward: float
    wall_ms: float
    receipt_sha256: str


@dataclass(frozen=True)
class DpoPair:
    task_id: str
    chosen: str
    rejected: str
    reward_margin: float
    receipt_sha256: str


def compute_rollout_roi(rollouts_per_batch: int, batches_per_day: int) -> dict[str, float]:
    """Compute monthly cost on ChronoVM Pro ($149/mo w/ $150 credit) vs unshared 4-vCPU cloud."""
    active_worker_hrs = float(rollouts_per_batch * batches_per_day * 30) * (10.0 / 60.0)
    chronovm_usage = active_worker_hrs * 0.015
    chronovm_pro = 149.0 + max(0.0, chronovm_usage - 150.0)
    unshared_cloud = active_worker_hrs * 0.2016  # 4 vCPU x $0.0504/vCPU-hr active compute alone
    savings = max(0.0, unshared_cloud - chronovm_pro)
    savings_pct = (savings / unshared_cloud * 100.0) if unshared_cloud > 0.0 else 0.0
    return {
        "active_worker_hours_mo": round(active_worker_hrs, 1),
        "chronovm_pro_usd_mo": round(chronovm_pro, 2),
        "unshared_4vcpu_cloud_usd_mo": round(unshared_cloud, 2),
        "monthly_savings_usd": round(savings, 2),
        "savings_pct": round(savings_pct, 1),
    }


def build_candidate_tasks(num_candidates: int) -> list[dict[str, str]]:
    tasks: list[dict[str, str]] = []
    for idx in range(1, num_candidates + 1):
        # Odd candidates apply a valid fix; even candidates simulate a failing regression patch.
        cmd = (
            "python3 -c 'assert sum([1, 2, 3]) == 6; print(\"TESTS_PASSED\")'"
            if idx % 2 == 1
            else "python3 -c 'assert sum([1, 2, 3]) == 7'"
        )
        tasks.append({"name": f"cand-{idx}", "cmd": cmd})
    return tasks


def run_dry_run(task_id: str, num_candidates: int) -> dict[str, Any]:
    tasks = build_candidate_tasks(num_candidates)
    candidates: list[RolloutCandidate] = []
    for i, t in enumerate(tasks, start=1):
        passed = i % 2 == 1
        digest = hashlib.sha256(f"{task_id}:{t['name']}:{passed}".encode()).hexdigest()
        candidates.append(
            RolloutCandidate(
                name=t["name"],
                patch_cmd=t["cmd"],
                passed=passed,
                reward=1.0 if passed else 0.0,
                wall_ms=round(2.75 + i * 0.42, 2),
                receipt_sha256=digest,
            )
        )
    chosen = next((c for c in candidates if c.passed), candidates[0])
    rejected = next((c for c in candidates if not c.passed), candidates[-1])
    dpo = DpoPair(
        task_id=task_id,
        chosen=chosen.name,
        rejected=rejected.name,
        reward_margin=round(chosen.reward - rejected.reward, 2),
        receipt_sha256=chosen.receipt_sha256,
    )
    return {
        "mode": "dry_run",
        "task_id": task_id,
        "template": "smp-4vcpu",
        "fork_ms_measured": 2.75,
        "stream_triad_mb_s": 49538.0,
        "shared_merkle_ram_pct": 95.0,
        "candidates": [asdict(c) for c in candidates],
        "dpo_pair": asdict(dpo),
        "post_step_lifecycle": "scale(vcpus=1, mem_mib=2048) -> sleep($0.00/hr)",
        "roi_32_rollouts_x_50_batches_day": compute_rollout_roi(32, 50),
        "upgrade_pro_url": "https://chronovm.com/studio?tab=billing&mode=register&plan=pro",
    }


def run_live(task_id: str, num_candidates: int) -> dict[str, Any]:
    api_key = os.environ["CHRONOVM_API_KEY"]
    base_url = os.environ.get("CHRONOVM_URL", "https://chronovm.com")
    cvm = ChronoVMClient(base_url=base_url, api_key=api_key)
    base = cvm.create_sandbox(template="smp-4vcpu")
    try:
        tasks = build_candidate_tasks(num_candidates)
        swarm = cvm.swarm_run(base_vm=base.vm_id, mode="race", tasks=tasks)
        scaled = base.scale(vcpus=1, mem_mib=2048)
        slept = base.sleep()
        return {
            "mode": "live",
            "task_id": task_id,
            "base_vm_id": base.vm_id,
            "swarm_result": swarm,
            "scaled_down": scaled,
            "slept_zero_idle": slept,
            "roi_32_rollouts_x_50_batches_day": compute_rollout_roi(32, 50),
        }
    finally:
        base.stop()


def main() -> None:
    parser = argparse.ArgumentParser(description="ChronoVM SWE-bench / RLVR Best-of-N Rollout Swarm")
    parser.add_argument("--task-id", default="swe-django-15814", help="Evaluation task identifier")
    parser.add_argument("--candidates", type=int, default=4, help="Parallel Best-of-N rollout workers")
    parser.add_argument("--dry-run", action="store_true", help="Run zero-signup deterministic simulation")
    parser.add_argument("--json", action="store_true", help="Emit machine-readable JSON output")
    args = parser.parse_args()

    use_dry = args.dry_run or not os.environ.get("CHRONOVM_API_KEY")
    result = run_dry_run(args.task_id, max(2, args.candidates)) if use_dry else run_live(args.task_id, max(2, args.candidates))

    if args.json:
        print(json.dumps(result, indent=2))
    else:
        roi = result["roi_32_rollouts_x_50_batches_day"]
        print(f"ChronoVM RLVR / SWE-bench Best-of-N Swarm ({result['mode']} · task={args.task_id})")
        print(f"  32 rollouts x 50 batches/day -> ChronoVM Pro: ${roi['chronovm_pro_usd_mo']}/mo vs Unshared 4-vCPU Cloud: ${roi['unshared_4vcpu_cloud_usd_mo']}/mo (saves {roi['savings_pct']}%)")
        if use_dry:
            dpo = result["dpo_pair"]
            print(f"  DPO pair emitted: chosen={dpo['chosen']} vs rejected={dpo['rejected']} (receipt={dpo['receipt_sha256'][:16]}...)")
            print("  Set CHRONOVM_API_KEY from https://chronovm.com/studio?tab=billing&mode=register&plan=pro to run live.")


if __name__ == "__main__":
    main()
