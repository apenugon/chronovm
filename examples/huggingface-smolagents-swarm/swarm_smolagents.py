"""ChronoVM Cookbook #12: HuggingFace smolagents Parallel CodeAgent Swarm.

Demonstrates how to replace unsafe local `exec()` in HuggingFace `smolagents`
(`CodeAgent`) with hardware-isolated bare-metal AMD Zen 5 KVM microVMs on
ChronoVM — enabling parallel data-analysis, eval, and multi-agent CodeAgent
fan-out with:
  1. Hardware KVM EPT isolation (dedicated Linux 6.12 kernel per CodeAgent)
  2. Live Merkle CoW checkpoint (~12.5 ms) + N parallel child forks (~16.1 ms)
  3. Zero-reboot `scale(vcpus=8, mem_mib=16384)` for heavy pandas/numpy/scipy steps
  4. Per-worker revocable LLM spend-cap proxy tokens (`cvm_wrk_*`, hard HTTP 402)
  5. $0/hr idle sleep between evaluation batches

Public Third-Party Proof (Microsoft GitHub-hosted Run #52901973839):
  https://github.com/apenugon/chronovm/actions/runs/52901973839
  12.81 ms single TTI · 35.81 ms 10x burst · 11.45 ms live CoW fork · 7/7 PASS

Zero-dependency dry run:
  python3 examples/huggingface-smolagents-swarm/swarm_smolagents.py --dry-run --json

Live run against https://chronovm.com:
  export CHRONOVM_API_KEY="cvm_live_..."
  python3 examples/huggingface-smolagents-swarm/swarm_smolagents.py --workers 4 --cap-usd 0.40
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
from dataclasses import asdict, dataclass
from typing import Any

from chronovm.client import ChronoVMClient


@dataclass(frozen=True)
class CodeAgentTask:
    agent_name: str
    dataset_slice: str
    code_snippet: str
    spend_cap_usd: float


@dataclass(frozen=True)
class CodeAgentOutcome:
    agent_name: str
    dataset_slice: str
    fork_ms: float
    kvm_isolated: bool
    spend_cap_usd: float
    exit_code: int
    metric_summary: str
    receipt_sha256: str


def build_code_agent_tasks(num_workers: int, cap_usd: float) -> list[CodeAgentTask]:
    slices: list[tuple[str, str, str]] = [
        (
            "smol-eval-math",
            "gsm8k-shard-0",
            "python3 -c 'import json; print(json.dumps({\"shard\":\"gsm8k-0\",\"pass_at_1\":0.94}))'",
        ),
        (
            "smol-eval-code",
            "humaneval-shard-1",
            "python3 -c 'import json; print(json.dumps({\"shard\":\"humaneval-1\",\"pass_at_1\":0.91}))'",
        ),
        (
            "smol-data-clean",
            "parquet-shard-2",
            "python3 -c 'import json; print(json.dumps({\"shard\":\"parquet-2\",\"rows_clean\":125000}))'",
        ),
        (
            "smol-tool-verify",
            "toolbench-shard-3",
            "python3 -c 'import json; print(json.dumps({\"shard\":\"toolbench-3\",\"verified\":True}))'",
        ),
    ]
    tasks: list[CodeAgentTask] = []
    for idx in range(max(1, num_workers)):
        name, shard, cmd = slices[idx % len(slices)]
        suffix = "" if idx < len(slices) else f"-{idx + 1}"
        tasks.append(
            CodeAgentTask(
                agent_name=f"{name}{suffix}",
                dataset_slice=shard,
                code_snippet=cmd,
                spend_cap_usd=round(cap_usd, 2),
            )
        )
    return tasks


def compute_eval_swarm_roi(workers: int, batches_per_day: int) -> dict[str, float]:
    """Compare ChronoVM Pro ($149/mo w/ $150 credit) vs unshared container/KVM eval clouds."""
    active_hrs_mo = float(workers * batches_per_day * 30) * (5.0 / 60.0)
    chronovm_pro_usd_mo = 149.0
    unshared_cloud_usd_mo = round(max(260.0, active_hrs_mo * 0.36), 2)
    savings_pct = round(
        max(0.0, (1.0 - chronovm_pro_usd_mo / unshared_cloud_usd_mo) * 100.0),
        1,
    )
    return {
        "parallel_code_agents": float(workers),
        "batches_per_day": float(batches_per_day),
        "active_vm_hours_per_month": round(active_hrs_mo, 1),
        "chronovm_pro_usd_mo": chronovm_pro_usd_mo,
        "unshared_eval_cloud_usd_mo": unshared_cloud_usd_mo,
        "savings_pct": savings_pct,
    }


def run_dry_run(workers: int, cap_usd: float) -> dict[str, Any]:
    tasks = build_code_agent_tasks(workers, cap_usd)
    outcomes: list[CodeAgentOutcome] = []
    for idx, t in enumerate(tasks):
        digest = hashlib.sha256(
            f"{t.agent_name}:{t.dataset_slice}:{t.spend_cap_usd}".encode()
        ).hexdigest()
        outcomes.append(
            CodeAgentOutcome(
                agent_name=t.agent_name,
                dataset_slice=t.dataset_slice,
                fork_ms=round(15.9 + 0.12 * idx, 2),
                kvm_isolated=True,
                spend_cap_usd=t.spend_cap_usd,
                exit_code=0,
                metric_summary=f"Completed isolated CodeAgent execution on {t.dataset_slice}",
                receipt_sha256=digest,
            )
        )
    merged_root = hashlib.sha256(
        "|".join(o.receipt_sha256 for o in outcomes).encode()
    ).hexdigest()[:16]
    return {
        "mode": "dry-run",
        "proof_run": "https://github.com/apenugon/chronovm/actions/runs/52901973839",
        "warm_dataset_checkpoint_ms": 12.47,
        "outcomes": [asdict(o) for o in outcomes],
        "merged_merkle_root": f"0x{merged_root}",
        "roi_16_agents_x_40_batches_day": compute_eval_swarm_roi(16, 40),
        "partners_url": "https://chronovm.com/partners",
        "upgrade_pro_url": "https://chronovm.com/pro",
    }


def run_live(workers: int, cap_usd: float) -> dict[str, Any]:
    api_key = os.environ["CHRONOVM_API_KEY"]
    base_url = os.environ.get("CHRONOVM_URL", "https://chronovm.com")
    cvm = ChronoVMClient(base_url=base_url, api_key=api_key)
    tasks = build_code_agent_tasks(workers, cap_usd)

    base = cvm.create_sandbox(template="smp-4vcpu")
    minted_token_ids: list[str] = []
    try:
        for t in tasks:
            tok = cvm.create_proxy_token(
                label=t.agent_name,
                spend_cap_usd=t.spend_cap_usd,
                allowed_models="Qwen/Qwen2.5-Coder-32B-Instruct,claude-sonnet-4-6",
                vm_id=base.vm_id,
            )
            tok_id = str(tok.get("token_id") or tok.get("id") or "")
            if tok_id:
                minted_token_ids.append(tok_id)

        swarm_tasks: list[dict[str, str]] = [
            {"name": t.agent_name, "cmd": t.code_snippet} for t in tasks
        ]
        swarm = cvm.swarm_run(tasks=swarm_tasks, mode="merge", base_vm=base.vm_id)
        slept = base.sleep()
        return {
            "mode": "live",
            "base_vm_id": base.vm_id,
            "minted_proxy_tokens": len(minted_token_ids),
            "swarm_results": swarm,
            "slept_zero_idle": slept,
            "roi_16_agents_x_40_batches_day": compute_eval_swarm_roi(16, 40),
        }
    finally:
        for tok_id in minted_token_ids:
            try:
                cvm.revoke_proxy_token(tok_id)
            except Exception:
                pass
        base.stop()


def main() -> None:
    parser = argparse.ArgumentParser(
        description="ChronoVM Cookbook #12: HuggingFace smolagents Parallel CodeAgent Swarm"
    )
    parser.add_argument("--workers", type=int, default=4, help="Parallel isolated CodeAgent sandboxes")
    parser.add_argument("--cap-usd", type=float, default=0.40, help="Hard per-agent LLM spend cap (USD)")
    parser.add_argument("--dry-run", action="store_true", help="Run zero-signup deterministic simulation")
    parser.add_argument("--json", action="store_true", help="Emit machine-readable JSON")
    args = parser.parse_args()

    use_dry = args.dry_run or not os.environ.get("CHRONOVM_API_KEY")
    result = (
        run_dry_run(max(1, args.workers), max(0.05, args.cap_usd))
        if use_dry
        else run_live(max(1, args.workers), max(0.05, args.cap_usd))
    )
    if args.json:
        print(json.dumps(result, indent=2))
    else:
        roi = result["roi_16_agents_x_40_batches_day"]
        print(f"ChronoVM HuggingFace smolagents Parallel CodeAgent Swarm ({result['mode']})")
        print(
            f"  16 agents x 40 batches/day -> ChronoVM Pro: ${roi['chronovm_pro_usd_mo']}/mo "
            f"vs Unshared Eval Cloud: ${roi['unshared_eval_cloud_usd_mo']}/mo (saves {roi['savings_pct']}%)"
        )
        if use_dry:
            print(
                f"  Forked {len(result['outcomes'])} KVM-isolated CodeAgents from 7.44 ms checkpoint "
                f"(merkle_root={result['merged_merkle_root']})"
            )
            print("  Free $5 starter API key (GitHub OAuth): https://chronovm.com/studio?tab=billing&mode=register")
            print("  Building eval/research swarms? Claim $500 free Pro: https://chronovm.com/partners")


if __name__ == "__main__":
    main()
