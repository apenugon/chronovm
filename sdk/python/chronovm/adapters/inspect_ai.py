"""Inspect AI & Harbor evaluation adapter for ChronoVM (zero dependencies).

Provides ``InspectAISandboxAdapter`` — a drop-in, stdlib-only wrapper over
:class:`chronovm.client.ChronoVMClient` implementing the lifecycle methods
expected by UK AISI's Inspect AI ``SandboxEnvironment`` (``sample_init``,
``exec``, ``write_file``, ``read_file``, ``checkpoint``, ``fork``,
``sample_cleanup``) without importing ``inspect_ai``.

Usage::

    from chronovm import ChronoVMClient
    from chronovm.adapters import InspectAISandboxAdapter

    client = ChronoVMClient(base_url="https://chronovm.com", api_key="cvm_...")
    env = InspectAISandboxAdapter.sample_init(client, vcpus=4, memory_mb=4096)
    try:
        res = env.exec("python3 -c 'print(2 + 2)'")
        assert res["returncode"] == 0 and "4" in res["stdout"]
        ckpt = env.checkpoint()
        branch = env.fork(ckpt)
        try:
            branch.write_file("/workspace/probe.txt", "isolated")
            assert branch.read_file("/workspace/probe.txt")["stdout"] == "isolated"
        finally:
            branch.sample_cleanup()
    finally:
        env.sample_cleanup()
"""

from __future__ import annotations

import base64
import shlex
import time
from typing import Any, Dict, Mapping, Optional

from chronovm.client import ChronoVMClient

__all__: list[str] = ["InspectAISandboxAdapter"]


class InspectAISandboxAdapter:
    """Zero-dependency Inspect AI ``SandboxEnvironment`` lifecycle adapter.

    Backed by bare-metal Zen 5 Linux 6.12 KVM microVMs via
    :class:`chronovm.client.ChronoVMClient`. Supports instant live Merkle CoW
    ``checkpoint()`` + ``fork()`` so evaluation suites can boot a task image
    once and fan out N isolated rollouts in milliseconds.
    """

    def __init__(self, client: ChronoVMClient, vm_id: str) -> None:
        self._client = client
        self._vm_id: Optional[str] = vm_id

    @property
    def vm_id(self) -> Optional[str]:
        return self._vm_id

    @classmethod
    def sample_init(
        cls,
        client: ChronoVMClient,
        *,
        template: str = "base",
        vcpus: int = 4,
        memory_mb: int = 4096,
    ) -> "InspectAISandboxAdapter":
        """Create a fresh hardware-isolated KVM microVM for one eval sample."""
        resp = client._post(
            "/edge/v1/sandboxes",
            {"template": template, "vcpus": vcpus, "memory_mb": memory_mb},
        )
        vm_id = str(resp.get("vm_id") or resp.get("id") or "")
        if not vm_id:
            raise RuntimeError(f"ChronoVM sample_init did not return vm_id: {resp!r}")
        return cls(client, vm_id)

    def exec(self, cmd: str, *, timeout_secs: int = 60) -> Dict[str, Any]:
        """Execute ``cmd`` inside the guest microVM, returning an ExecResult-shaped dict."""
        if not self._vm_id:
            raise RuntimeError("Sandbox has already been cleaned up")
        resp = self._client._post(
            f"/edge/v1/sandboxes/{self._vm_id}/exec",
            {"cmd": cmd, "timeout_ms": timeout_secs * 1000},
            timeout=timeout_secs + 5,
        )
        raw_daemon = resp.get("daemon")
        daemon: Mapping[str, Any] = raw_daemon if isinstance(raw_daemon, Mapping) else resp
        rc = int(daemon.get("exit_code", resp.get("exit_code", 0 if resp.get("ok") else 1)))
        stdout = str(daemon.get("clean_stdout", daemon.get("stdout", resp.get("stdout", ""))))
        stderr = str(daemon.get("stderr", resp.get("stderr", "")))
        return {
            "success": rc == 0,
            "returncode": rc,
            "stdout": stdout,
            "stderr": stderr,
            "vm_id": self._vm_id,
        }

    def write_file(self, path: str, contents: str) -> Dict[str, Any]:
        """Write UTF-8 ``contents`` to ``path`` inside the sandbox safely via base64."""
        encoded = base64.b64encode(contents.encode("utf-8")).decode("ascii")
        q_path = shlex.quote(path)
        q_b64 = shlex.quote(encoded)
        return self.exec(
            f"mkdir -p \"$(dirname {q_path})\" && printf %s {q_b64} | base64 -d > {q_path}"
        )

    def read_file(self, path: str) -> Dict[str, Any]:
        """Read ``path`` from the sandbox."""
        return self.exec(f"cat {shlex.quote(path)}")

    def checkpoint(self, ckpt_id: Optional[str] = None) -> str:
        """Create a live Merkle CoW checkpoint of this microVM."""
        if not self._vm_id:
            raise RuntimeError("Sandbox has already been cleaned up")
        cid = ckpt_id or f"inspect-{self._vm_id}-{int(time.time() * 1000)}"
        self._client._post(
            f"/edge/v1/sandboxes/{self._vm_id}/checkpoint",
            {"ckpt_id": cid},
        )
        return cid

    def fork(self, checkpoint_id: str) -> "InspectAISandboxAdapter":
        """Fork a new isolated CoW child microVM from ``checkpoint_id``."""
        resp = self._client._post(
            "/edge/v1/sandboxes",
            {"template": checkpoint_id},
        )
        child_id = str(resp.get("vm_id") or resp.get("id") or "")
        if not child_id:
            raise RuntimeError(f"ChronoVM fork did not return vm_id: {resp!r}")
        return InspectAISandboxAdapter(self._client, child_id)

    def sample_cleanup(self) -> None:
        """Destroy the microVM and release resources cleanly."""
        if not self._vm_id:
            return
        vm_id = self._vm_id
        self._vm_id = None
        self._client.delete_sandbox(vm_id)
