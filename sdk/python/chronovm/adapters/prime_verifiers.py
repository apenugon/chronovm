"""Prime Intellect ``verifiers`` v1 custom runtime backend for ChronoVM.

Implements ``verifiers.v1.runtimes.base.RuntimeBackend`` with native Merkle CoW
memory & filesystem snapshots (``SUPPORTS_MEMORY_SNAPSHOTS = True``), designed
for parallel RLVR / GRPO trajectory rollouts on bare-metal AMD Zen 5 Linux 6.12
KVM microVMs.

Usage in a ``verifiers`` v1 environment config (TOML)::

    [env.agent.runtime]
    type = "custom"
    import_path = "chronovm.adapters.prime_verifiers.ChronoVMBackend"
    region = "us-east-1"
    vcpus = 4
    memory_mb = 4096

Or directly in Python::

    from verifiers.v1.configs.runtime import CustomRuntimeConfig
    from verifiers.v1.runtimes import provision_backend

    cfg = CustomRuntimeConfig(
        import_path="chronovm.adapters.prime_verifiers.ChronoVMBackend",
        region="us-east-1",
    )
    async with provision_backend(cfg) as backend:
        rt = backend.bind()
        res = await rt.run(["python3", "-c", "print('hello from KVM')"], {})
        snap = await backend.snapshot()

Imports ``verifiers`` lazily so ``chronovm`` retains zero runtime dependencies
when ``verifiers`` is not installed.
"""

from __future__ import annotations

import asyncio
import base64
import importlib
import os
import shlex
import uuid
from collections.abc import AsyncIterator, Callable, Mapping
from typing import Any, ClassVar

from chronovm.client import ChronoVMClient, ChronoVMHTTPError

__all__: list[str] = [
    "ChronoVMConfig",
    "ChronoVMRuntimeInfo",
    "ChronoVMProcess",
    "ChronoVMBackend",
    "build_verifiers_backend",
    "format_argv_command",
]


def format_argv_command(
    argv: list[str],
    *,
    env: Mapping[str, str] | None = None,
    workdir: str | None = None,
    user: str | None = None,
) -> str:
    """Format an argv list into a safe POSIX shell invocation."""
    parts: list[str] = []
    if workdir:
        parts.append(f"mkdir -p {shlex.quote(workdir)} && cd {shlex.quote(workdir)}")
    env_prefix = ""
    if env:
        env_prefix = (
            " ".join(f"{k}={shlex.quote(str(v))}" for k, v in env.items()) + " "
        )
    cmd_str = env_prefix + " ".join(shlex.quote(str(arg)) for arg in argv)
    if user:
        cmd_str = f"su -s /bin/sh {shlex.quote(user)} -c {shlex.quote(cmd_str)}"
    parts.append(cmd_str)
    return " && ".join(parts)


def _extract_exec_fields(raw: dict[str, Any]) -> tuple[int, str, str]:
    """Normalize ChronoVM ``/edge/v1/sandboxes/{id}/exec`` daemon response."""
    daemon_raw = raw.get("daemon")
    daemon: dict[str, Any] = daemon_raw if isinstance(daemon_raw, dict) else raw
    exit_code = int(daemon.get("exit_code", raw.get("exit_code", 0)))
    stdout = str(
        daemon.get("clean_stdout")
        if daemon.get("clean_stdout") is not None
        else daemon.get("stdout", raw.get("stdout", ""))
    )
    stderr = str(daemon.get("stderr", raw.get("stderr", "")))
    return exit_code, stdout, stderr


def build_verifiers_backend(
    base_mod: Any,
    custom_mod: Any,
    config_mod: Any,
    errors_mod: Any,
) -> tuple[Any, Any, Any, Any]:
    """Construct ``(ChronoVMConfig, ChronoVMRuntimeInfo, ChronoVMProcess, ChronoVMBackend)``."""
    CustomRuntimeConfig: Any = config_mod.CustomRuntimeConfig
    CustomRuntimeInfo: Any = custom_mod.CustomRuntimeInfo
    RuntimeBackend: Any = base_mod.RuntimeBackend
    RuntimeProcess: Any = base_mod.RuntimeProcess
    ProgramResult: Any = base_mod.ProgramResult
    Snapshot: Any = base_mod.Snapshot
    SandboxError: Any = errors_mod.SandboxError

    class ChronoVMConfig(CustomRuntimeConfig):  # type: ignore[misc]
        """Typed configuration for the ChronoVM bare-metal KVM microVM backend."""

        import_path: str = "chronovm.adapters.prime_verifiers.ChronoVMBackend"
        base_url: str = "https://chronovm.com"
        region: str = "us-east-1"
        template: str = "base"
        image: str = ""
        workdir: str = "/workspace"
        vcpus: int = 4
        memory_mb: int = 4096
        snapshot_id: str | None = None
        timeout: int = 120

    class ChronoVMRuntimeInfo(CustomRuntimeInfo):  # type: ignore[misc]
        """Resolved runtime metadata for a live ChronoVM microVM."""

        import_path: str = "chronovm.adapters.prime_verifiers.ChronoVMBackend"
        region: str = "us-east-1"
        template: str = "base"
        snapshot_id: str | None = None

    class ChronoVMProcess(RuntimeProcess):  # type: ignore[misc]
        """Async process handle backed by ChronoVM's remote microVM exec endpoint."""

        def __init__(self, task: asyncio.Task[tuple[int, bytes, bytes]]) -> None:
            self._task = task
            self._exit_code: int | None = None
            self._stdout_done = False
            self._stderr_done = False

        @property
        def stdout(self) -> AsyncIterator[bytes]:
            async def _gen() -> AsyncIterator[bytes]:
                if self._stdout_done:
                    return
                self._stdout_done = True
                code, out_b, _ = await self._task
                self._exit_code = code
                if out_b:
                    yield out_b

            return _gen()

        @property
        def stderr(self) -> AsyncIterator[bytes]:
            async def _gen() -> AsyncIterator[bytes]:
                if self._stderr_done:
                    return
                self._stderr_done = True
                code, _, err_b = await self._task
                self._exit_code = code
                if err_b:
                    yield err_b

            return _gen()

        async def write(self, data: bytes) -> None:
            # Blocking HTTP exec does not expose a live stdin pipe after launch.
            return None

        async def wait(self) -> int:
            code, _, _ = await self._task
            self._exit_code = code
            return code

        async def poll(self) -> int | None:
            if self._exit_code is not None:
                return self._exit_code
            if self._task.done() and not self._task.cancelled():
                code, _, _ = self._task.result()
                self._exit_code = code
                return code
            return None

        async def terminate(self) -> None:
            if not self._task.done():
                self._task.cancel()

        async def kill(self) -> None:
            if not self._task.done():
                self._task.cancel()

    class ChronoVMBackend(RuntimeBackend):  # type: ignore[misc]
        """Bare-metal AMD Zen 5 Linux 6.12 KVM microVM runtime backend for ``verifiers`` v1.

        Supports full-state Merkle CoW memory & disk snapshots (``SUPPORTS_MEMORY_SNAPSHOTS``)
        so parallel RLVR / GRPO rollouts can branch from one warm environment in ~11 ms.
        """

        is_local: bool = False
        SUPPORTS_TASK_IMAGES: ClassVar[bool] = True
        SUPPORTS_USER_SWITCHING: ClassVar[bool] = False
        SUPPORTS_STOP_CONFIRMATION: ClassVar[bool] = True
        SUPPORTS_MEMORY_LIMIT: ClassVar[bool] = True
        SUPPORTS_DISK_LIMIT: ClassVar[bool] = False
        SUPPORTS_COMPOSE: ClassVar[bool] = False
        SUPPORTS_MEMORY_SNAPSHOTS: ClassVar[bool] = True
        config_class: ClassVar[type[Any]] = ChronoVMConfig

        def __init__(
            self,
            config: ChronoVMConfig,
            name: str | None = None,
            *,
            client: ChronoVMClient | None = None,
        ) -> None:
            super().__init__(name)
            self.config: ChronoVMConfig = config
            base_url = os.environ.get("CHRONOVM_URL", config.base_url)
            api_key = os.environ.get("CHRONOVM_API_KEY", "")
            self._client: ChronoVMClient = client or ChronoVMClient(
                base_url=base_url,
                api_key=api_key,
                timeout=config.timeout,
            )
            self._vm_id: str | None = None
            self.info = ChronoVMRuntimeInfo(
                id=None,
                import_path=config.import_path,
                region=config.region,
                template=config.snapshot_id or config.image or config.template,
                snapshot_id=config.snapshot_id,
            )

        @property
        def vm_id(self) -> str | None:
            return self._vm_id

        def _require_vm_id(self) -> str:
            if not self._vm_id:
                raise SandboxError("ChronoVMBackend has not been started yet")
            return self._vm_id

        def _merged_env(
            self, runtime: Any, env: Mapping[str, str] | None
        ) -> dict[str, str]:
            merged: dict[str, str] = {}
            rt_env = getattr(runtime, "env", None)
            if isinstance(rt_env, Mapping):
                merged.update({str(k): str(v) for k, v in rt_env.items()})
            if env:
                merged.update({str(k): str(v) for k, v in env.items()})
            return merged

        def _effective_workdir(self, runtime: Any) -> str | None:
            rt_wd = getattr(runtime, "workdir", None)
            if isinstance(rt_wd, str) and rt_wd:
                return rt_wd
            return self.config.workdir or None

        async def start(self) -> None:
            payload: dict[str, Any] = {
                "region": self.config.region,
                "vcpus": self.config.vcpus,
                "memory_mb": self.config.memory_mb,
            }
            if self.config.snapshot_id:
                payload["template"] = self.config.snapshot_id
            elif self.config.image:
                payload["image"] = self.config.image
            else:
                payload["template"] = self.config.template

            resp = await asyncio.to_thread(
                self._client._post, "/edge/v1/sandboxes", payload
            )
            vm_id = str(resp.get("vm_id", ""))
            if not vm_id:
                raise SandboxError(f"ChronoVM create returned no vm_id: {resp}")
            self._vm_id = vm_id
            self.info.id = vm_id

        async def snapshot(
            self, taken: Callable[[Any], None] | None = None
        ) -> Any:
            vm_id = self._require_vm_id()
            ckpt_id = f"vf-{uuid.uuid4().hex[:12]}"
            snap = Snapshot(id=ckpt_id)
            if taken is not None:
                taken(snap)
            resp = await asyncio.to_thread(
                self._client._post,
                f"/edge/v1/sandboxes/{vm_id}/checkpoint",
                {"ckpt_id": ckpt_id},
            )
            if not resp.get("ok"):
                self.stray_snapshots.append(snap)
                raise SandboxError(f"ChronoVM checkpoint failed: {resp}")
            return snap

        async def wait_snapshot(self, snapshot: Any) -> int | None:
            # ChronoVM Merkle CoW checkpoints are immediately restorable on return.
            return None

        @classmethod
        async def wait_restorable(cls, snapshot: Any) -> None:
            return None

        @classmethod
        def restore_config(cls, config: Any, snapshot: Any) -> Any:
            return config.model_copy(update={"snapshot_id": snapshot.id})

        async def run(
            self,
            runtime: Any,
            argv: list[str],
            env: dict[str, str],
            *,
            program: Any | None = None,
        ) -> Any:
            vm_id = self._require_vm_id()
            cmd = format_argv_command(
                argv,
                env=self._merged_env(runtime, env),
                workdir=self._effective_workdir(runtime),
                user=getattr(runtime, "user", None),
            )
            resp = await asyncio.to_thread(
                self._client._post,
                f"/edge/v1/sandboxes/{vm_id}/exec",
                {"cmd": cmd},
            )
            code, stdout, stderr = _extract_exec_fields(resp)
            return ProgramResult(code, stdout, stderr)

        async def exec(
            self, runtime: Any, argv: list[str], env: dict[str, str]
        ) -> Any:
            vm_id = self._require_vm_id()
            cmd = format_argv_command(
                argv,
                env=self._merged_env(runtime, env),
                workdir=self._effective_workdir(runtime),
                user=getattr(runtime, "user", None),
            )

            async def _invoke() -> tuple[int, bytes, bytes]:
                resp = await asyncio.to_thread(
                    self._client._post,
                    f"/edge/v1/sandboxes/{vm_id}/exec",
                    {"cmd": cmd},
                )
                code, stdout, stderr = _extract_exec_fields(resp)
                return code, stdout.encode("utf-8"), stderr.encode("utf-8")

            return ChronoVMProcess(asyncio.create_task(_invoke()))

        async def write(self, runtime: Any, path: str, data: bytes) -> None:
            vm_id = self._require_vm_id()
            b64 = base64.b64encode(data).decode("ascii")
            q_path = shlex.quote(path)
            q_b64 = shlex.quote(b64)
            cmd = (
                f'mkdir -p "$(dirname {q_path})" '
                f"&& printf %s {q_b64} | base64 -d > {q_path}"
            )
            resp = await asyncio.to_thread(
                self._client._post,
                f"/edge/v1/sandboxes/{vm_id}/exec",
                {"cmd": cmd},
            )
            code, _, stderr = _extract_exec_fields(resp)
            if code != 0:
                raise SandboxError(f"ChronoVM write {path!r} failed (rc={code}): {stderr}")

        def cleanup(self) -> None:
            vm_id = self._vm_id
            if not vm_id:
                return
            try:
                self._client._delete(f"/edge/v1/sandboxes/{vm_id}")
            except ChronoVMHTTPError as exc:
                if exc.status != 404:
                    raise
            except Exception:
                pass

        async def verify_stopped(self) -> None:
            vm_id = self._vm_id
            if not vm_id:
                return
            try:
                resp = await asyncio.to_thread(
                    self._client._get, f"/edge/v1/sandboxes/{vm_id}"
                )
            except ChronoVMHTTPError as exc:
                if exc.status == 404:
                    return
                raise SandboxError(f"verify_stopped failed: {exc}") from exc
            state = str(resp.get("state", resp.get("status", ""))).lower()
            if state not in ("stopped", "deleted", "terminated", ""):
                raise SandboxError(
                    f"ChronoVM sandbox {vm_id} is still active (state={state!r})"
                )

    return ChronoVMConfig, ChronoVMRuntimeInfo, ChronoVMProcess, ChronoVMBackend


ChronoVMConfig: Any = None
ChronoVMRuntimeInfo: Any = None
ChronoVMProcess: Any = None
ChronoVMBackend: Any = None

_vf_base: Any = None
_vf_custom: Any = None
_vf_config: Any = None
_vf_errors: Any = None

try:
    _vf_base = importlib.import_module("verifiers.v1.runtimes.base")
    _vf_custom = importlib.import_module("verifiers.v1.runtimes.backends.custom")
    _vf_config = importlib.import_module("verifiers.v1.configs.runtime")
    _vf_errors = importlib.import_module("verifiers.v1.errors")
except ImportError:
    _vf_base = None
    _vf_custom = None
    _vf_config = None
    _vf_errors = None

if _vf_base is not None:
    (
        ChronoVMConfig,
        ChronoVMRuntimeInfo,
        ChronoVMProcess,
        ChronoVMBackend,
    ) = build_verifiers_backend(_vf_base, _vf_custom, _vf_config, _vf_errors)
