"""Temporal adapter for ChronoVM.

Provides ``TemporalIdempotentActivity`` — wraps ChronoVM exec and Outbox
dispatch with deterministic workflow + activity idempotency keys so Temporal
retries land exactly once.

Usage::

    from chronovm.adapters.temporal import TemporalIdempotentActivity

    act = TemporalIdempotentActivity(client)

    # In a Temporal activity (idempotent):
    act.execute(vm_id="vm-1", cmd="build",
                workflow_id="wf-1", activity_id="a-1")
    act.dispatch(action_type="payment.process", resource_id="PAY-1",
                 workflow_id="wf-1", activity_id="a-1")
"""

from __future__ import annotations

from typing import Any, Dict, Optional

from chronovm.client import ChronoVMClient

__all__: list[str] = ["TemporalIdempotentActivity"]


class TemporalIdempotentActivity:
    """Deterministic idempotency-key wrapper for ChronoVM activities.

    Temporal guarantees *at-least-once* activity delivery. By deriving a
    stable ChronoVM ``idempotency_key`` from ``(workflow_id, activity_id)``,
    retries become no-ops at the gateway: the exec/outbox layer deduplicates
    by key and returns the cached result.
    """

    def __init__(self, client: ChronoVMClient) -> None:
        self._client = client

    @staticmethod
    def _key(workflow_id: str, activity_id: str, prefix: str) -> str:
        """Build a deterministic, collision-free idempotency key."""
        return f"{prefix}:{workflow_id}:{activity_id}"

    def execute(
        self, *, vm_id: str, cmd: str, workflow_id: str, activity_id: str,
        timeout_secs: Optional[int] = None,
    ) -> Dict[str, Any]:
        """Run a command in ``vm_id`` exactly once across Temporal retries."""
        from chronovm.client import TracksSandbox
        sb = TracksSandbox(self._client, vm_id)
        key = self._key(workflow_id, activity_id, "temporal-exec")
        res = sb.exec(cmd, idempotency_key=key, timeout_secs=timeout_secs)
        return {
            "ok": res.ok,
            "stdout": res.stdout,
            "elapsed_ms": res.elapsed_ms,
            "idempotency_key": key,
            "vm_id": vm_id,
        }

    def dispatch(
        self, *, action_type: str, resource_id: str,
        workflow_id: str, activity_id: str,
        payload: Optional[Dict[str, Any]] = None,
    ) -> Dict[str, Any]:
        """Dispatch an outbox action exactly once across Temporal retries."""
        key = self._key(workflow_id, activity_id, "temporal-outbox")
        return self._client.outbox_dispatch(
            key, action_type, resource_id, payload=payload,
        )

    def replay(self, *, workflow_id: str, activity_id: str) -> Dict[str, Any]:
        """Replay the outbox action for a (workflow, activity) pair, zero side effects."""
        key = self._key(workflow_id, activity_id, "temporal-outbox")
        return self._client.outbox_replay(key)

    def __repr__(self) -> str:
        return f"TemporalIdempotentActivity(base_url={self._client.base_url!r})"