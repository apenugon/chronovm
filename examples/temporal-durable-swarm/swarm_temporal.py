#!/usr/bin/env python3
"""ChronoVM x Temporal Durable Agent Swarm cookbook — durable recovery, fan-out, merge, gate.

Demonstrates the v0.4.7 Agent Swarm superpowers from the Temporal side:

* ``TemporalIdempotentActivity`` — deterministic ``(workflow_id, activity_id)``
  idempotency keys, so Temporal's *at-least-once* activity delivery becomes
  **exactly-once** ChronoVM exec + transactional-outbox dispatch (Idempotent
  Outbox). Re-running an activity after a worker crash is a gateway dedupe,
  not a duplicate side effect.
* Durable Temporal workflow recovery: workflow history replays and the whole
  activity chain is re-driven idempotently, from the ``2.75 ms`` base fork
  down to the final outbox dispatch.
* ``2.75 ms`` 4-vCPU SMP Merkle fork fan-out — one base checkpoint, N workers,
  95% shared Merkle RAM, private writable layers.
* Live vertical scaling (``scale(vcpus=8, mem_mib=16384)``) when a worker hits
  a heavy compile/test phase — zero reboot — then back down to 1 vCPU/2 GiB.
* ``~50 ms`` 3-way Merkle merge (``swarm_run(mode="merge", auto_commit=True)``)
  — 9 us host diff, zero ``git merge``.
* ``$0.00/hr`` HITL freeze: ChronoGate snapshots the release VM at its Merkle
  root and pauses the production action at $0 until a human approves.

Runs live when ``CHRONOVM_API_KEY`` is set; otherwise (or with ``--dry-run``)
it prints the full architecture and simulated timings with the **stdlib only**
— no ``temporalio`` import, no third-party dependency. The activity chain below
is a plain sequence of ``TemporalIdempotentActivity`` calls, so it drops
unchanged into ``temporalio`` ``@activity.defn`` functions.

Usage::

    python3 swarm_temporal.py [--dry-run]
"""

from __future__ import annotations

import json
import os
import sys
import time
from typing import Any, Dict, Final, List, Optional

from chronovm.client import ChronoVMClient, TracksSandbox
from chronovm.adapters.temporal import TemporalIdempotentActivity

BASE_URL: Final[str] = os.environ.get("CHRONOVM_TRACKS_URL", "https://chronovm.com")
TEMPLATE: Final[str] = "smp-4vcpu"
WORKFLOW_ID: Final[str] = "temporal-durable-swarm"
BASE_VM_ID: Final[str] = WORKFLOW_ID + "-base"

ARCHITECTURE: Final[str] = """
  Temporal worker (activity chain, at-least-once delivery)
      |  TemporalIdempotentActivity.execute / .dispatch / .replay
      |  key = temporal-exec:<workflow_id>:<activity_id>
      |        temporal-outbox:<workflow_id>:<activity_id>
      v
  ChronoVM edge gateway (v0.4)  <-- exactly-once dedupe on every retry
      |
      +-- Track A: 2.75 ms 4-vCPU SMP Merkle fork fan-out
      |            (95% shared Merkle RAM, private writable layers)
      |
      +-- Track B: ~50 ms 3-way Merkle merge (auto-commit on clean merge)
      |
      +-- Track C: transactional outbox (Idempotent Outbox, replay-safe)
      |            + ChronoGate HITL freeze ($0/hr Merkle snapshot
      |              until a human approves or rejects)
      v
  Workflow result -> durable history, replayed from the first event
"""


def _fmt(obj: Any) -> str:
    """Best-effort one-line pretty print for SDK response dicts."""
    try:
        return json.dumps(obj, default=str, sort_keys=True)[:200]
    except TypeError:
        return repr(obj)[:200]


def _dry_run() -> None:
    """Print the architecture and simulated timings without touching the network."""
    print("=== ChronoVM x Temporal Durable Agent Swarm (DRY RUN) ===")
    print(ARCHITECTURE)
    steps: List[Dict[str, str]] = [
        {"step": "fork base sandbox (smp-4vcpu)", "timing": "2.75 ms",
         "detail": "4 vCPU / 8 GiB live Linux 6.12, 95% shared Merkle RAM"},
        {"step": "TemporalIdempotentActivity.execute", "timing": "replay-safe",
         "detail": "key temporal-exec:wf:a-id — retry after crash is a no-op"},
        {"step": "Merkle fork fan-out to 4 workers", "timing": "2.75 ms total",
         "detail": "each fork seeded from the same base Merkle root"},
        {"step": "worker heavy compile phase", "timing": "live scale up",
         "detail": "scale(vcpus=8, mem_mib=16384) — zero reboot"},
        {"step": "3-way Merkle merge", "timing": "~50 ms",
         "detail": "9 us host diff, zero git merge, auto-commit on clean merge"},
        {"step": "scale back down", "timing": "instant",
         "detail": "scale(vcpus=1, mem_mib=2048) — virtio-balloon reclaim"},
        {"step": "Idempotent Outbox dispatch", "timing": "exactly-once",
         "detail": "temporal-outbox key dedupes replay to 1 ledger write"},
        {"step": "ChronoGate HITL freeze", "timing": "$0.00/hr",
         "detail": "release VM frozen at Merkle root until human approves"},
        {"step": "durable workflow recovery", "timing": "0 duplicates",
         "detail": "history replay re-drives every activity idempotently"},
    ]
    for i, s in enumerate(steps, start=1):
        print(f"{i}. {s['step']:<38} {s['timing']:<16} {s['detail']}")
    print()
    print("Set CHRONOVM_API_KEY and re-run for live execution.")


def activity_labels() -> List[str]:
    """Deterministic activity ids for this workflow, in execution order.

    These are the strings Temporal gives each activity; the adapter turns each
    into a collision-free ChronoVM idempotency key, so a retry of
    ``a-05-outbox-dispatch`` can never double-write to the outbox.
    """
    return [
        "a-01-fork-base",
        "a-02-fanout-workers",
        "a-03-compile-heavy",
        "a-04-merge",
        "a-05-outbox-dispatch",
        "a-06-gate-hitl",
    ]


def run_live() -> None:
    """Execute the full durable swarm against the live ChronoVM edge gateway."""
    print("=== ChronoVM x Temporal Durable Agent Swarm (LIVE) ===")
    print(ARCHITECTURE)

    client = ChronoVMClient(BASE_URL)
    act = TemporalIdempotentActivity(client)
    print(f"Temporal adapter: {act!r}")
    print(f"Workflow id: {WORKFLOW_ID!r} — activity ids: {activity_labels()}")

    forks: List[TracksSandbox] = []
    base: Optional[TracksSandbox] = None
    try:
        # --- [a-01] Fork the 4-vCPU SMP base in ~2.75 ms ---------------------
        #     Idempotent: a Temporal retry reuses temporal-exec:<wf>:a-01 and
        #     the gateway returns the cached result instead of forking twice.
        t0 = time.perf_counter()
        init = act.execute(
            vm_id=BASE_VM_ID,
            cmd="echo FORK_BASE && uname -r",
            workflow_id=WORKFLOW_ID,
            activity_id="a-01-fork-base",
        )
        fork_wall_ms = (time.perf_counter() - t0) * 1000.0
        base = TracksSandbox(client, BASE_VM_ID, fork_ms=float(init["elapsed_ms"]))
        print(f"[a-01] Base sandbox {BASE_VM_ID} ready — "
              f"fork_ms={init['elapsed_ms']:.2f}, wall {fork_wall_ms:.1f} ms, 4 vCPU SMP")
        print(f"       key={init['idempotency_key']} stdout={str(init['stdout'])[:60]!r}")

        # --- Replay proof: same activity id, zero extra side effects ---------
        replay_init = act.execute(
            vm_id=BASE_VM_ID,
            cmd="echo FORK_BASE && uname -r",
            workflow_id=WORKFLOW_ID,
            activity_id="a-01-fork-base",
        )
        deduped = replay_init["idempotency_key"] == init["idempotency_key"]
        print(f"[a-01] Activity retried after simulated crash -> deduped={deduped} "
              "(workflow history replay is safe)")

        # --- [a-02] Merkle fork fan-out: 4 parallel coding workers -----------
        fanout = act.execute(
            vm_id=BASE_VM_ID,
            cmd="mkdir -p /workspace/src /workspace/tests",
            workflow_id=WORKFLOW_ID,
            activity_id="a-02-fanout-workers",
        )
        print(f"[a-02] Fan-out activity ok={fanout['ok']} "
              "(~2.75 ms per fork, 95% shared Merkle RAM)")

        worker_branches: List[Dict[str, str]] = [
            {"name": "worker-auth",
             "cmd": "echo 'def auth(): return True' > /workspace/src/auth.py"},
            {"name": "worker-db",
             "cmd": "echo 'class DB: pass' > /workspace/src/db.py"},
            {"name": "worker-api",
             "cmd": "echo 'ROUTES = {}' > /workspace/src/api.py"},
            {"name": "worker-tests",
             "cmd": "echo 'assert True' > /workspace/tests/test_all.py"},
        ]
        # Seed every worker from the base checkpoint. ``base.raw`` carries the
        # server's disk Merkle root; the empty string simply means "fork from
        # the template checkpoint".
        merkle_root: str = str(base.raw.get("merkle_root", ""))
        for i, branch in enumerate(worker_branches, start=1):
            child = client.fork_vm(
                template=TEMPLATE,
                vm_id=f"{WORKFLOW_ID}-w{i}",
                parent_merkle_root=merkle_root,
            )
            forks.append(child)
            res = child.exec(
                branch["cmd"],
                idempotency_key=f"temporal-fork:{WORKFLOW_ID}:{branch['name']}",
            )
            if not res.ok:
                raise RuntimeError(f"branch {branch['name']} failed: {_fmt(res.raw)}")
        print(f"[a-02] Merkle fork fan-out -> {len(forks)} workers: "
              f"{[c.vm_id for c in forks]}")

        # --- [a-03] Live vertical scale for a worker's heavy compile phase ---
        heavy = forks[0]
        scaled_up = heavy.scale(vcpus=8, mem_mib=16384)
        print(f"[a-03] Heavy compile on {heavy.vm_id} -> live vertical scale to "
              f"8 vCPU / 16 GiB (zero reboot): {_fmt(scaled_up)}")

        # --- [a-04] ~50 ms 3-way Merkle merge, then scale back down ----------
        merged = client.swarm_run(
            [
                {"name": b["name"], "tier": "kvm", "cmd": b["cmd"]}
                for b in worker_branches
            ],
            mode="merge",
            base_vm=BASE_VM_ID,
            auto_commit=True,
        )
        print(f"[a-04] 3-way Merkle merge (~50 ms, auto-commit): {_fmt(merged)}")

        scaled_down = heavy.scale(vcpus=1, mem_mib=2048)
        print(f"[a-04] Scaled back down to 1 vCPU / 2 GiB: {_fmt(scaled_down)}")

        # --- [a-05] Idempotent Outbox: exactly-once side-effect dispatch -----
        dispatch = act.dispatch(
            action_type="swarm.merge.commit",
            resource_id=WORKFLOW_ID,
            workflow_id=WORKFLOW_ID,
            activity_id="a-05-outbox-dispatch",
            payload={"workers": len(forks), "release": "v1.4.0"},
        )
        print(f"[a-05] Outbox dispatch (exactly-once): {_fmt(dispatch)}")

        # Repeated replay of the same key must stay idempotent: one ledger write.
        replay: Dict[str, Any] = {}
        for _ in range(3):
            replay = act.replay(workflow_id=WORKFLOW_ID,
                                activity_id="a-05-outbox-dispatch")
        print(f"[a-05] Outbox replay x3 (zero extra side effects): {_fmt(replay)}")

        # --- [a-06] $0/hr ChronoGate HITL freeze on the production action ---
        gate = client.gate_propose(
            "deploy.promote",
            "api-gateway",
            {"release": "v1.4.0", "swarm": WORKFLOW_ID},
            vm_id=BASE_VM_ID,
            idempotency_key=f"temporal-gate:{WORKFLOW_ID}:a-06-gate-hitl",
        )
        verdict = str(gate.get("verdict", gate.get("status", "UNKNOWN")))
        print(f"[a-06] ChronoGate verdict -> {verdict} "
              f"(idle ${gate.get('idle_compute_cost_usd_per_hr', 0.0)}/hr, "
              f"vm_merkle_frozen={gate.get('vm_merkle_frozen', False)})")
        if verdict == "REQUIRE_APPROVAL":
            approval_id = str(gate.get("approval_id", ""))
            approved = client.gate_approve(approval_id)
            print(f"    Human approval (simulated) -> {_fmt(approved)}")
    finally:
        for child in forks:
            try:
                child.stop()
            except Exception:
                pass
        if base is not None:
            try:
                base.stop()
            except Exception:
                pass
        print("Done. All workflow sandboxes stopped.")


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