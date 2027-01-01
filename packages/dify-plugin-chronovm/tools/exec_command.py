"""Execute a command in an existing sandbox."""

from __future__ import annotations

import re
from collections.abc import Generator
from typing import Any

from dify_plugin import Tool
from dify_plugin.entities.tool import ToolInvokeMessage

from chronovm_client import ChronoVMError, exec_command

CMD_DONE_MARKER = "__CMD_DONE__:"


class ExecCommandTool(Tool):
    """Run a shell or Python command in an existing sandbox."""

    def _invoke(self, tool_parameters: dict[str, Any]) -> Generator[ToolInvokeMessage]:
        api_key = self.runtime.credentials.get("chronovm_api_key", "")
        base_url = self.runtime.credentials.get("chronovm_base_url", "https://chronovm.com")
        vm_id = str(tool_parameters.get("vm_id", "")).strip()
        command = str(tool_parameters.get("command", "")).strip()

        if not vm_id:
            yield self.create_text_message("Error: vm_id parameter is required.")
            return
        if not command:
            yield self.create_text_message("Error: command parameter is required.")
            return

        try:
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