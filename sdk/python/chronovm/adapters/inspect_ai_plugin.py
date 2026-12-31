"""Inspect AI entry-point plugin for ChronoVM (``--sandbox chronovm``).

Registered under ``[project.entry-points."inspect_ai"]`` in ``pyproject.toml`` so
any user with ``pip install chronovm inspect-ai`` can run evaluations directly::

    export CHRONOVM_API_KEY="cvm_..."
    inspect eval my_eval.py --sandbox chronovm

Imports ``inspect_ai`` lazily so ``chronovm`` retains zero runtime dependencies
when ``inspect-ai`` is not installed.
"""

from __future__ import annotations

import asyncio
import base64
import os
import shlex
from typing import Any, Mapping

from chronovm.adapters.inspect_ai import InspectAISandboxAdapter
from chronovm.client import ChronoVMClient

__all__: list[str] = ["build_inspect_sandbox_class", "ChronoVMInspectSandbox"]


def _format_exec_command(
    cmd: list[str],
    *,
    input_data: str | bytes | None = None,
    cwd: str | None = None,
    env: Mapping[str, str] | None = None,
) -> str:
    """Build a safe POSIX shell invocation with optional env, cwd, and stdin."""
    parts: list[str] = []
    if cwd:
        parts.append(f"cd {shlex.quote(cwd)}")
    env_prefix = ""
    if env:
        env_prefix = (
            " ".join(f"{k}={shlex.quote(str(v))}" for k, v in env.items()) + " "
        )
    cmd_str = env_prefix + " ".join(shlex.quote(str(c)) for c in cmd)
    if input_data is not None:
        raw = input_data.encode("utf-8") if isinstance(input_data, str) else input_data
        b64 = base64.b64encode(raw).decode("ascii")
        cmd_str = f"printf %s {shlex.quote(b64)} | base64 -d | ({cmd_str})"
    parts.append(cmd_str)
    return " && ".join(parts)


def build_inspect_sandbox_class(inspect_util: Any) -> Any:
    """Create and register the ``@sandboxenv(name="chronovm")`` class."""
    SandboxEnvironment: Any = inspect_util.SandboxEnvironment
    ExecResult: Any = inspect_util.ExecResult
    sandboxenv: Any = inspect_util.sandboxenv

    @sandboxenv(name="chronovm")
    class ChronoVMInspectSandbox(SandboxEnvironment):  # type: ignore[misc]
        """Hardware-isolated bare-metal Zen 5 Linux 6.12 KVM sandbox for Inspect AI."""

        def __init__(self, adapter: InspectAISandboxAdapter) -> None:
            self._adapter = adapter

        @property
        def vm_id(self) -> str | None:
            return self._adapter.vm_id

        @classmethod
        async def sample_init(
            cls,
            task_name: str,
            config: Any,
            metadata: dict[str, str],
        ) -> dict[str, Any]:
            base_url = os.environ.get("CHRONOVM_URL", "https://chronovm.com")
            api_key = os.environ.get("CHRONOVM_API_KEY", "")
            client = ChronoVMClient(base_url=base_url, api_key=api_key)
            template = str(metadata.get("chronovm_template", "base"))
            vcpus = int(metadata.get("chronovm_cpus", "4"))
            memory_mb = int(metadata.get("chronovm_memory_mb", "4096"))
            adapter = await asyncio.to_thread(
                InspectAISandboxAdapter.sample_init,
                client,
                template=template,
                vcpus=vcpus,
                memory_mb=memory_mb,
            )
            return {"default": cls(adapter)}

        @classmethod
        async def sample_cleanup(
            cls,
            task_name: str,
            config: Any,
            environments: dict[str, Any],
            interrupted: bool,
        ) -> None:
            for env_obj in environments.values():
                if isinstance(env_obj, cls):
                    await asyncio.to_thread(env_obj._adapter.sample_cleanup)

        async def exec(
            self,
            cmd: list[str],
            input: str | bytes | None = None,
            cwd: str | None = None,
            env: dict[str, str] | None = None,
            user: str | None = None,
            timeout: int | None = None,
            timeout_retry: bool = True,
        ) -> Any:
            shell_cmd = _format_exec_command(cmd, input_data=input, cwd=cwd, env=env)
            timeout_secs = int(timeout) if timeout is not None else 60
            res = await asyncio.to_thread(
                self._adapter.exec, shell_cmd, timeout_secs=timeout_secs
            )
            return ExecResult(
                success=bool(res["success"]),
                returncode=int(res["returncode"]),
                stdout=str(res["stdout"]),
                stderr=str(res["stderr"]),
            )

        async def write_file(self, file: str, contents: str | bytes) -> None:
            raw = contents.encode("utf-8") if isinstance(contents, str) else contents
            b64 = base64.b64encode(raw).decode("ascii")
            q_path = shlex.quote(file)
            q_b64 = shlex.quote(b64)
            res = await asyncio.to_thread(
                self._adapter.exec,
                f"mkdir -p \"$(dirname {q_path})\" && printf %s {q_b64} | base64 -d > {q_path}",
            )
            if not res["success"]:
                raise RuntimeError(f"write_file({file!r}) failed: {res['stderr']}")

        async def read_file(self, file: str, text: bool = True) -> str | bytes:
            q_path = shlex.quote(file)
            res = await asyncio.to_thread(
                self._adapter.exec,
                f"base64 < {q_path} | tr -d '\\n'",
            )
            if not res["success"]:
                raise FileNotFoundError(f"read_file({file!r}) failed: {res['stderr']}")
            raw = base64.b64decode(res["stdout"].strip())
            return raw.decode("utf-8") if text else raw

    return ChronoVMInspectSandbox


ChronoVMInspectSandbox: Any = None
try:
    import inspect_ai.util as _inspect_util  # type: ignore[import-not-found]
except ImportError:
    _inspect_util = None

if _inspect_util is not None:
    ChronoVMInspectSandbox = build_inspect_sandbox_class(_inspect_util)
