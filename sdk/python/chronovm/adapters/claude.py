"""Anthropic Claude tool-use adapter for ChronoVM.

Provides ``ClaudeAgentToolkit`` — a drop-in bridge between the Claude
Messages API tool-use loop and the ChronoVM Tracks A/B/C edge gateway.

Usage::

    from chronovm import ChronoVMClient
    from chronovm.adapters.claude import ClaudeAgentToolkit

    client = ChronoVMClient()
    kit = ClaudeAgentToolkit(client)

    tools = kit.tool_schemas()  # pass to messages.create(tools=...)

    # For each tool_use block in the response:
    result = kit.handle_tool_use("chronovm_wasm_run", {"module": "add", "args": [1, 2]})
"""

from __future__ import annotations

from typing import Any, Dict, List

from chronovm.client import ChronoVMClient

__all__: list[str] = ["ClaudeAgentToolkit"]


class ClaudeAgentToolkit:
    """Anthropic tool schemas + handle_tool_use routing.

    Supported tools:
      chronovm_wasm_run  — Tier 0 Wasm (sub-ms, fuel-metered)
      chronovm_exec      — Tier 1 KVM exec (idempotent)
      chronovm_gate_propose — ChronoGate HITL proposal
      chronovm_gate_approve — approve a pending HITL action
      chronovm_gate_reject  — reject a pending HITL action
    """

    def __init__(self, client: ChronoVMClient) -> None:
        self._client = client

    def tool_schemas(self) -> List[Dict[str, Any]]:
        """Return Anthropic Messages API tool-use schema list."""
        return [
            {
                "name": "chronovm_wasm_run",
                "description": (
                    "Run a Tier 0 ChronoWasm module in the sandboxed WASM runtime "
                    "(sub-millisecond, fuel-metered, no syscalls beyond capabilities)."
                ),
                "input_schema": {
                    "type": "object",
                    "properties": {
                        "module": {
                            "type": "string",
                            "description": "Built-in module name or base64-encoded custom Wasm.",
                        },
                        "args": {
                            "type": "array",
                            "items": {},
                            "description": "Positional arguments for the module.",
                        },
                        "input_data": {
                            "type": "object",
                            "description": "JSON input payload (passed via capabilities).",
                        },
                        "fuel_limit": {
                            "type": "integer",
                            "description": "Fuel limit (default 1_000_000).",
                        },
                        "capabilities": {
                            "type": "array",
                            "items": {"type": "string"},
                            "description": "Granted capabilities (e.g. 'net', 'input.read').",
                        },
                    },
                    "required": ["module"],
                },
            },
            {
                "name": "chronovm_exec",
                "description": (
                    "Execute a shell command inside a ChronoVM KVM microVM "
                    "(idempotent — supply idempotency_key to deduplicate retries)."
                ),
                "input_schema": {
                    "type": "object",
                    "properties": {
                        "vm_id": {"type": "string", "description": "Target VM ID."},
                        "cmd": {"type": "string", "description": "Shell command."},
                        "idempotency_key": {
                            "type": "string",
                            "description": "Dedup key for replay-safe execution.",
                        },
                        "timeout_secs": {
                            "type": "integer",
                            "description": "Command timeout in seconds.",
                        },
                    },
                    "required": ["vm_id", "cmd"],
                },
            },
            {
                "name": "chronovm_gate_propose",
                "description": (
                    "Propose a business action through the ChronoGate policy engine. "
                    "Returns ALLOW (committed), DENY (403), or REQUIRE_APPROVAL (HITL freeze)."
                ),
                "input_schema": {
                    "type": "object",
                    "properties": {
                        "action_type": {"type": "string", "description": "e.g. 'erp.modify_order'."},
                        "resource_id": {"type": "string", "description": "Target resource ID."},
                        "params": {"type": "object", "description": "Action parameters."},
                        "vm_id": {
                            "type": "string",
                            "description": "VM to freeze on REQUIRE_APPROVAL (optional).",
                        },
                        "idempotency_key": {"type": "string"},
                    },
                    "required": ["action_type", "resource_id", "params"],
                },
            },
            {
                "name": "chronovm_gate_approve",
                "description": "Approve a pending HITL action and resume the frozen VM.",
                "input_schema": {
                    "type": "object",
                    "properties": {
                        "approval_id": {"type": "string", "description": "The appr-* ID."},
                    },
                    "required": ["approval_id"],
                },
            },
            {
                "name": "chronovm_gate_reject",
                "description": "Reject a pending HITL action.",
                "input_schema": {
                    "type": "object",
                    "properties": {
                        "approval_id": {"type": "string", "description": "The appr-* ID."},
                    },
                    "required": ["approval_id"],
                },
            },
        ]

    def handle_tool_use(self, name: str, tool_input: Dict[str, Any]) -> Dict[str, Any]:
        """Route a Claude tool_use block to the appropriate ChronoVM endpoint.

        Returns the raw JSON response dict (or an error dict on failure).
        """
        try:
            if name == "chronovm_wasm_run":
                return self._client.wasm_run(
                    module=str(tool_input.get("module", "")),
                    args=tool_input.get("args"),
                    input_data=tool_input.get("input_data"),
                    fuel_limit=tool_input.get("fuel_limit"),
                    capabilities=tool_input.get("capabilities"),
                )
            elif name == "chronovm_exec":
                vm_id = str(tool_input["vm_id"])
                # Build a lightweight TracksSandbox without re-forking
                from chronovm.client import TracksSandbox
                sb = TracksSandbox(self._client, vm_id)
                result = sb.exec(
                    str(tool_input["cmd"]),
                    idempotency_key=tool_input.get("idempotency_key"),
                    timeout_secs=tool_input.get("timeout_secs"),
                )
                return {"ok": result.ok, "stdout": result.stdout, "elapsed_ms": result.elapsed_ms}
            elif name == "chronovm_gate_propose":
                return self._client.gate_propose(
                    str(tool_input["action_type"]),
                    str(tool_input["resource_id"]),
                    tool_input.get("params", {}),
                    vm_id=tool_input.get("vm_id"),
                    idempotency_key=tool_input.get("idempotency_key"),
                )
            elif name == "chronovm_gate_approve":
                return self._client.gate_approve(str(tool_input["approval_id"]))
            elif name == "chronovm_gate_reject":
                return self._client.gate_reject(str(tool_input["approval_id"]))
            else:
                return {"ok": False, "error": f"Unknown tool: {name}"}
        except Exception as exc:
            return {"ok": False, "error": str(exc)}