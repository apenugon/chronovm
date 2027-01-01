"""ChronoVM RemoteAgentRuntime backend for rLLM (rllm-org/rllm) GRPO/RLVR rollouts."""

from __future__ import annotations

import asyncio
from dataclasses import dataclass, field
import importlib
import json
import os
import shlex
import time
from typing import TYPE_CHECKING, Any, Protocol, cast

from chronovm import ChronoVMClient

if TYPE_CHECKING:

    @dataclass
    class TaskSubmission:
        task: dict[str, Any]
        session_id: str
        task_id: str
        inference_url: str

    @dataclass
    class RemoteTaskResult:
        finished: bool
        session_id: str
        task_id: str = ""
        reward: float | None = None
        error: str | None = None
        termination_reason: Any = None
        elapsed: float = 0.0
        raw_result: dict[str, Any] | None = None
        metadata: dict[str, Any] = field(default_factory=dict)
else:
    try:
        _proto = importlib.import_module("rllm.engine.remote_runtime.protocol")
        TaskSubmission = _proto.TaskSubmission
        RemoteTaskResult = _proto.RemoteTaskResult
    except ImportError:

        @dataclass
        class TaskSubmission:
            task: dict[str, Any]
            session_id: str
            task_id: str
            inference_url: str

        @dataclass
        class RemoteTaskResult:
            finished: bool
            session_id: str
            task_id: str = ""
            reward: float | None = None
            error: str | None = None
            termination_reason: Any = None
            elapsed: float = 0.0
            raw_result: dict[str, Any] | None = None
            metadata: dict[str, Any] = field(default_factory=dict)


class _SandboxHandle(Protocol):
    vm_id: str

    def stop(self) -> dict[str, Any]: ...


class _ClientLike(Protocol):
    def create_sandbox(
        self, *, template: str = "base", vm_id: str | None = None, **extra: Any
    ) -> _SandboxHandle: ...
    def stop_vm(self, vm_id: str) -> dict[str, Any]: ...
    def _post(self, path: str, body: dict[str, Any]) -> dict[str, Any]: ...


@dataclass(frozen=True)
class ChronoVMRuntimeConfig:
    """Configuration for ``ChronoVMRemoteRuntime``."""

    api_key: str = ""
    base_url: str = "https://chronovm.com"
    template: str = "base"
    vcpus: int = 2
    mem_mib: int = 1024
    max_concurrency: int = 8
    default_command: str = "echo '{\"reward\": 1.0}'"


class ChronoVMRemoteRuntime:
    """Implements rLLM's ``RemoteAgentRuntime`` protocol on bare-metal AMD Zen 5 KVM microVMs.

    Each ``TaskSubmission`` executes in its own isolated Linux 6.12 KVM microVM
    with ``RLLM_SESSION_ID``, ``RLLM_TASK_ID``, ``RLLM_INFERENCE_URL``, and
    ``RLLM_TASK_JSON`` injected into the sandbox environment, and destroys the
    VM immediately upon completion.
    """

    def __init__(
        self,
        config: ChronoVMRuntimeConfig | None = None,
        *,
        client: _ClientLike | None = None,
    ) -> None:
        self._config = config or ChronoVMRuntimeConfig(
            api_key=os.environ.get("CHRONOVM_API_KEY", ""),
            base_url=os.environ.get("CHRONOVM_URL", "https://chronovm.com"),
        )
        self._client = client
        self._active_vms: set[str] = set()

    def initialize(self) -> None:
        """Prepare the ChronoVM client and verify credentials are configured."""
        if self._client is not None:
            return
        api_key = self._config.api_key or os.environ.get("CHRONOVM_API_KEY", "")
        if not api_key:
            raise RuntimeError(
                "CHRONOVM_API_KEY is required. Mint a free $5 starter key at "
                "https://chronovm.com/studio?tab=billing&mode=register&utm_source=rllm_chronovm "
                "or POST https://chronovm.com/edge/v1/agent/trial for a $0.25 trial key."
            )
        client_cls: Any = ChronoVMClient
        self._client = cast(
            _ClientLike,
            client_cls(base_url=self._config.base_url, api_key=api_key),
        )

    def _run_one_sync(self, sub: TaskSubmission, timeout: float | None) -> RemoteTaskResult:
        if self._client is None:
            self.initialize()
        assert self._client is not None
        t0 = time.perf_counter()
        vm_id: str | None = None
        try:
            sbx = self._client.create_sandbox(
                template=self._config.template,
                vcpus=self._config.vcpus,
                mem_mib=self._config.mem_mib,
            )
            vm_id = sbx.vm_id
            self._active_vms.add(vm_id)

            cmd = str(sub.task.get("command") or self._config.default_command)
            task_json = json.dumps(sub.task)
            env_prefix = " ".join(
                [
                    f"RLLM_SESSION_ID={shlex.quote(sub.session_id)}",
                    f"RLLM_TASK_ID={shlex.quote(sub.task_id)}",
                    f"RLLM_INFERENCE_URL={shlex.quote(sub.inference_url)}",
                    f"RLLM_TASK_JSON={shlex.quote(task_json)}",
                ]
            )
            if timeout is not None and timeout > 0:
                full_cmd = f"{env_prefix} timeout {max(1, int(timeout))}s sh -c {shlex.quote(cmd)}"
            else:
                full_cmd = f"{env_prefix} sh -c {shlex.quote(cmd)}"

            data = self._client._post(f"/edge/v1/sandboxes/{vm_id}/exec", {"cmd": full_cmd})
            daemon = data.get("daemon", {})
            ok = bool(data.get("ok", False)) and bool(daemon.get("ok", True))
            stdout = str(daemon.get("clean_stdout") or daemon.get("stdout") or "").strip()
            stderr = str(daemon.get("stderr") or "").strip()

            reward: float | None = None
            raw_result: dict[str, Any] = {"stdout": stdout, "stderr": stderr, "vm_id": vm_id}
            if stdout:
                last_line = stdout.splitlines()[-1]
                try:
                    parsed = json.loads(last_line)
                    if isinstance(parsed, dict):
                        raw_result.update(parsed)
                        if "reward" in parsed and parsed["reward"] is not None:
                            reward = float(parsed["reward"])
                except Exception:
                    pass

            return RemoteTaskResult(
                finished=ok,
                session_id=sub.session_id,
                task_id=sub.task_id,
                reward=reward,
                error=None if ok else (stderr or stdout or "ChronoVM rollout failed"),
                elapsed=time.perf_counter() - t0,
                raw_result=raw_result,
                metadata={"vm_id": vm_id, "provider": "chronovm"},
            )
        except Exception as exc:
            return RemoteTaskResult(
                finished=False,
                session_id=sub.session_id,
                task_id=sub.task_id,
                reward=None,
                error=str(exc),
                elapsed=time.perf_counter() - t0,
                metadata={"vm_id": vm_id or "", "provider": "chronovm"},
            )
        finally:
            if vm_id is not None and self._client is not None:
                self._active_vms.discard(vm_id)
                try:
                    self._client.stop_vm(vm_id)
                except Exception:
                    pass

    async def execute_tasks(
        self,
        submissions: list[TaskSubmission],
        timeout: float | None = None,
    ) -> list[RemoteTaskResult]:
        """Run all GRPO/RLVR submissions concurrently in isolated ChronoVM microVMs."""
        self.initialize()
        sem = asyncio.Semaphore(max(1, self._config.max_concurrency))

        async def _guarded(sub: TaskSubmission) -> RemoteTaskResult:
            async with sem:
                return await asyncio.to_thread(self._run_one_sync, sub, timeout)

        return list(await asyncio.gather(*(_guarded(sub) for sub in submissions)))

    def shutdown(self) -> None:
        """Stop any remaining tracked microVMs."""
        if self._client is None:
            return
        for vm_id in list(self._active_vms):
            self._active_vms.discard(vm_id)
            try:
                self._client.stop_vm(vm_id)
            except Exception:
                pass


__all__ = [
    "ChronoVMRemoteRuntime",
    "ChronoVMRuntimeConfig",
    "RemoteTaskResult",
    "TaskSubmission",
]
