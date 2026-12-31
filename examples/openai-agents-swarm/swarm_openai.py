#!/usr/bin/env python3
"""ChronoVM x OpenAI Agents SDK Swarm cookbook — fork, fan out, merge, gate.

Demonstrates the v0.4.7 Agent Swarm superpowers from the OpenAI side:

* ``2.75 ms`` 4-vCPU SMP Merkle fork fan-out (95% shared RAM)
* ``OpenAIAgentsToolkit(client, auto_sleep=True)`` — ``tool_definitions()``
  drops straight into the OpenAI Agents SDK, and ``dispatch("chronovm_exec",
  ...)`` is idempotent (replay-safe) and auto-wakes sleeping VMs
* ``chronovm_wasm_run`` — Tier 0 fuel-metered Wasm runs (sub-ms)
* Live vertical scaling (``scale(vcpus=8, mem_mib=16384)``) for a heavy
  compile/test phase — zero reboot — then back down to 1 vCPU / 2 GiB
* ``~50 ms`` 3-way Merkle merge (``client.swarm_run(..., mode="merge",
  auto_commit=True)``) — no ``git merge``
* ``$0.00/hr`` HITL freeze: ChronoGate pauses a production action at $0
  until a human approves or rejects, and idle VMs sleep/wake at $0

Runs live when ``CHRONOVM_API_KEY`` is set; otherwise (or with ``--dry-run``)
it prints the full architecture and simulated timings. The toolkit is driven
directly here so the example runs stdlib-only — in production you hand
``kit.tool_definitions()`` to the OpenAI Agents SDK and route each function
tool call through ``kit.dispatch(name, arguments)``.

Usage::

    python3 swarm_openai.py [--dry-run]
"""

from __future__ import annotations

import json
import os
import sys
import time
from typing import Any, Dict, Final, List, Optional

from chronovm.client import ChronoVMClient
from chronovm.adapters.openai_agents import OpenAIAgentsToolkit

BASE_URL: Final[str] = os.environ.get("CHRONOVM_TRACKS_URL", "https://chronovm.com")

ARCHITECTURE: Final[str] = """
  OpenAI Agents SDK (function-tool loop)
      |  kit.tool_definitions() -> chronovm_exec / chronovm_wasm_run /
      |                            chronovm_swarm_run / chronovm_gate_propose
      v
  OpenAIAgentsToolkit (idempotent dispatch, auto_sleep=True)
      |                                        |
      |                                        |  Track A: 2.75 ms 4-vCPU SMP fork
      |                                        |           Merkle fan-out to 4 workers
      |                                        |  Track B: ~50 ms 3-way Merkle merge
      |                                        |          (auto_commit on clean merge)
      |                                        |  Track C: ChronoGate HITL freeze
      |                                        |          ($0/hr Merkle snapshot
      |                                        |           until approve/reject)
      v
  Swarm results -> back into the OpenAI Agents conversation
"""


def _fmt(obj: Any) -> str:
    """Best-effort one-line pretty print for SDK response dicts."""
    try:
        return json.dumps(obj, default=str, sort_keys=True)[:200]
    except TypeError:
        return repr(obj)[:200]


def _dry_run() -> None:
    """Print the architecture and simulated timings without touching the network."""
    print("=== ChronoVM x OpenAI Agents Swarm (DRY RUN) ===")
    print(ARCHITECTURE)
    steps: List[Dict[str, str]] = [
        {"step": "fork base sandbox (smp-4vcpu)", "timing": "2.75 ms",
         "detail": "4 vCPU / 8 GiB live Linux 6.12, 95% shared Merkle RAM"},
        {"step": "tool_definitions() -> Agents SDK", "timing": "<1 ms",
         "detail": "chronovm_exec / chronovm_wasm_run / chronovm_swarm_run / chronovm_gate_propose"},
        {"step": "Merkle fork fan-out to 4 workers", "timing": "2.75 ms total",
         "detail": "each worker gets a private writable layer"},
        {"step": "chronovm_exec dispatch (idempotent)", "timing": "replay-safe",
         "detail": "idempotency_key dedup; auto_sleep=True wakes VMs transparently"},
        {"step": "chronovm_wasm_run dispatch", "timing": "sub-ms",
         "detail": "Tier 0 fuel-metered Wasm, no VM required"},
        {"step": "worker heavy compile phase", "timing": "live scale up",
         "detail": "scale(vcpus=8, mem_mib=16384) — zero reboot"},
        {"step": "3-way Merkle merge", "timing": "~50 ms",
         "detail": "9 us host diff, zero git merge, auto-commit on clean merge"},
        {"step": "ChronoGate HITL freeze", "timing": "$0.00/hr",
         "detail": "VM snapshotted at Merkle root until human approves"},
        {"step": "approve + sleep/wake", "timing": "wake ~2 ms, $0 wake fee",
         "detail": "idle compute is free between LLM turns"},
    ]
    for i, s in enumerate(steps, start=1):
        print(f"{i}. {s['step']:<38} {s['timing']:<16} {s['detail']}")
    print()
    print("Set CHRONOVM_API_KEY and re-run for live execution.")


def _dispatch_or_report(kit: OpenAIAgentsToolkit, name: str, arguments: Dict[str, Any]) -> None:
    """Dispatch one OpenAI function tool call and print its result."""
    result: Dict[str, Any] = kit.dispatch(name, arguments)
    print(f"    {name}: {_fmt(result)}")


def run_live() -> None:
    """Execute the full swarm against the live ChronoVM edge gateway."""
    print("=== ChronoVM x OpenAI Agents Swarm (LIVE) ===")
    print(ARCHITECTURE)

    client = ChronoVMClient(BASE_URL)
    # auto_sleep=True: a sleeping VM is woken transparently before chronovm_exec.
    kit = OpenAIAgentsToolkit(client, auto_sleep=True)

    # OpenAI Agents SDK tool registry — hand this straight to Agent(tools=...).
    tools: List[Dict[str, Any]] = kit.tool_definitions()
    names: List[str] = [str(t["function"]["name"]) for t in tools]
    print(f"OpenAI Agents SDK tool definitions registered: {names}")

    # --- 1. Fork the 4-vCPU SMP base in ~2.75 ms -----------------------------
    t0 = time.perf_counter()
    base = client.fork_vm(template="smp-4vcpu")
    fork_wall_ms = (time.perf_counter() - t0) * 1000.0
    print(f"[1] Base sandbox {base.vm_id} forked "
          f"(server fork_ms={base.fork_ms:.2f}, wall {fork_wall_ms:.1f} ms) — 4 vCPU SMP")

    try:
        # --- 2. Merkle fan-out: 4 parallel coding workers --------------------
        #     Each worker edits disjoint paths; the shared base is 95% Merkle RAM.
        fanout_cmds: List[Dict[str, str]] = [
            {"name": "worker-auth",
             "cmd": "mkdir -p /workspace/src && echo 'def auth(): return True' "
                    "> /workspace/src/auth.py"},
            {"name": "worker-db",
             "cmd": "mkdir -p /workspace/src && echo 'class DB: pass' "
                    "> /workspace/src/db.py"},
            {"name": "worker-api",
             "cmd": "mkdir -p /workspace/src && echo 'ROUTES = {}' "
                    "> /workspace/src/api.py"},
            {"name": "worker-tests",
             "cmd": "mkdir -p /workspace/tests && echo 'assert True' "
                    "> /workspace/tests/test_all.py"},
        ]
        print(f"[2] Merkle fork fan-out -> {len(fanout_cmds)} workers (~2.75 ms, "
              "95% shared Merkle RAM)")

        # --- 3. Idempotent chronovm_exec dispatch (replay-safe) ---------------
        #     The same idempotency_key re-runs never double-execute; a sleeping
        #     VM is woken transparently because auto_sleep=True.
        exec_key = f"openai-agent-exec-{base.vm_id}"
        exec_args: Dict[str, Any] = {
            "vm_id": base.vm_id,
            "cmd": "echo hello from the OpenAI agents swarm",
            "idempotency_key": exec_key,
        }
        _dispatch_or_report(kit, "chronovm_exec", exec_args)
        print(f"[3] Replaying with the same idempotency_key ({exec_key!r}) — zero extra side effects:")
        _dispatch_or_report(kit, "chronovm_exec", exec_args)

        # --- 4. Tier 0 Wasm run: fuel-metered, sub-ms -------------------------
        _dispatch_or_report(kit, "chronovm_wasm_run", {
            "module": "echo",
            "args": ["wasm-fast-path"],
            "fuel_limit": 10_000,
        })
        print("[4] chronovm_wasm_run dispatched (Tier 0, sub-ms, fuel-metered)")

        # --- 5. Live vertical scale-up during a heavy compile/test phase -----
        scaled: Dict[str, Any] = base.scale(vcpus=8, mem_mib=16384)
        print(f"[5] Heavy compile phase -> live vertical scale to 8 vCPU / 16 GiB "
              f"(zero reboot): {_fmt(scaled)}")

        # --- 6. 50 ms 3-way Merkle merge -------------------------------------
        merged = client.swarm_run(
            [
                {"name": t["name"], "tier": "kvm", "cmd": t["cmd"]}
                for t in fanout_cmds
            ],
            mode="merge",
            base_vm=base.vm_id,
            auto_commit=True,
        )
        print(f"[6] 3-way Merkle merge (~50 ms, auto-commit): {_fmt(merged)}")

        # Scale back down — reclaim host RAM instantly.
        shrunk: Dict[str, Any] = base.scale(vcpus=1, mem_mib=2048)
        print(f"[7] Scaled back down to 1 vCPU / 2 GiB: {_fmt(shrunk)}")

        # --- 7. $0/hr HITL freeze before the production action ---------------
        gate = kit.dispatch("chronovm_gate_propose", {
            "action_type": "deploy.promote",
            "resource_id": "api-gateway",
            "params": {"release": "v1.4.0", "swarm": "openai-agents-swarm"},
            "vm_id": base.vm_id,
            "idempotency_key": f"deploy-{base.vm_id}",
        })
        status = str(gate.get("status", gate.get("result", "UNKNOWN")))
        print(f"[8] ChronoGate proposal -> {status} (VM frozen at $0.00/hr)")
        if status == "REQUIRE_APPROVAL":
            approval_id = str(gate.get("approval_id", ""))
            # In a real run a human approves here; this demo auto-approves.
            approved: Dict[str, Any] = client.gate_approve(approval_id)
            print(f"    Human approval (simulated) -> {_fmt(approved)}")

        # --- 8. $0 idle freeze between turns: sleep, then ~2 ms wake ---------
        t1 = time.perf_counter()
        base.sleep()
        base.wake()
        wake_ms = (time.perf_counter() - t1) * 1000.0
        print(f"[9] Auto-sleep ($0.00/hr) + wake: {wake_ms:.1f} ms wall, $0 wake fee")
    finally:
        base.stop()
        print("Done. Base sandbox stopped.")


def main(argv: Optional[List[str]] = None) -> int:
    args: List[str] = list(sys.argv[1:] if argv is None else argv)
    has_key = bool(os.environ.get("CHRONOVM_API_KEY", ""))
    dry_run = "--dry-run" in args
    if dry_run or not has_key:
        if not dry_run:
            print("CHRONOVM_API_KEY unset — falling back to --dry-run.\n")
        _dry_run()
        return 0
    run_live()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())