"""OpenAI Agents SDK function-tool adapter for ChronoVM.

Provides ``OpenAIAgentsToolkit`` — OpenAI function tool definitions plus an
idempotent, auto-sleeping dispatcher for the ChronoVM edge gateway.

Usage::

    from chronovm import ChronoVMClient
    from chronovm.adapters.openai_agents import OpenAIAgentsToolkit

    kit = OpenAIAgentsToolkit(client)
    tools = kit.tool_definitions()          # pass to the OpenAI Agents SDK

    out = kit.dispatch("chronovm_exec", {"vm_id": "...", "cmd": "echo hi",
                                         "idempotency_key": "k1"})
"""

from __future__ import annotations

from typing import Any, Dict, List, Optional

from chronovm.client import ChronoVMClient

__all__: list[str] = ["OpenAIAgentsToolkit"]


class OpenAIAgentsToolkit:
    """OpenAI function-tool definitions with idempotent exec + auto-sleep.

    ``chronovm_exec`` is idempotent when given an ``idempotency_key`` and
    supports automatic sleep/wake: when ``auto_sleep`` is true, a sleeping VM
    is woken transparently before the command runs.
    """

    def __init__(self, client: ChronoVMClient, *, auto_sleep: bool = True) -> None:
        self._client = client
        self._auto_sleep: bool = auto_sleep

    def tool_definitions(self) -> List[Dict[str, Any]]:
        """Return OpenAI function-tool definition list (Chat Completions / Agents SDK)."""
        return [
            {
                "type": "function",
                "function": {
                    "name": "chronovm_exec",
                    "description": (
                        "Execute a shell command in a ChronoVM KVM microVM. "
                        "Idempotent with idempotency_key; auto-sleeps/wakes the VM."
                    ),
                    "parameters": {
                        "type": "object",
                        "properties": {
                            "vm_id": {"type": "string", "description": "Target VM ID."},
                            "cmd": {"type": "string", "description": "Shell command."},
                            "idempotency_key": {
                                "type": "string",
                                "description": "Replay-safe dedup key.",
                            },
                            "timeout_secs": {"type": "integer"},
                            "auto_sleep": {
                                "type": "boolean",
                                "description": "Wake the VM first if it is sleeping.",
                            },
                        },
                        "required": ["vm_id", "cmd"],
                    },
                },
            },
            {
                "type": "function",
                "function": {
                    "name": "chronovm_wasm_run",
                    "description": "Run a Tier 0 ChronoWasm module (fuel-metered, sub-ms).",
                    "parameters": {
                        "type": "object",
                        "properties": {
                            "module": {"type": "string"},
                            "args": {"type": "array", "items": {}},
                            "input_data": {"type": "object"},
                            "fuel_limit": {"type": "integer"},
                            "capabilities": {
                                "type": "array",
                                "items": {"type": "string"},
                            },
                        },
                        "required": ["module"],
                    },
                },
            },
            {
                "type": "function",
                "function": {
                    "name": "chronovm_execute",
                    "description": (
                        "Heterogeneous router: auto-selects Tier 0 Wasm or Tier 1 KVM "
                        "with post-condition checks and a signed receipt."
                    ),
                    "parameters": {
                        "type": "object",
                        "properties": {
                            "tier": {"type": "string", "enum": ["auto", "wasm", "kvm"]},
                            "cmd": {"type": "string"},
                            "module": {"type": "string"},
                            "args": {"type": "array", "items": {}},
                            "input_data": {"type": "object"},
                            "idempotency_key": {"type": "string"},
                            "post_conditions": {"type": "object"},
                            "vm_id": {"type": "string"},
                        },
                        "required": [],
                    },
                },
            },
            {
                "type": "function",
                "function": {
                    "name": "chronovm_swarm_run",
                    "description": "Fan out tasks across workers (race / merge / quorum).",
                    "parameters": {
                        "type": "object",
                        "properties": {
                            "tasks": {
                                "type": "array",
                                "items": {
                                    "type": "object",
                                    "properties": {
                                        "name": {"type": "string"},
                                        "tier": {"type": "string", "enum": ["wasm", "kvm"]},
                                        "cmd": {"type": "string"},
                                        "module": {"type": "string"},
                                        "args": {"type": "array", "items": {}},
                                    },
                                    "required": ["name", "tier"],
                                },
                            },
                            "mode": {
                                "type": "string",
                                "enum": ["race", "merge", "quorum"],
                            },
                            "base_vm": {"type": "string"},
                            "auto_commit": {"type": "boolean"},
                            "quorum_threshold": {"type": "integer"},
                        },
                        "required": ["tasks"],
                    },
                },
            },
            {
                "type": "function",
                "function": {
                    "name": "chronovm_gate_propose",
                    "description": "Propose a business action through ChronoGate policy.",
                    "parameters": {
                        "type": "object",
                        "properties": {
                            "action_type": {"type": "string"},
                            "resource_id": {"type": "string"},
                            "params": {"type": "object"},
                            "vm_id": {"type": "string"},
                            "idempotency_key": {"type": "string"},
                        },
                        "required": ["action_type", "resource_id", "params"],
                    },
                },
            },
        ]

    def dispatch(self, name: str, arguments: Dict[str, Any]) -> Dict[str, Any]:
        """Dispatch one OpenAI function-tool call.

        ``chronovm_exec`` honours ``idempotency_key`` and (when ``auto_sleep``
        is enabled, or the call passes ``auto_sleep=true``) transparently wakes
        a sleeping VM before running the command.
        """
        try:
            if name == "chronovm_exec":
                vm_id = str(arguments["vm_id"])
                from chronovm.client import TracksSandbox
                sb = TracksSandbox(self._client, vm_id)
                auto_sleep = bool(arguments.get("auto_sleep", self._auto_sleep))
                if auto_sleep:
                    self._ensure_awake(sb)
                result = sb.exec(
                    str(arguments["cmd"]),
                    idempotency_key=arguments.get("idempotency_key"),
                    timeout_secs=arguments.get("timeout_secs"),
                )
                return {"ok": result.ok, "stdout": result.stdout,
                        "elapsed_ms": result.elapsed_ms, "vm_id": vm_id}
            elif name == "chronovm_wasm_run":
                return self._client.wasm_run(
                    module=str(arguments.get("module", "")),
                    args=arguments.get("args"),
                    input_data=arguments.get("input_data"),
                    fuel_limit=arguments.get("fuel_limit"),
                    capabilities=arguments.get("capabilities"),
                )
            elif name == "chronovm_execute":
                return self._client.execute(
                    tier=str(arguments.get("tier", "auto")),
                    cmd=arguments.get("cmd"),
                    module=arguments.get("module"),
                    args=arguments.get("args"),
                    input_data=arguments.get("input_data"),
                    idempotency_key=arguments.get("idempotency_key"),
                    post_conditions=arguments.get("post_conditions"),
                    vm_id=arguments.get("vm_id"),
                )
            elif name == "chronovm_swarm_run":
                mode: str = str(arguments.get("mode", "race"))
                tasks = arguments.get("tasks", [])
                threshold: Optional[int] = arguments.get("quorum_threshold")
                threshold_int: Optional[int] = int(threshold) if threshold is not None else None
                return self._client.swarm_run(
                    tasks,
                    mode=mode,
                    base_vm=arguments.get("base_vm"),
                    auto_commit=bool(arguments.get("auto_commit", False)),
                    quorum_threshold=threshold_int,
                )
            elif name == "chronovm_gate_propose":
                return self._client.gate_propose(
                    str(arguments["action_type"]),
                    str(arguments["resource_id"]),
                    arguments.get("params", {}),
                    vm_id=arguments.get("vm_id"),
                    idempotency_key=arguments.get("idempotency_key"),
                )
            else:
                return {"ok": False, "error": f"Unknown tool: {name}"}
        except Exception as exc:
            return {"ok": False, "error": str(exc)}

    def _ensure_awake(self, sb: Any) -> None:
        """Wake the sandbox if its last known state was sleeping (idempotent)."""
        try:
            state = sb.raw.get("status")
            if state == "sleeping":
                sb.wake()
                sb.raw["status"] = "running"
        except Exception:
            pass