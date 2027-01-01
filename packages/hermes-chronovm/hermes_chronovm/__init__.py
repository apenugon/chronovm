"""ChronoVM TerminalEnvironmentProvider plugin for NousResearch Hermes Agent.

Registers ``TERMINAL_ENV=chronovm`` / ``terminal.backend: chronovm`` via
``PluginContext.register_terminal_environment_provider``.
"""

from __future__ import annotations

import base64
from collections.abc import Callable
import importlib
import os
import shlex
from typing import TYPE_CHECKING, Any, Protocol, cast

from chronovm import ChronoVMClient

if TYPE_CHECKING:

    class _BaseProvider:
        name: str
        display_name: str
        is_remote: bool = True
        is_container: bool = True
        session_isolated_when_nonpersistent: bool = False
        supports_streams: bool = False
        serves_hosted_scopes: bool = False
else:
    try:
        _hermes_mod = importlib.import_module("agent.terminal_env_provider")
        _BaseProvider = _hermes_mod.TerminalEnvironmentProvider
    except ImportError:

        class _BaseProvider:
            name: str
            display_name: str
            is_remote: bool = True
            is_container: bool = True
            session_isolated_when_nonpersistent: bool = False
            supports_streams: bool = False
            serves_hosted_scopes: bool = False


class _SandboxHandle(Protocol):
    vm_id: str

    def stop(self) -> dict[str, Any]: ...


class _ClientLike(Protocol):
    def create_sandbox(
        self, *, template: str = "base", vm_id: str | None = None, **extra: Any
    ) -> _SandboxHandle: ...
    def stop_vm(self, vm_id: str) -> dict[str, Any]: ...
    def _post(self, path: str, body: dict[str, Any]) -> dict[str, Any]: ...


class _PluginContextLike(Protocol):
    def register_terminal_environment_provider(self, provider: Any) -> Any: ...


class ChronoVMTerminalEnvironment:
    """Hermes ``TerminalEnvironment`` backed by a bare-metal AMD Zen 5 KVM microVM."""

    def __init__(
        self,
        *,
        client: _ClientLike,
        vm_id: str,
        cwd: str = "/workspace",
        default_timeout: int = 120,
        persistent: bool = False,
    ) -> None:
        self._client = client
        self.vm_id: str | None = vm_id
        self._cwd = cwd if cwd.startswith("/") else "/workspace"
        self._default_timeout = default_timeout
        self._persistent = persistent

    @property
    def cwd(self) -> str:
        return self._cwd

    def execute(
        self,
        command: str,
        cwd: str = "",
        *,
        timeout: int | None = None,
        stdin_data: str | None = None,
        rewrite_compound_background: bool = True,
        bounded_capture: bool = False,
        yield_handler: Callable[[Any, str, str], dict[str, object]] | None = None,
        allow_cwd_fallback: bool = False,
    ) -> dict[str, object]:
        """Run one shell command inside the ChronoVM microVM and return Hermes' result dict."""
        del rewrite_compound_background, bounded_capture, yield_handler, allow_cwd_fallback
        if self.vm_id is None:
            raise RuntimeError("ChronoVMTerminalEnvironment has already been cleaned up.")
        target_cwd = cwd if (cwd and cwd.startswith("/")) else self._cwd
        eff_timeout = timeout if timeout is not None else self._default_timeout

        inner = command
        if stdin_data is not None:
            b64_in = base64.b64encode(stdin_data.encode("utf-8")).decode("ascii")
            inner = f"printf %s {shlex.quote(b64_in)} | base64 -d | sh -c {shlex.quote(command)}"
        elif eff_timeout > 0:
            inner = f"timeout {int(eff_timeout)}s sh -c {shlex.quote(command)}"

        full_cmd = f"mkdir -p {shlex.quote(target_cwd)} && cd {shlex.quote(target_cwd)} && {inner}"
        data = self._client._post(f"/edge/v1/sandboxes/{self.vm_id}/exec", {"cmd": full_cmd})
        daemon = data.get("daemon", {})
        ok = bool(data.get("ok", False)) and bool(daemon.get("ok", True))
        stdout = str(daemon.get("clean_stdout") or daemon.get("stdout") or "")
        stderr = str(daemon.get("stderr") or "")
        rc = 0 if ok else int(daemon.get("exit_code", 1) or 1)
        combined = stdout + (("\n" + stderr) if stderr and stdout else stderr)
        return {
            "output": combined,
            "returncode": rc,
            "stdout": stdout,
            "stderr": stderr,
            "timed_out": bool(eff_timeout > 0 and rc == 124),
        }

    def get_temp_dir(self) -> str:
        return "/tmp"

    def cleanup(self) -> None:
        """Freeze at $0/hr if persistent, otherwise permanently destroy the microVM."""
        if self.vm_id is None:
            return
        vid = self.vm_id
        self.vm_id = None
        if self._persistent:
            self._client._post(f"/edge/v1/sandboxes/{vid}/sleep", {})
        else:
            self._client.stop_vm(vid)


class ChronoVMTerminalProvider(_BaseProvider):
    """Hermes ``TerminalEnvironmentProvider`` for ``TERMINAL_ENV=chronovm``."""

    name: str = "chronovm"
    display_name: str = "ChronoVM"
    is_remote: bool = True
    is_container: bool = True
    session_isolated_when_nonpersistent: bool = True
    supports_streams: bool = False
    serves_hosted_scopes: bool = False

    def __init__(
        self,
        *,
        api_key: str | None = None,
        base_url: str | None = None,
        template: str = "base",
        client: _ClientLike | None = None,
    ) -> None:
        self._api_key = api_key
        self._base_url = base_url
        self._template = template
        self._client = client

    @property
    def description(self) -> str:
        return "Run commands in bare-metal AMD Zen 5 Linux 6.12 KVM microVMs (~2.7 ms fork, $0/hr sleep)."

    @property
    def cache_path_base(self) -> str | None:
        return "/root/.hermes"

    @property
    def default_cwd(self) -> str | None:
        return "/workspace"

    @property
    def strip_env_keys(self) -> frozenset[str]:
        return frozenset({"CHRONOVM_API_KEY"})

    @property
    def env_description(self) -> str:
        return "a ChronoVM bare-metal AMD Zen 5 Linux 6.12 KVM microVM"

    def _resolved_api_key(self) -> str:
        return self._api_key or os.environ.get("CHRONOVM_API_KEY", "")

    def _get_client(self) -> _ClientLike:
        if self._client is not None:
            return self._client
        api_key = self._resolved_api_key()
        if not api_key:
            raise RuntimeError(
                "CHRONOVM_API_KEY is not set. Mint a free $5 starter key at "
                "https://chronovm.com/studio?tab=billing&mode=register&utm_source=hermes_chronovm "
                "or POST https://chronovm.com/edge/v1/agent/trial for a $0.25 trial key."
            )
        base_url = self._base_url or os.environ.get("CHRONOVM_URL", "https://chronovm.com")
        client_cls: Any = ChronoVMClient
        self._client = cast(_ClientLike, client_cls(base_url=base_url, api_key=api_key))
        return self._client

    def is_available(self) -> bool:
        """Cheap non-network check for Hermes UI paints."""
        return bool(self._client is not None or self._resolved_api_key())

    def create_environment(
        self,
        *,
        cwd: str,
        timeout: int,
        task_id: str = "default",
        image: str | None = None,
        container_config: dict[str, object] | None = None,
        **kwargs: object,
    ) -> ChronoVMTerminalEnvironment:
        del kwargs
        cfg = container_config or {}
        raw_cpu = cfg.get("container_cpu", 2)
        raw_mem = cfg.get("container_memory", 1024)
        vcpus = int(raw_cpu) if isinstance(raw_cpu, (int, float, str)) else 2
        mem_mib = int(raw_mem) if isinstance(raw_mem, (int, float, str)) else 1024
        if mem_mib <= 64:
            mem_mib *= 1024  # accept GiB shorthand (e.g. 2 -> 2048 MiB)
        persistent = bool(cfg.get("persistent", False))
        template = image or self._template

        safe_task = "".join(ch if ch.isalnum() or ch in "-_" else "-" for ch in task_id.lower()).strip("-")
        vm_id_hint = f"hermes-{safe_task[:18]}" if safe_task and safe_task != "default" else None

        client = self._get_client()
        sbx = client.create_sandbox(
            template=template,
            vm_id=vm_id_hint,
            vcpus=max(1, min(32, vcpus)),
            mem_mib=max(256, min(65536, mem_mib)),
        )
        return ChronoVMTerminalEnvironment(
            client=client,
            vm_id=sbx.vm_id,
            cwd=cwd if cwd and cwd != "~" else "/workspace",
            default_timeout=timeout,
            persistent=persistent,
        )


def register(ctx: _PluginContextLike) -> ChronoVMTerminalProvider:
    """Hermes plugin entry point: registers ``TERMINAL_ENV=chronovm``."""
    provider = ChronoVMTerminalProvider()
    ctx.register_terminal_environment_provider(provider)
    return provider


__all__ = ["ChronoVMTerminalEnvironment", "ChronoVMTerminalProvider", "register"]
