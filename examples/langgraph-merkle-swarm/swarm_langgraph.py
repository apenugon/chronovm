#!/usr/bin/env python3
"""ChronoVM x LangGraph Merkle Swarm cookbook — checkpoint, fork, merge, gate.

Demonstrates the v0.4.7 Agent Swarm superpowers from the LangGraph side:

* ``2.75 ms`` 4-vCPU SMP Merkle fork fan-out — one base checkpoint, N workers
* ``MerkleCheckpoint`` state tokens persisted straight into LangGraph state
* Live vertical scaling (``scale(vcpus=..., mem_mib=...)``) when an agent
  hits a heavy compile/test phase — zero reboot
* ``~50 ms`` 3-way Merkle merge of disjoint worker branches
* ``$0.00/hr`` HITL freeze: ChronoGate pauses a production action at $0 until
  a human approves or rejects

Runs live when ``CHRONOVM_API_KEY`` is set; otherwise (or with ``--dry-run``)
it prints the full architecture and simulated timings. The graph is a plain
sequential pipeline of ``dict -> dict`` nodes, so it runs with zero
dependencies — drop the same node functions into a LangGraph ``StateGraph``
unchanged.

Usage::

    python3 swarm_langgraph.py [--dry-run]
"""

from __future__ import annotations

import os
import sys
import time
from typing import Any, Dict, Final, List, Optional

from chronovm.client import ChronoVMClient, TracksSandbox
from chronovm.adapters.langgraph import LangGraphSandboxNode, MerkleCheckpoint

BASE_URL: Final[str] = os.environ.get("CHRONOVM_TRACKS_URL", "https://chronovm.com")

ARCHITECTURE: Final[str] = """
  LangGraph StateGraph (plain dict -> dict nodes)
      |
      |  LangGraphSandboxNode.exec_node / wasm_node / checkpoint_node
      v
  ChronoVM edge gateway (v0.4)
      |
      +-- Track A: 2.75 ms 4-vCPU SMP Merkle fork fan-out
      |            (MerkleCheckpoint tokens carried in graph state)
      |
      +-- Track B: ~50 ms 3-way Merkle merge (auto-commit on clean merge)
      |
      +-- Track C: ChronoGate HITL freeze ($0/hr Merkle snapshot
      |            until a human approves/rejects)
      v
  Merged state -> next LangGraph node
"""


def _fmt(obj: Any) -> str:
    """Best-effort one-line pretty print for SDK response dicts."""
    import json

    try:
        return json.dumps(obj, default=str, sort_keys=True)[:200]
    except TypeError:
        return repr(obj)[:200]


def _dry_run() -> None:
    """Print the architecture and simulated timings without touching the network."""
    print("=== ChronoVM x LangGraph Merkle Swarm (DRY RUN) ===")
    print(ARCHITECTURE)
    steps: List[Dict[str, str]] = [
        {"step": "fork base sandbox (smp-4vcpu)", "timing": "2.75 ms",
         "detail": "4 vCPU / 8 GiB live Linux 6.12, 95% shared Merkle RAM"},
        {"step": "MerkleCheckpoint.capture -> graph state", "timing": "<1 ms",
         "detail": "opaque merkle_root token, replayable between nodes"},
        {"step": "Merkle fork fan-out to 4 workers", "timing": "2.75 ms total",
         "detail": "each fork seeded from the same checkpoint"},
        {"step": "worker heavy compile phase", "timing": "live scale up",
         "detail": "scale(vcpus=8, mem_mib=16384) — zero reboot"},
        {"step": "3-way Merkle merge", "timing": "~50 ms",
         "detail": "9 us host diff, zero git merge, auto-commit on clean merge"},
        {"step": "ChronoGate HITL freeze", "timing": "$0.00/hr",
         "detail": "VM snapshotted at Merkle root until human approves"},
        {"step": "approve + sleep/wake", "timing": "wake ~2 ms, $0 wake fee",
         "detail": "idle compute is free between graph supersteps"},
    ]
    for i, s in enumerate(steps, start=1):
        print(f"{i}. {s['step']:<38} {s['timing']:<16} {s['detail']}")
    print()
    print("Set CHRONOVM_API_KEY and re-run for live execution.")


def run_live() -> None:
    """Execute the full swarm against the live ChronoVM edge gateway."""
    print("=== ChronoVM x LangGraph Merkle Swarm (LIVE) ===")
    print(ARCHITECTURE)

    client = ChronoVMClient(BASE_URL)
    node = LangGraphSandboxNode(client)
    print(f"LangGraph tool definitions: {[d['name'] for d in node.tool_definitions()]}")

    # --- 1. Fork the 4-vCPU SMP base in ~2.75 ms -----------------------------
    t0 = time.perf_counter()
    base = client.fork_vm(template="smp-4vcpu")
    fork_wall_ms = (time.perf_counter() - t0) * 1000.0
    print(f"[1] Base sandbox {base.vm_id} forked "
          f"(server fork_ms={base.fork_ms:.2f}, wall {fork_wall_ms:.1f} ms) — 4 vCPU SMP")

    try:
        # --- 2. Capture a Merkle checkpoint token into LangGraph state -------
        checkpoint = MerkleCheckpoint(base)
        state: Dict[str, Any] = {"vm_id": base.vm_id}
        state = node.checkpoint_node({**state, "label": "swarm-base"})
        ckpt = state["checkpoint"]
        print(f"[2] MerkleCheckpoint captured into graph state: "
              f"label={ckpt['label']} root={str(ckpt['merkle_root'])[:16]}...")

        # --- 3. Merkle fork fan-out: 4 parallel coding workers ---------------
        #     Each fork is seeded from the captured checkpoint (2.75 ms each).
        worker_branches: List[Dict[str, str]] = [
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
        forks: List[TracksSandbox] = []
        for i, branch in enumerate(worker_branches):
            child = checkpoint.fork(
                template="smp-4vcpu",
                from_state=ckpt,
            )
            forks.append(child)
        print(f"[3] Merkle fork fan-out -> {len(forks)} workers from one checkpoint "
              "(~2.75 ms each, 95% shared Merkle RAM)")

        # --- 4. Execute each branch through the LangGraph node, then live-
        #     scale during the heavy compile/test phase of one worker ---------
        for child in forks:
            state = node.exec_node(
                {"vm_id": child.vm_id,
                 "cmd": "mkdir -p /workspace",
                 "idempotency_key": f"init-{child.vm_id}"},
            )
            if not state.get("ok"):
                raise RuntimeError(f"branch init failed on {child.vm_id}")
        heavy = forks[0]
        scaled = heavy.scale(vcpus=8, mem_mib=16384)
        print(f"[4] Heavy compile phase on {heavy.vm_id} -> live vertical scale to "
              f"8 vCPU / 16 GiB (zero reboot): {_fmt(scaled)}")

        # --- 5. 50 ms 3-way Merkle merge -------------------------------------
        merged = client.swarm_run(
            [
                {"name": b["name"], "tier": "kvm", "cmd": b["cmd"]}
                for b in worker_branches
            ],
            mode="merge",
            base_vm=base.vm_id,
            auto_commit=True,
        )
        print(f"[5] 3-way Merkle merge (~50 ms, auto-commit): {_fmt(merged)}")

        # Scale back down — reclaim host RAM instantly via virtio-balloon.
        shrunk = heavy.scale(vcpus=1, mem_mib=2048)
        print(f"[6] Scaled back down to 1 vCPU / 2 GiB: {_fmt(shrunk)}")

        # --- 6. $0/hr HITL freeze before the production action ---------------
        gate = client.gate_propose(
            "deploy.promote",
            "api-gateway",
            {"release": "v1.4.0", "swarm": "langgraph-merkle-swarm"},
            vm_id=base.vm_id,
            idempotency_key=f"deploy-{base.vm_id}",
        )
        status = str(gate.get("status", gate.get("result", "UNKNOWN")))
        print(f"[7] ChronoGate proposal -> {status} (VM frozen at $0.00/hr)")
        if status == "REQUIRE_APPROVAL":
            approval_id = str(gate.get("approval_id", ""))
            approved = client.gate_approve(approval_id)
            print(f"    Human approval (simulated) -> {_fmt(approved)}")

        # --- 7. $0 idle freeze between supersteps: sleep, then ~2 ms wake ----
        t1 = time.perf_counter()
        base.sleep()
        base.wake()
        wake_ms = (time.perf_counter() - t1) * 1000.0
        print(f"[8] Auto-sleep ($0.00/hr) + wake: {wake_ms:.1f} ms wall, $0 wake fee")
    finally:
        for child in forks:
            try:
                child.stop()
            except Exception:
                pass
        base.stop()
        print("Done. Swarm sandboxes stopped.")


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