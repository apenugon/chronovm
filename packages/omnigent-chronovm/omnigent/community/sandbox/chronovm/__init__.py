"""ChronoVM community sandbox provider plugin for Omnigent.

Registers under the ``omnigent.sandbox_providers`` entry-point group inside
the required ``omnigent.community.sandbox.*`` namespace.
"""

from __future__ import annotations

import base64
from dataclasses import dataclass
import importlib
import os
from pathlib import Path
import shlex
from typing import TYPE_CHECKING, Any, Protocol, cast

from chronovm import ChronoVMClient


class _SandboxHandle(Protocol):
    vm_id: str

    def exec(self, cmd: str, *, timeout_secs: int | None = None) -> Any: ...
    def sleep(self) -> dict[str, Any]: ...
    def wake(self) -> dict[str, Any]: ...
    def stop(self) -> dict[str, Any]: ...


class _ClientLike(Protocol):
    def create_sandbox(
        self, *, template: str = "base", vm_id: str | None = None, **extra: Any
    ) -> _SandboxHandle: ...
    def get_sandbox(self, vm_id: str) -> dict[str, Any]: ...
    def stop_vm(self, vm_id: str) -> dict[str, Any]: ...
    def _post(self, path: str, body: dict[str, Any]) -> dict[str, Any]: ...


if TYPE_CHECKING:

    @dataclass(frozen=True)
    class RemoteCommandResult:
        returncode: int
        stdout: str = ""
        stderr: str = ""

    class _BaseLauncher:
        pass
else:
    try:
        _omnigent_base = importlib.import_module("omnigent.onboarding.sandboxes.base")
        _BaseLauncher = _omnigent_base.ExecModelHostLauncher
        RemoteCommandResult = _omnigent_base.RemoteCommandResult
    except ImportError:

        @dataclass(frozen=True)
        class RemoteCommandResult:
            returncode: int
            stdout: str = ""
            stderr: str = ""

        class _BaseLauncher:
            pass

DEFAULT_BASE_URL: str = "https://chronovm.com"
DEFAULT_TEMPLATE: str = "base"
DEFAULT_VCPUS: int = 4
DEFAULT_MEM_MIB: int = 4096


@dataclass(frozen=True)
class ChronoVMConfig:
    """Configuration for ChronoVM sandboxes under ``sandbox.chronovm``."""

    api_key: str = ""
    base_url: str = DEFAULT_BASE_URL
    template: str = DEFAULT_TEMPLATE
    vcpus: int = DEFAULT_VCPUS
    mem_mib: int = DEFAULT_MEM_MIB


class ChronoVMSandboxLauncher(_BaseLauncher):
    """Omnigent exec-model sandbox launcher backed by ChronoVM bare-metal KVM microVMs."""

    provider_name: str = "chronovm"

    def __init__(
        self,
        *,
        config: ChronoVMConfig | None = None,
        client: _ClientLike | None = None,
    ) -> None:
        self._config = config or ChronoVMConfig(
            api_key=os.environ.get("CHRONOVM_API_KEY", ""),
            base_url=os.environ.get("CHRONOVM_URL", DEFAULT_BASE_URL),
            template=os.environ.get("CHRONOVM_TEMPLATE", DEFAULT_TEMPLATE),
            vcpus=int(os.environ.get("CHRONOVM_VCPUS", str(DEFAULT_VCPUS))),
            mem_mib=int(os.environ.get("CHRONOVM_MEM_MIB", str(DEFAULT_MEM_MIB))),
        )
        self._client: _ClientLike | None = client

    def _get_client(self) -> _ClientLike:
        if self._client is not None:
            return self._client
        api_key = self._config.api_key or os.environ.get("CHRONOVM_API_KEY", "")
        if not api_key:
            raise RuntimeError(
                "CHRONOVM_API_KEY is not set. Mint a free $5 starter key at "
                "https://chronovm.com/studio?tab=billing&mode=register&utm_source=omnigent_chronovm "
                "or a zero-browser $0.25 trial key via POST https://chronovm.com/edge/v1/agent/trial."
            )
        client_cls: Any = ChronoVMClient
        self._client = cast(
            _ClientLike,
            client_cls(
                base_url=self._config.base_url,
                api_key=api_key,
            ),
        )
        return self._client

    def prepare(self) -> None:
        """Verify credentials are configured before provisioning."""
        self._get_client()

    def provision(self, name: str) -> str:
        """Provision a fresh bare-metal AMD Zen 5 Linux 6.12 KVM microVM."""
        client = self._get_client()
        safe = "".join(ch if ch.isalnum() or ch in "-_" else "-" for ch in name.lower()).strip("-")
        vm_id = f"omni-{safe[:20]}" if safe else None
        sbx = client.create_sandbox(
            template=self._config.template,
            vm_id=vm_id,
            vcpus=self._config.vcpus,
            mem_mib=self._config.mem_mib,
        )
        return sbx.vm_id

    def run(
        self, sandbox_id: str, command: str, *, check: bool = True
    ) -> RemoteCommandResult:
        """Execute a shell command inside the microVM via ChronoVM's HTTPS/JSON exec API."""
        client = self._get_client()
        data = client._post(f"/edge/v1/sandboxes/{sandbox_id}/exec", {"cmd": command})
        daemon = data.get("daemon", {})
        ok = bool(data.get("ok", False)) and bool(daemon.get("ok", True))
        stdout = str(daemon.get("clean_stdout") or daemon.get("stdout") or "")
        stderr = str(daemon.get("stderr") or "")
        rc = 0 if ok else int(daemon.get("exit_code", 1) or 1)
        result = RemoteCommandResult(returncode=rc, stdout=stdout, stderr=stderr)
        if check and rc != 0:
            raise RuntimeError(
                f"ChronoVM command failed (rc={rc}) in {sandbox_id}: {stderr or stdout}"
            )
        return result

    def put(self, sandbox_id: str, local_path: Path, remote_path: str) -> None:
        """Upload a local file into the microVM atomically over base64."""
        raw = local_path.read_bytes()
        encoded = base64.b64encode(raw).decode("ascii")
        q_remote = shlex.quote(remote_path)
        q_b64 = shlex.quote(encoded)
        self.run(
            sandbox_id,
            f"mkdir -p $(dirname {q_remote}) && printf %s {q_b64} | base64 -d > {q_remote}",
            check=True,
        )

    def stop(self, sandbox_id: str) -> None:
        """Freeze VM memory & disk to a $0.00/hr Merkle checkpoint."""
        self._get_client()._post(f"/edge/v1/sandboxes/{sandbox_id}/sleep", {})

    def resume(self, sandbox_id: str) -> None:
        """Wake a frozen microVM in milliseconds."""
        self._get_client()._post(f"/edge/v1/sandboxes/{sandbox_id}/wake", {})

    def terminate(self, sandbox_id: str) -> None:
        """Destroy the microVM."""
        self._get_client().stop_vm(sandbox_id)

    def is_running(self, sandbox_id: str) -> bool | None:
        """Inspect whether the microVM is currently running."""
        info = self._get_client().get_sandbox(sandbox_id)
        status = str(info.get("status", "")).lower()
        if not status:
            return None
        return status in {"running", "active", "ready"}


def register_provider() -> Any:
    """Entry point for ``omnigent.sandbox_providers``."""
    reg = importlib.import_module("omnigent.onboarding.sandboxes.registry")
    SandboxProviderContribution = reg.SandboxProviderContribution
    SandboxProviderMetadata = reg.SandboxProviderMetadata

    return SandboxProviderContribution(
        name="omnigent-chronovm",
        providers={
            "chronovm": SandboxProviderMetadata(
                name="chronovm",
                launcher_class="omnigent.community.sandbox.chronovm:ChronoVMSandboxLauncher",
                managed_token_ttl_s=7 * 24 * 3600,
            )
        },
    )


__all__ = [
    "ChronoVMConfig",
    "ChronoVMSandboxLauncher",
    "RemoteCommandResult",
    "register_provider",
]
