"""LangGraph adapter for ChronoVM.

Provides ``LangGraphSandboxNode`` (tool wrappers for graph nodes) and
``MerkleCheckpoint`` (Merkle checkpoint / fork state helper) so LangGraph
graphs can checkpoint agent state at ChronoVM Merkle roots and fork from them.

Usage::

    from chronovm.adapters.langgraph import LangGraphSandboxNode, MerkleCheckpoint

    node = LangGraphSandboxNode(client)

    def exec_node(state: dict) -> dict:
        out = node.exec_node({"vm_id": state["vm_id"], "cmd": "make test"})
        return {**state, **out}
"""

from __future__ import annotations

from typing import Any, Dict, List, Optional

from chronovm.client import ChronoVMClient, TracksSandbox

__all__: list[str] = ["LangGraphSandboxNode", "MerkleCheckpoint"]


class MerkleCheckpoint:
    """Checkpoint / fork state helper anchored to ChronoVM Merkle roots.

    Captures the current disk Merkle root of a sandbox as an opaque,
    replayable state token that LangGraph can persist between nodes, and
    forks a fresh VM from a captured checkpoint.
    """

    def __init__(self, sandbox: TracksSandbox) -> None:
        self._sandbox = sandbox

    @property
    def vm_id(self) -> str:
        return self._sandbox.vm_id

    def capture(self, label: str) -> Dict[str, Any]:
        """Capture a checkpoint state token (Merkle root + vm_id + label).

        Returns a JSON-serializable dict suitable for LangGraph state.
        """
        result = self._sandbox.exec(
            "sync && cat /proc/self/mountinfo >/dev/null 2>&1 || true",
            idempotency_key=f"ckpt-{label}-{self._sandbox.vm_id}",
        )
        merkle_root = result.merkle_root or self._sandbox.raw.get("merkle_root", "")
        return {
            "kind": "chronovm_merkle_checkpoint",
            "label": label,
            "vm_id": self._sandbox.vm_id,
            "merkle_root": merkle_root,
        }

    def fork(self, *, template: str = "coding-agent",
             from_state: Optional[Dict[str, Any]] = None) -> TracksSandbox:
        """Fork a fresh VM (optionally seeded from a captured checkpoint state)."""
        extra: Dict[str, Any] = {}
        if from_state is not None:
            extra["parent_merkle_root"] = from_state.get("merkle_root", "")
        return self._sandbox.client.fork_vm(template=template, **extra)

    def __repr__(self) -> str:
        return f"MerkleCheckpoint(vm_id={self.vm_id!r})"


class LangGraphSandboxNode:
    """Tool wrappers for use inside LangGraph nodes.

    Each method is a pure ``dict -> dict`` function so it drops straight into
    a LangGraph ``StateGraph`` node. Results carry an ``ok`` flag plus the
    raw ChronoVM response under ``"raw"``.
    """

    def __init__(self, client: ChronoVMClient) -> None:
        self._client = client

    def _sandbox(self, vm_id: str) -> TracksSandbox:
        return TracksSandbox(self._client, vm_id)

    def tool_definitions(self) -> List[Dict[str, Any]]:
        """Return LangGraph tool descriptors (name + description + arg keys)."""
        return [
            {"name": "chronovm_exec",
             "description": "Run a command in a ChronoVM microVM.",
             "args": ["vm_id", "cmd", "idempotency_key"]},
            {"name": "chronovm_wasm_run",
             "description": "Run a Tier 0 ChronoWasm module.",
             "args": ["module", "args", "input_data"]},
            {"name": "chronovm_checkpoint",
             "description": "Capture a Merkle checkpoint of a sandbox.",
             "args": ["vm_id", "label"]},
        ]

    def exec_node(self, state: Dict[str, Any]) -> Dict[str, Any]:
        """Execute ``cmd`` in ``vm_id``; returns ``{ok, stdout, raw, ...state}``."""
        vm_id = str(state.get("vm_id", ""))
        cmd = str(state.get("cmd", ""))
        sb = self._sandbox(vm_id)
        res = sb.exec(
            cmd,
            idempotency_key=state.get("idempotency_key"),
            timeout_secs=state.get("timeout_secs"),
        )
        return {**state, "ok": res.ok, "stdout": res.stdout,
                "elapsed_ms": res.elapsed_ms, "raw": res.raw}

    def wasm_node(self, state: Dict[str, Any]) -> Dict[str, Any]:
        """Run a Wasm module; returns ``{ok, raw, ...state}``."""
        raw = self._client.wasm_run(
            module=str(state.get("module", "")),
            args=state.get("args"),
            input_data=state.get("input_data"),
            fuel_limit=state.get("fuel_limit"),
            capabilities=state.get("capabilities"),
        )
        return {**state, "ok": bool(raw.get("ok", False)), "raw": raw}

    def checkpoint_node(self, state: Dict[str, Any]) -> Dict[str, Any]:
        """Capture a Merkle checkpoint; returns ``{ok, checkpoint, ...state}``."""
        vm_id = str(state.get("vm_id", ""))
        label = str(state.get("label", "graph"))
        cp = MerkleCheckpoint(self._sandbox(vm_id))
        return {**state, "ok": True, "checkpoint": cp.capture(label)}

    def __repr__(self) -> str:
        return f"LangGraphSandboxNode(base_url={self._client.base_url!r})"