"""Run code in a one-shot microVM sandbox."""

from __future__ import annotations

import re
from collections.abc import Generator
from typing import Any

from dify_plugin import Tool
from dify_plugin.entities.tool import ToolInvokeMessage

from chronovm_client import ChronoVMError, create_sandbox, delete_sandbox, exec_command

CMD_DONE_MARKER = "__CMD_DONE__:"


class RunCodeTool(Tool):
    """Create a microVM, run a command, and delete it automatically."""

    def _invoke(self, tool_parameters: dict[str, Any]) -> Generator[ToolInvokeMessage]:
        api_key = self.runtime.credentials.get("chronovm_api_key", "")
        base_url = self.runtime.credentials.get("chronovm_base_url", "https://chronovm.com")
        command = str(tool_parameters.get("command", "")).strip()

        if not command:
            yield self.create_text_message("Error: command parameter is required.")
            return

        vcpus = _clamp_int(tool_parameters.get("vcpus"), 2, 1, 32)
        memory_mb = _clamp_int(tool_parameters.get("memory_mb"), 2048, 256, 65536)
        template = str(tool_parameters.get("template", "")).strip() or None

        vm_id: str | None = None
        try:
            sandbox = create_sandbox(
                base_url, api_key, template=template, vcpus=vcpus, memory_mb=memory_mb
            )
            vm_id = sandbox.get("vm_id") or sandbox.get("id")
            if not vm_id:
                raise ChronoVMError("Sandbox created but no vm_id returned.")

            result = exec_command(base_url, api_key, vm_id, command)
            daemon = result.get("daemon", {})
            stdout = (
                daemon.get("clean_stdout")
                or daemon.get("stdout")
                or daemon.get("output")
                or result.get("stdout")
                or ""
            )
            stderr = daemon.get("stderr") or result.get("stderr") or ""
            exit_code = daemon.get("exit_code")
            m = re.search(rf"{CMD_DONE_MARKER}(-?\d+)", stdout)
            if m and exit_code is None:
                exit_code = int(m.group(1))
            if exit_code is None:
                exit_code = 0

            stdout_clean = re.sub(rf"{CMD_DONE_MARKER}-?\d+", "", stdout).strip()
            if stderr.strip():
                stdout_clean = (
                    stdout_clean + "\n\nSTDERR:\n" + stderr.strip()
                    if stdout_clean
                    else "STDERR:\n" + stderr.strip()
                )

            yield self.create_text_message(
                f"Exit code: {exit_code}\n\n{stdout_clean}"
                if stdout_clean
                else f"Exit code: {exit_code}\n\n(no output)"
            )
            yield self.create_json_message(
                {"exit_code": exit_code, "stdout": stdout_clean, "vm_id": vm_id}
            )

        except ChronoVMError as exc:
            yield self.create_text_message(f"Error: {exc}")
        finally:
            if vm_id:
                try:
                    delete_sandbox(base_url, api_key, vm_id)
                except ChronoVMError:
                    pass


def _clamp_int(value: Any, default: int, minimum: int, maximum: int) -> int:
    """Parse and clamp an integer parameter."""
    try:
        parsed = int(float(value)) if value is not None else default
        return max(minimum, min(maximum, parsed))
    except (ValueError, TypeError):
        return default