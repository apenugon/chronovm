"""Manage sandbox lifecycle actions."""

from __future__ import annotations

from collections.abc import Generator
from typing import Any

from dify_plugin import Tool
from dify_plugin.entities.tool import ToolInvokeMessage

from chronovm_client import (
    ChronoVMError,
    checkpoint_sandbox,
    delete_sandbox,
    sleep_sandbox,
    wake_sandbox,
)

VALID_ACTIONS = {"checkpoint", "sleep", "wake", "delete"}


class ManageSandboxTool(Tool):
    """Perform lifecycle actions on a sandbox: checkpoint, sleep, wake, delete."""

    def _invoke(self, tool_parameters: dict[str, Any]) -> Generator[ToolInvokeMessage]:
        api_key = self.runtime.credentials.get("chronovm_api_key", "")
        base_url = self.runtime.credentials.get("chronovm_base_url", "https://chronovm.com")
        vm_id = str(tool_parameters.get("vm_id", "")).strip()
        action = str(tool_parameters.get("action", "")).strip().lower()
        checkpoint_name = str(tool_parameters.get("checkpoint_name", "")).strip() or None

        if not vm_id:
            yield self.create_text_message("Error: vm_id parameter is required.")
            return
        if action not in VALID_ACTIONS:
            yield self.create_text_message(
                f"Error: action must be one of {', '.join(sorted(VALID_ACTIONS))}."
            )
            return

        try:
            if action == "checkpoint":
                result = checkpoint_sandbox(base_url, api_key, vm_id, name=checkpoint_name)
                checkpoint_id = (
                    result.get("checkpoint_id")
                    or result.get("ckpt_id")
                    or result.get("daemon", {}).get("ckpt_id")
                )
                yield self.create_text_message(
                    f"Checkpoint created: {checkpoint_id or 'success'}"
                )
                yield self.create_json_message({"action": action, "vm_id": vm_id, **result})

            elif action == "sleep":
                result = sleep_sandbox(base_url, api_key, vm_id)
                yield self.create_text_message(f"Sandbox {vm_id} is now sleeping at $0/hr.")
                yield self.create_json_message({"action": action, "vm_id": vm_id, **result})

            elif action == "wake":
                result = wake_sandbox(base_url, api_key, vm_id)
                yield self.create_text_message(f"Sandbox {vm_id} is now awake.")
                yield self.create_json_message({"action": action, "vm_id": vm_id, **result})

            elif action == "delete":
                delete_sandbox(base_url, api_key, vm_id)
                yield self.create_text_message(f"Sandbox {vm_id} deleted.")
                yield self.create_json_message({"action": action, "vm_id": vm_id, "deleted": True})

        except ChronoVMError as exc:
            yield self.create_text_message(f"Error: {exc}")