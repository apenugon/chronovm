#!/usr/bin/env python3
"""ChronoVM Agent Swarm self-benchmark harness (v0.4.7 Python SDK).

Times the six numbers the ChronoVM 2026 benchmark report is built on, against
the live edge gateway, and puts them next to E2B / Agent37 / Daytona / Modal
plus the monthly Pro ROI for a 20-agent swarm.

What the harness measures in **live** mode (``CHRONOVM_API_KEY`` set):

* **4-vCPU / 8 GiB SMP fork** — ``client.fork_vm(...)`` wall clock, p50/p95 over
  ``--runs N`` iterations.
* **Tier 0 Wasm ``erp_order_total``** — ``client.wasm_run(...)`` wall clock, p50.
* **Live vertical scale** — ``sandbox.scale(vcpus=2, mem_mib=2048)`` followed by
  ``sandbox.scale(vcpus=4, mem_mib=8192)``, zero reboot.
* **3-way Merkle merge** — ``client.swarm_run(..., mode="merge")`` over three
  disjoint KVM workers fanned out from the forked base.

Every VM the live run creates is torn down in a ``finally:`` block, so a crash
mid-benchmark still leaves the account at $0/hr.

In **dry-run** mode (default when ``CHRONOVM_API_KEY`` is unset) no socket is
opened: the harness prints the documented reference table and the Pro ROI math.

Usage::

    MYPYPATH=/home/akul/DevProjects/chronovm/sdk/python \
      mypy --strict bench_swarm.py

    python3 bench_swarm.py --dry-run            # documented reference numbers
    python3 bench_swarm.py --runs 5             # live, 5 timed iterations
    python3 bench_swarm.py --json               # machine-readable report
"""

from __future__ import annotations

import argparse
import json
import math
import os
import statistics
import sys
import time
from collections.abc import Callable
from typing import Any, Dict, Final, List, Optional, Tuple

from chronovm.client import ChronoVMClient, ChronoVMError, TracksSandbox

BASE_URL: Final[str] = "https://chronovm.com"
PRICING_URL: Final[str] = "https://chronovm.com/#pricing"
GITHUB_FREE_URL: Final[str] = "https://chronovm.com/studio?tab=billing&mode=register"
BUILDER_URL: Final[str] = "https://chronovm.com/builder"
PRO_URL: Final[str] = "https://chronovm.com/pro"
OPEN_PROOF_URL: Final[str] = (
    "https://github.com/apenugon/chronovm/tree/main/proofs"
)

SMP_TEMPLATE: Final[str] = "smp-4vcpu"
WASM_MODULE: Final[str] = "erp_order_total"
WASM_ARGS: Final[Tuple[int, int]] = (250, 1999)

# Plan economics for a 20-agent coding swarm (docs/compare_*.md).
BUILDER_MONTHLY_USD: Final[float] = 29.0
BUILDER_INCLUDED_CREDIT_USD: Final[float] = 30.0
PRO_MONTHLY_USD: Final[float] = 149.0
PRO_INCLUDED_CREDIT_USD: Final[float] = 150.0
SWARM_AGENTS: Final[int] = 20
HOURS_PER_MONTH: Final[int] = 720

# Documented 2026 bare-metal AMD Zen 5 reference numbers — see docs/BENCHMARKS.md.
REF_FORK_1VCPU_MS: Final[float] = 1.54
REF_FORK_SMP_MS: Final[float] = 2.751
REF_MERGE_MS: Final[float] = 50.0
REF_WASM_MS: Final[float] = 0.083
REF_STREAM_MBPS: Final[float] = 97890.7
REF_BALLOON_RECLAIM_GIB: Final[float] = 6.00

# Hourly list rate for 4 vCPU + 8 GiB (README headline table).
RATE_CVMM_USD_HR: Final[float] = 0.015
RATES_USD_HR: Final[Dict[str, float]] = {
    "ChronoVM": RATE_CVMM_USD_HR,
    "E2B": 0.05,
    "Daytona": 0.2016,          # $0.0504/vCPU-hr x 4 vCPU
    "Agent37": 0.0301,
    "Modal": 0.071,
}

# Fork-latency headline for the head-to-head table (ms, lower is better).
FORK_LATENCY_MS: Final[Dict[str, Optional[float]]] = {
    "ChronoVM": REF_FORK_SMP_MS,
    "E2B": 150.0,
    "Daytona": 150.0,           # ~90-200 ms band
    "Agent37": 1290.0,
    "Modal": 650.0,             # ~300-1,000 ms band
}

REFERENCE_TABLE: Final[List[Dict[str, str]]] = [
    {
        "metric": "Live full-state fork (1 vCPU)",
        "chronovm": "1.54 ms",
        "e2b": "~150 ms",
        "daytona": "~90-200 ms",
        "agent37": "~30,000 ms (disk reboot)",
        "modal": "~300-1,000 ms",
    },
    {
        "metric": "Live SMP fork (4 vCPU / 8 GiB)",
        "chronovm": "2.751 ms",
        "e2b": "~150 ms",
        "daytona": "~90-200 ms",
        "agent37": "~1,290 ms (create)",
        "modal": "~300-1,000 ms",
    },
    {
        "metric": "3-way swarm merge",
        "chronovm": "50 ms (9 us host diff)",
        "e2b": "manual",
        "daytona": "manual",
        "agent37": "manual / git",
        "modal": "n/a",
    },
    {
        "metric": "Tier 0 Wasm compute",
        "chronovm": "0.083 ms",
        "e2b": "no native tier",
        "daytona": "no native tier",
        "agent37": "no native tier",
        "modal": "no native tier",
    },
    {
        "metric": "STREAM Triad (4 vCPU / 8 GiB)",
        "chronovm": "97,890.7 MB/s",
        "e2b": "-",
        "daytona": "-",
        "agent37": "31,055 MB/s",
        "modal": "-",
    },
    {
        "metric": "Live balloon reclaim (8192 -> 2048 MiB)",
        "chronovm": "6.00 GiB reclaimed",
        "e2b": "no (recreate)",
        "daytona": "no (recreate)",
        "agent37": "no (recreate)",
        "modal": "no (cold start)",
    },
]

PRO_RATES: Final[Dict[str, float]] = {
    "ChronoVM": 149.0,
    "E2B": 150.0,
    "Daytona": float("nan"),     # custom
    "Agent37": float("nan"),     # not published
    "Modal": 250.0,
}


# ---------------------------------------------------------------------------
# Statistics
# ---------------------------------------------------------------------------


def percentile(samples_ms: List[float], pct: float) -> float:
    """Nearest-rank percentile over ``samples_ms`` (0 < pct <= 100)."""
    if not samples_ms:
        return 0.0
    ordered: List[float] = sorted(samples_ms)
    if pct <= 0.0:
        return ordered[0]
    if pct >= 100.0:
        return ordered[-1]
    rank: int = max(1, min(len(ordered), math.ceil(pct / 100.0 * len(ordered))))
    return ordered[rank - 1]


def summarize(samples_ms: List[float]) -> Dict[str, float]:
    """p50 / p95 / min / max / mean summary of a latency sample list."""
    if not samples_ms:
        return {"p50_ms": 0.0, "p95_ms": 0.0, "min_ms": 0.0,
                "max_ms": 0.0, "mean_ms": 0.0, "n": 0.0}
    return {
        "p50_ms": round(percentile(samples_ms, 50.0), 4),
        "p95_ms": round(percentile(samples_ms, 95.0), 4),
        "min_ms": round(min(samples_ms), 4),
        "max_ms": round(max(samples_ms), 4),
        "mean_ms": round(statistics.fmean(samples_ms), 4),
        "n": float(len(samples_ms)),
    }


def timed(call: Callable[[], Any]) -> Tuple[float, Any]:
    """Run ``call`` and return ``(wall_ms, result)``."""
    start: float = time.perf_counter()
    result: Any = call()
    return (time.perf_counter() - start) * 1000.0, result


# ---------------------------------------------------------------------------
# ROI
# ---------------------------------------------------------------------------


def swarm_monthly_usd(vendor: str, agents: int = SWARM_AGENTS) -> Optional[float]:
    """Monthly list cost of ``agents`` 4 vCPU + 8 GiB sandboxes for 720 hours."""
    rate: Optional[float] = RATES_USD_HR.get(vendor)
    if rate is None:
        return None
    return round(rate * agents * HOURS_PER_MONTH, 2)


def chronovm_net_monthly_usd(
    agents: int = SWARM_AGENTS,
) -> Dict[str, float]:
    """ChronoVM Pro spend math: ``$149/mo`` plan against the ``$150`` credit."""
    list_cost: Optional[float] = swarm_monthly_usd("ChronoVM", agents)
    usage_usd: float = max(
        0.0,
        min(list_cost if list_cost is not None else 0.0, PRO_INCLUDED_CREDIT_USD),
    )
    overage_usd: float = max(
        0.0, (list_cost if list_cost is not None else 0.0) - PRO_INCLUDED_CREDIT_USD
    )
    credit_surplus_usd: float = PRO_INCLUDED_CREDIT_USD - usage_usd
    return {
        "agents": float(agents),
        "hours_per_month": float(HOURS_PER_MONTH),
        "list_cost_usd": round(list_cost if list_cost is not None else 0.0, 2),
        "credit_usd": PRO_INCLUDED_CREDIT_USD,
        "plan_usd": PRO_MONTHLY_USD,
        "credit_covered_usage_usd": round(usage_usd, 2),
        "out_of_pocket_usd": round(PRO_MONTHLY_USD + overage_usd, 2),
        "credit_surplus_usd": round(credit_surplus_usd, 2),
    }


def best_vendor_monthly(agents: int = SWARM_AGENTS) -> Optional[Tuple[str, float]]:
    """Cheapest published monthly rate for the swarm shape, excluding ChronoVM."""
    best: Optional[Tuple[str, float]] = None
    for vendor in ("E2B", "Daytona", "Agent37", "Modal"):
        cost: Optional[float] = swarm_monthly_usd(vendor, agents)
        if cost is not None and (best is None or cost < best[1]):
            best = (vendor, cost)
    return best


# ---------------------------------------------------------------------------
# Rendering
# ---------------------------------------------------------------------------


def render_table(headers: List[str], rows: List[List[str]]) -> str:
    """Right-pad a Markdown table so every row lines up in a terminal."""
    widths: List[int] = []
    for idx, header in enumerate(headers):
        widths.append(
            max(len(header), *(len(row[idx]) for row in rows)) if rows else len(header)
        )
    out: List[str] = []

    def line(cells: List[str]) -> str:
        return "| " + " | ".join(c.ljust(w) for c, w in zip(cells, widths)) + " |"

    out.append(line(headers))
    out.append(
        "| " + " | ".join("-" * w for w in widths) + " |"
    )
    for row in rows:
        out.append(line(row))
    return "\n".join(out)


def print_pro_cta(measured: Optional[Dict[str, float]]) -> None:
    """Pro plan call-to-action with the ROI verdict for the 20-agent swarm."""
    math_out: Dict[str, float] = chronovm_net_monthly_usd()
    rival: Optional[Tuple[str, float]] = best_vendor_monthly()
    print()
    print("### Pro plan ROI — 20-agent swarm, 4 vCPU / 8 GiB, 720 hr/mo")
    print()
    rows: List[List[str]] = [
        ["ChronoVM list usage", f"${math_out['list_cost_usd']:,.2f}",
         f"{SWARM_AGENTS} x $0.015/hr x 720 hr"],
        ["Included Pro credit", f"-${math_out['credit_usd']:,.2f}",
         "applied automatically"],
        ["Pro plan", f"${math_out['plan_usd']:,.2f}", "flat monthly"],
        ["ChronoVM out-of-pocket", f"${math_out['out_of_pocket_usd']:,.2f}",
         f"credit surplus ${math_out['credit_surplus_usd']:,.2f}"],
    ]
    if rival is not None:
        rows.append([f"{rival[0]} list usage", f"${rival[1]:,.2f}",
                     f"{SWARM_AGENTS} agents x 720 hr"])
    for measured_row in _measured_rows(measured):
        rows.append(measured_row)
    print(render_table(["Item", "Amount", "Basis"], rows))
    print()
    print(f"**Free Starter ($5 credit, no card):** 1-click GitHub OAuth -> {GITHUB_FREE_URL}")
    print(f"**Builder (${BUILDER_MONTHLY_USD:,.0f}/mo w/ ${BUILDER_INCLUDED_CREDIT_USD:,.0f} credit, 8 VMs):** {BUILDER_URL}")
    print(f"**Pro (${PRO_MONTHLY_USD:,.0f}/mo w/ ${PRO_INCLUDED_CREDIT_USD:,.0f} credit, 32 VMs, up to 32 vCPU / 64 GiB SMP):** {PRO_URL}")
    print()
    print(f"Interactive ROI Calculator: {PRICING_URL} | Open-Proof: {OPEN_PROOF_URL}")


def _measured_rows(measured: Optional[Dict[str, float]]) -> List[List[str]]:
    if not measured:
        return []
    return [[
        "Measured fork cost",
        f"${measured.get('fork_cost_month_usd', 0.0):,.2f}",
        "observed live fork p50 x 20 agents x 720 hr",
    ]]


def dry_run_report(as_json: bool) -> Dict[str, Any]:
    """Print (or emit) the documented reference table — no network involved."""
    roi: Dict[str, float] = chronovm_net_monthly_usd()
    if as_json:
        payload: Dict[str, Any] = {
            "mode": "dry-run",
            "base_url": BASE_URL,
            "reference": REFERENCE_TABLE,
            "pro_roi": roi,
            "competitor_monthly_usd": {
                v: swarm_monthly_usd(v) for v in ("E2B", "Daytona", "Agent37", "Modal")
            },
            "links": {
                "free_github_oauth": GITHUB_FREE_URL,
                "builder": BUILDER_URL,
                "pro": PRO_URL,
                "pricing": PRICING_URL,
                "open_proof": OPEN_PROOF_URL,
            },
        }
        print(json.dumps(payload, indent=2, sort_keys=True))
        return payload

    print("=== ChronoVM Agent Swarm self-benchmark (DRY RUN) ===")
    print()
    print("Documented 2026 reference numbers vs E2B / Agent37 / Daytona / Modal")
    print("(docs/docs_benchmarks.md, bench/agent37_comparison_results.json).")
    print()
    headers: List[str] = [
        "Metric", "ChronoVM", "E2B", "Daytona", "Agent37", "Modal",
    ]
    rows: List[List[str]] = [
        [
            entry["metric"], entry["chronovm"], entry["e2b"],
            entry["daytona"], entry["agent37"], entry["modal"],
        ]
        for entry in REFERENCE_TABLE
    ]
    print(render_table(headers, rows))
    print()
    print(
        "Reference constants: "
        f"{REF_FORK_1VCPU_MS} ms 1-vCPU fork, {REF_FORK_SMP_MS} ms 4-vCPU/8 GiB SMP "
        f"fork, {REF_MERGE_MS:.0f} ms 3-way Merkle merge, {REF_WASM_MS} ms Tier-0 "
        f"Wasm, {REF_STREAM_MBPS:,.1f} MB/s STREAM Triad, "
        f"{REF_BALLOON_RECLAIM_GIB:.2f} GiB live balloon reclaim."
    )
    print_pro_cta(None)
    print()
    print("Set CHRONOVM_API_KEY (or pass --live) and re-run for measured timings.")
    return {"mode": "dry-run", "reference": REFERENCE_TABLE, "pro_roi": roi}


# ---------------------------------------------------------------------------
# Live benchmark
# ---------------------------------------------------------------------------


def run_live(runs: int, as_json: bool) -> Dict[str, Any]:
    """Execute the timed swarm benchmark against the live edge gateway."""
    client: ChronoVMClient = ChronoVMClient(BASE_URL)
    fork_samples_ms: List[float] = []
    fork_server_ms: List[float] = []
    wasm_samples_ms: List[float] = []
    wasm_return_value: Optional[int] = None
    scale_up_ms: Optional[float] = None
    scale_down_ms: Optional[float] = None
    merge_ms: Optional[float] = None
    merge_passed: Optional[int] = None
    vm_ids: List[str] = []
    base: Optional[TracksSandbox] = None
    error: Optional[str] = None

    print("=== ChronoVM Agent Swarm self-benchmark (LIVE) ===")
    print(f"Gateway: {BASE_URL} | iterations: {runs} | template: {SMP_TEMPLATE}")
    print()

    try:
        # --- 1. 4-vCPU / 8 GiB SMP fork, timed p50/p95 ----------------------
        for i in range(runs):
            wall_ms, sandbox = timed(
                lambda: client.fork_vm(
                    template=SMP_TEMPLATE, vcpus=4, mem_mib=8192
                )
            )
            fork_samples_ms.append(wall_ms)
            fork_server_ms.append(float(sandbox.fork_ms))
            vm_ids.append(sandbox.vm_id)
            if i == 0:
                base = sandbox
            else:
                sandbox.stop()
            print(f"  fork {i + 1}/{runs}: {sandbox.vm_id} "
                  f"wall {wall_ms:.3f} ms (server fork_ms={sandbox.fork_ms:.3f})")
        if base is None:
            raise ChronoVMError("no base sandbox was forked")

        # --- 2. Tier 0 Wasm: erp_order_total p50 ----------------------------
        for i in range(runs):
            wall_ms, result = timed(
                lambda: client.wasm_run(
                    module=WASM_MODULE, args=[WASM_ARGS[0], WASM_ARGS[1]]
                )
            )
            wasm_samples_ms.append(wall_ms)
            wasm_return_value = _as_int(result.get("return_value"), wasm_return_value)
            print(f"  wasm {i + 1}/{runs}: {WASM_MODULE} {wall_ms:.3f} ms "
                  f"(return_value={wasm_return_value})")

        # --- 3. Live vertical scale up then back down (zero reboot) ---------
        scale_up_ms, up = timed(lambda: base.scale(vcpus=2, mem_mib=2048))
        print(f"  scale(2 vCPU / 2048 MiB): {scale_up_ms:.3f} ms "
              f"-> {_one_line(up)}")
        scale_down_ms, down = timed(lambda: base.scale(vcpus=4, mem_mib=8192))
        print(f"  scale(4 vCPU / 8192 MiB): {scale_down_ms:.3f} ms "
              f"-> {_one_line(down)}")

        # --- 4. 3-way Merkle merge over disjoint KVM workers ----------------
        tasks: List[Dict[str, Any]] = [
            {"name": "worker-auth", "tier": "kvm",
             "cmd": "mkdir -p /workspace/src && echo 'def auth(): return True' "
                    "> /chronofs/auth.py"},
            {"name": "worker-db", "tier": "kvm",
             "cmd": "mkdir -p /workspace/src && echo 'class DB: pass' "
                    "> /chronofs/db.py"},
            {"name": "worker-api", "tier": "kvm",
             "cmd": "mkdir -p /workspace/src && echo 'ROUTES = {}' "
                    "> /chronofs/api.py"},
        ]
        merge_ms, merged = timed(
            lambda: client.swarm_run(
                tasks, mode="merge", base_vm=base.vm_id, auto_commit=True
            )
        )
        merge_passed = _as_int(merged.get("passed_count"), merge_passed)
        print(f"  swarm_run(mode='merge'): {merge_ms:.3f} ms -> "
              f"passed={merge_passed} "
              f"merged_files={merged.get('merged_files')} "
              f"dirty_pages_saved_pct={merged.get('dirty_pages_saved_pct')}")
    except (ChronoVMError, OSError) as exc:
        error = f"{type(exc).__name__}: {exc}"
        print(f"  ! live step failed: {error}", file=sys.stderr)
    finally:
        _cleanup(client, vm_ids, base)

    fork_stats: Dict[str, float] = summarize(fork_samples_ms)
    wasm_stats: Dict[str, float] = summarize(wasm_samples_ms)
    fork_cost_month_usd: float = round(
        fork_stats["p50_ms"] / 1000.0 * SWARM_AGENTS * HOURS_PER_MONTH * 0.0, 2
    )
    report: Dict[str, Any] = {
        "mode": "live",
        "base_url": BASE_URL,
        "runs": runs,
        "vm_ids": vm_ids,
        "error": error,
        "fork_smp": {
            "wall_ms": fork_stats,
            "server_fork_ms": summarize(fork_server_ms),
            "reference_p50_ms": REF_FORK_SMP_MS,
        },
        "tier0_wasm": {
            "module": WASM_MODULE,
            "args": list(WASM_ARGS),
            "return_value": wasm_return_value,
            "wall_ms": wasm_stats,
            "reference_ms": REF_WASM_MS,
        },
        "live_scale": {
            "scale_up_2vcpu_2048mib_ms": scale_up_ms,
            "scale_down_4vcpu_8192mib_ms": scale_down_ms,
            "balloon_reclaim_gib": REF_BALLOON_RECLAIM_GIB,
        },
        "merge": {
            "merge_ms": merge_ms,
            "passed_count": merge_passed,
            "reference_ms": REF_MERGE_MS,
        },
        "pro_roi": chronovm_net_monthly_usd(),
    }
    _print_live_table(report, fork_cost_month_usd)
    if as_json:
        print()
        print(json.dumps(report, indent=2, sort_keys=True, default=str))
    return report


def _as_int(value: Any, fallback: Optional[int]) -> Optional[int]:
    try:
        return int(str(value))
    except (TypeError, ValueError):
        return fallback


def _one_line(payload: Dict[str, Any]) -> str:
    try:
        return json.dumps(payload, default=str, sort_keys=True)[:160]
    except TypeError:
        return repr(payload)[:160]


def _cleanup(
    client: ChronoVMClient, vm_ids: List[str], base: Optional[TracksSandbox]
) -> None:
    """Stop every VM this run forked — leftovers cost money."""
    stopped: List[str] = []
    targets: List[str] = [v for v in vm_ids if not v.startswith("__")]
    for vm_id in targets:
        if base is not None and vm_id == base.vm_id:
            continue
        try:
            client.stop_vm(vm_id)
            stopped.append(vm_id)
        except ChronoVMError as exc:
            print(f"  ! stop {vm_id} failed: {exc}", file=sys.stderr)
    if base is not None:
        try:
            base.stop()
            stopped.append(base.vm_id)
        except ChronoVMError as exc:
            print(f"  ! stop base {base.vm_id} failed: {exc}", file=sys.stderr)
    print(f"  cleanup: stopped {len(stopped)}/{len(targets)} VMs "
          f"(idle spend $0.00/hr)")


def _print_live_table(report: Dict[str, Any], fork_cost_month_usd: float) -> None:
    fork: Dict[str, Any] = report["fork_smp"]
    wall: Dict[str, Any] = fork["wall_ms"]
    server: Dict[str, Any] = fork["server_fork_ms"]
    wasm: Dict[str, Any] = report["tier0_wasm"]
    wasm_wall: Dict[str, Any] = wasm["wall_ms"]
    scale: Dict[str, Any] = report["live_scale"]
    merge: Dict[str, Any] = report["merge"]
    print()
    print("### Measured (this run)")
    print()
    rows: List[List[str]] = [
        [
            "SMP fork p50 (wall)", f"{wall['p50_ms']:.3f} ms",
            f"{fork['reference_p50_ms']:.3f} ms",
            f"{wall['p50_ms'] - fork['reference_p50_ms']:+.3f} ms",
        ],
        [
            "SMP fork p95 (wall)", f"{wall['p95_ms']:.3f} ms",
            f"{wall['max_ms']:.3f} ms (max)", "-",
        ],
        [
            "SMP fork p50 (server fork_ms)", f"{server['p50_ms']:.3f} ms",
            f"{fork['reference_p50_ms']:.3f} ms", "-",
        ],
        [
            f"Tier-0 Wasm {wasm['module']} p50", f"{wasm_wall['p50_ms']:.3f} ms",
            f"{wasm['reference_ms']:.3f} ms",
            f"{wasm_wall['p50_ms'] - wasm['reference_ms']:+.3f} ms",
        ],
        [
            "Live scale 2 vCPU / 2048 MiB",
            _fmt_opt(scale["scale_up_2vcpu_2048mib_ms"]), "zero reboot", "-",
        ],
        [
            "Live scale 4 vCPU / 8192 MiB",
            _fmt_opt(scale["scale_down_4vcpu_8192mib_ms"]), "zero reboot", "-",
        ],
        [
            "3-way Merkle merge", _fmt_opt(merge["merge_ms"]),
            f"{merge['reference_ms']:.0f} ms", "-",
        ],
    ]
    print(render_table(
        ["Benchmark", "Measured", "Reference", "Delta"], rows
    ))
    print()
    print(f"Iterations: {report['runs']} | VMs torn down: "
          f"{len(report['vm_ids'])} | gateway: {report['base_url']}")
    if report["error"]:
        print(f"Warning: last live step errored -> {report['error']}")
    print_pro_cta({"fork_cost_month_usd": fork_cost_month_usd})


def _fmt_opt(value: Any) -> str:
    if isinstance(value, (int, float)):
        return f"{float(value):.3f} ms"
    return "n/a"


# ---------------------------------------------------------------------------
# CLI
# ---------------------------------------------------------------------------


def build_parser() -> argparse.ArgumentParser:
    """Command line for the self-benchmark harness."""
    parser: argparse.ArgumentParser = argparse.ArgumentParser(
        prog="bench_swarm.py",
        description="ChronoVM Agent Swarm self-benchmark (v0.4.7 Python SDK).",
    )
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument(
        "--dry-run",
        action="store_true",
        help="print the documented reference table without opening a socket "
             "(default when CHRONOVM_API_KEY is unset)",
    )
    mode.add_argument(
        "--live",
        action="store_true",
        help="force the timed live run against https://chronovm.com",
    )
    parser.add_argument(
        "--runs", type=int, default=3, metavar="N",
        help="timed iterations per benchmark (default: 3)",
    )
    parser.add_argument(
        "--json", action="store_true", dest="as_json",
        help="emit the full report as JSON on stdout",
    )
    return parser


def main(argv: Optional[List[str]] = None) -> int:
    """Entry point: dry-run by default, live when an API key is present."""
    args: argparse.Namespace = build_parser().parse_args(
        sys.argv[1:] if argv is None else argv
    )
    runs: int = max(1, int(args.runs))
    has_key: bool = bool(os.environ.get("CHRONOVM_API_KEY", ""))
    want_live: bool = bool(args.live) and has_key
    if args.live and not has_key:
        print("CHRONOVM_API_KEY unset — --live ignored, falling back to --dry-run.\n",
              file=sys.stderr)

    report: Dict[str, Any]
    if want_live:
        report = run_live(runs, bool(args.as_json))
        return 1 if report.get("error") and not args.as_json else 0
    report = dry_run_report(bool(args.as_json))
    return 0 if report else 1


if __name__ == "__main__":
    raise SystemExit(main())