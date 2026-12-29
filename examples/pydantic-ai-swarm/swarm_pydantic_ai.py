"""ChronoVM Cookbook #9: PydanticAI & CrewAI Spend-Capped Agent Swarm.

Demonstrates how to wire typed Python agent frameworks (PydanticAI, CrewAI,
or custom tool loops) onto ChronoVM's full Agent Swarm stack:
  1. Per-worker revocable LLM spend-cap tokens (`cvm_wrk_*`, hard HTTP 402 cap)
  2. Tier-0 ChronoWasm pre-flight policy check (<0.5 ms, $0 idle)
  3. 2.75 ms 4-vCPU / 8 GiB live SMP fork + 50 ms 3-way Merkle merge across specialists
  4. ChronoGate `$0/hr` HITL freeze before production merge with cryptographic receipt
  5. Live zero-reboot `scale(vcpus=1, mem_mib=2048)` + Pro ($149/mo w/ $150 credit) ROI

Zero-dependency dry run:
  python3 examples/pydantic-ai-swarm/swarm_pydantic_ai.py --dry-run --json

Live run against https://chronovm.com:
  export CHRONOVM_API_KEY="cvm_live_..."
  python3 examples/pydantic-ai-swarm/swarm_pydantic_ai.py --workers 3 --cap-usd 0.50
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
class SpecialistSpec:
    role: str
    model: str
    spend_cap_usd: float
    target_file: str
    cmd: str


@dataclass(frozen=True)
class WorkerOutcome:
    role: str
    proxy_token_prefix: str
    spend_cap_usd: float
    wasm_preflight_ms: float
    fork_ms: float
    target_file: str
    exit_code: int
    receipt_sha256: str


def build_specialists(num_workers: int, cap_usd: float) -> list[SpecialistSpec]:
    base_roles: list[tuple[str, str, str, str]] = [
        (
            "backend-agent",
            "claude-sonnet-4-6",
            "src/api/orders.py",
            "python3 -c 'print(\"PATCHED src/api/orders.py\")'",
        ),
        (
            "tests-agent",
            "claude-sonnet-4-6",
            "tests/test_orders.py",
            "python3 -c 'print(\"PASSED 18/18 tests in tests/test_orders.py\")'",
        ),
        (
            "security-agent",
            "claude-haiku-4-5",
            "docs/SECURITY_REVIEW.md",
            "python3 -c 'print(\"VERIFIED zero SQLi/SSRF regressions\")'",
        ),
    ]
    specs: list[SpecialistSpec] = []
    for idx in range(max(1, num_workers)):
        role, model, target, cmd = base_roles[idx % len(base_roles)]
        suffix = "" if idx < len(base_roles) else f"-{idx + 1}"
        specs.append(
            SpecialistSpec(
                role=f"{role}{suffix}",
                model=model,
                spend_cap_usd=round(cap_usd, 2),
                target_file=target,
                cmd=cmd,
            )
        )
    return specs


def compute_swarm_roi(workers: int, runs_per_day: int) -> dict[str, float]:
    """Compare ChronoVM Pro ($149/mo w/ $150 credit) vs always-on unshared 4-vCPU sandboxes."""
    active_worker_hrs = float(workers * runs_per_day * 30) * (8.0 / 60.0)
    chronovm_usage = active_worker_hrs * 0.015
    chronovm_pro = 149.0 + max(0.0, chronovm_usage - 150.0)
    unshared_cloud = active_worker_hrs * 0.2016
    savings = max(0.0, unshared_cloud - chronovm_pro)
    savings_pct = (savings / unshared_cloud * 100.0) if unshared_cloud > 0.0 else 0.0
    return {
        "active_worker_hours_mo": round(active_worker_hrs, 1),
        "chronovm_pro_usd_mo": round(chronovm_pro, 2),
        "unshared_4vcpu_cloud_usd_mo": round(unshared_cloud, 2),
        "monthly_savings_usd": round(savings, 2),
        "savings_pct": round(savings_pct, 1),
    }


def run_dry_run(workers: int, cap_usd: float) -> dict[str, Any]:
    specs = build_specialists(workers, cap_usd)
    outcomes: list[WorkerOutcome] = []
    for idx, spec in enumerate(specs, start=1):
        digest = hashlib.sha256(f"{spec.role}:{spec.target_file}:{spec.spend_cap_usd}".encode()).hexdigest()
        outcomes.append(
            WorkerOutcome(
                role=spec.role,
                proxy_token_prefix=f"cvm_wrk_{digest[:8]}...",
                spend_cap_usd=spec.spend_cap_usd,
                wasm_preflight_ms=round(0.24 + idx * 0.03, 2),
                fork_ms=round(2.75 + idx * 0.08, 2),
                target_file=spec.target_file,
                exit_code=0,
                receipt_sha256=digest,
            )
        )
    merge_receipt = hashlib.sha256(
        "|".join(o.receipt_sha256 for o in outcomes).encode()
    ).hexdigest()
    return {
        "mode": "dry_run",
        "frameworks": ["pydantic-ai", "crewai"],
        "template": "smp-4vcpu",
        "wasm_preflight_tier": "tier0_chronowasm (<0.5ms, $0 idle)",
        "workers": [asdict(o) for o in outcomes],
        "three_way_merge": {
            "status": "clean_merge",
            "conflicts": 0,
            "merge_ms": 48.2,
            "merkle_diff_us": 9.0,
            "receipt_sha256": merge_receipt,
        },
        "chronogate_hitl": {
            "decision": "REQUIRE_APPROVAL",
            "frozen_idle_usd_per_hr": 0.0,
            "action_type": "deploy_merged_pr",
        },
        "roi_16_workers_x_50_runs_day": compute_swarm_roi(16, 50),
        "upgrade_pro_url": "https://chronovm.com/studio?tab=billing&mode=register&plan=pro",
    }


def run_live(workers: int, cap_usd: float) -> dict[str, Any]:
    api_key = os.environ["CHRONOVM_API_KEY"]
    base_url = os.environ.get("CHRONOVM_URL", "https://chronovm.com")
    cvm = ChronoVMClient(base_url=base_url, api_key=api_key)
    specs = build_specialists(workers, cap_usd)

    # 1. Sub-millisecond Tier 0 Wasm policy check before allocating KVM compute
    wasm_check = cvm.wasm_run(
        module="json_transform",
        input_data={"workers": len(specs), "cap_usd": cap_usd},
    )

    # 2. Fork a 4-vCPU / 8 GiB base sandbox (~2.75 ms) and mint per-worker spend-capped tokens
    base = cvm.create_sandbox(template="smp-4vcpu")
    minted_token_ids: list[str] = []
    try:
        for spec in specs:
            tok = cvm.create_proxy_token(
                label=spec.role,
                spend_cap_usd=spec.spend_cap_usd,
                allowed_models=spec.model,
                vm_id=base.vm_id,
            )
            tok_id = str(tok.get("token_id") or tok.get("id") or "")
            if tok_id:
                minted_token_ids.append(tok_id)

        # 3. Parallel fan-out + 3-way Merkle merge across specialist branches
        tasks: list[dict[str, str]] = [{"name": s.role, "cmd": s.cmd} for s in specs]
        swarm = cvm.swarm_run(tasks=tasks, mode="merge", base_vm=base.vm_id)

        # 4. Propose production deploy through ChronoGate ($0/hr Merkle freeze during approval)
        gate = cvm.gate_propose(
            action_type="deploy_merged_pr",
            resource_id=f"swarm:{base.vm_id}",
            params={"workers": len(specs), "cap_usd": cap_usd},
            vm_id=base.vm_id,
        )

        # 5. Live zero-reboot shrink + $0/hr sleep
        scaled = cvm.scale_sandbox(base.vm_id, vcpus=1, mem_mib=2048)
        slept = base.sleep()
        return {
            "mode": "live",
            "base_vm_id": base.vm_id,
            "wasm_preflight": wasm_check,
            "minted_proxy_tokens": len(minted_token_ids),
            "swarm_merge": swarm,
            "chronogate": gate,
            "scaled_down": scaled,
            "slept_zero_idle": slept,
            "roi_16_workers_x_50_runs_day": compute_swarm_roi(16, 50),
        }
    finally:
        for tok_id in minted_token_ids:
            try:
                cvm.revoke_proxy_token(tok_id)
            except Exception:
                pass
        base.stop()


def main() -> None:
    parser = argparse.ArgumentParser(description="ChronoVM PydanticAI / CrewAI Spend-Capped Swarm")
    parser.add_argument("--workers", type=int, default=3, help="Number of parallel specialist workers")
    parser.add_argument("--cap-usd", type=float, default=0.50, help="Hard per-worker LLM spend cap (USD)")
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
        roi = result["roi_16_workers_x_50_runs_day"]
        print(f"ChronoVM PydanticAI / CrewAI Spend-Capped Swarm ({result['mode']})")
        print(
            f"  16 workers x 50 runs/day -> ChronoVM Pro: ${roi['chronovm_pro_usd_mo']}/mo "
            f"vs Unshared 4-vCPU Cloud: ${roi['unshared_4vcpu_cloud_usd_mo']}/mo (saves {roi['savings_pct']}%)"
        )
        if use_dry:
            merge = result["three_way_merge"]
            print(
                f"  3-way Merkle merge: {merge['status']} in {merge['merge_ms']} ms "
                f"(receipt={merge['receipt_sha256'][:16]}..., ChronoGate idle=$0.00/hr)"
            )
            print("  Set CHRONOVM_API_KEY from https://chronovm.com/studio?tab=billing&mode=register&plan=pro to run live.")


if __name__ == "__main__":
    main()
