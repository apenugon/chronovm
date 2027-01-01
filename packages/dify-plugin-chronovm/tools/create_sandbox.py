"""Create a persistent microVM sandbox."""

from __future__ import annotations

from collections.abc import Generator
from typing import Any

from dify_plugin import Tool
from dify_plugin.entities.tool import ToolInvokeMessage

from chronovm_client import ChronoVMError, create_sandbox


class CreateSandboxTool(Tool):
    """Create a persistent microVM and return its vm_id."""

    def _invoke(self, tool_parameters: dict[str, Any]) -> Generator[ToolInvokeMessage]:
        api_key = self.runtime.credentials.get("chronovm_api_key", "")
        base_url = self.runtime.credentials.get("chronovm_base_url", "https://chronovm.com")

        vcpus = _clamp_int(tool_parameters.get("vcpus"), 2, 1, 32)
        memory_mb = _clamp_int(tool_parameters.get("memory_mb"), 2048, 256, 65536)
        template = str(tool_parameters.get("template", "")).strip() or None

        try:
            sandbox = create_sandbox(
                base_url, api_key, template=template, vcpus=vcpus, memory_mb=memory_mb
            )
            vm_id = sandbox.get("vm_id") or sandbox.get("id")
            if not vm_id:
                raise ChronoVMError("Sandbox created but no vm_id returned.")

            yield self.create_text_message(f"Sandbox created: {vm_id}")
            yield self.create_json_message({"vm_id": vm_id, **sandbox})

        except ChronoVMError as exc:
            yield self.create_text_message(f"Error: {exc}")


def _clamp_int(value: Any, default: int, minimum: int, maximum: int) -> int:
    """Parse and clamp an integer parameter."""
    try:
        parsed = int(float(value)) if value is not None else default
        return max(minimum, min(maximum, parsed))
    except (ValueError, TypeError):
        return default