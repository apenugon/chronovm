"""ChronoVM next-generation Agent SDK — zero-dependency, stdlib-only client.

Implements all next-gen Control Plane endpoints (:8820) and Blackwell GPU Bridge (:8823).

Public classes::

    Sandbox         — sandbox lifecycle (create, turn, rollback, resize, fs, lsp, tunnel, pty)
    Simulations     — simulation suite runner
    RLRollout       — RL rollout, experiments, self-heal
    GpuBridge       — Blackwell CUDA matmul, checkpoint, fork, free
    WebSocketPty    — RFC 6455 WebSocket PTY (stdlib, no external deps)
"""

from __future__ import annotations

import base64
import hashlib
import hmac
import json
import os
import ssl
import struct
import threading
import time
import urllib.error
import urllib.request
from dataclasses import dataclass, field
from typing import Any, Dict, Final, List, Optional, Union

__all__: list[str] = [
    "ChronoVMError",
    "ChronoVMHTTPError",
    "Sandbox",
    "ChronoVMClient",
    "ExecResult",
    "SwarmTask",
    "Simulations",
    "RLRollout",
    "GpuBridge",
    "EdgeClient",
    "WebSocketPty",
]

# ---------------------------------------------------------------------------
# Configuration
# ---------------------------------------------------------------------------

_API_ROOT: Final[str] = os.environ.get(
    "CHRONOVM_API_URL", "http://127.0.0.1:8820"
)
_GPU_ROOT: Final[str] = os.environ.get(
    "CHRONOVM_GPU_URL", "http://127.0.0.1:8823"
)
# Tracks A/B/C production edge (v0.4): Tier 0 Wasm, heterogeneous router,
# ChronoGate HITL freeze, transactional outbox, swarms, proxy tokens.
_TRACKS_ROOT: Final[str] = os.environ.get(
    "CHRONOVM_TRACKS_URL", "http://127.0.0.1:8825"
)
_TRACKS_TIMEOUT: Final[int] = int(os.environ.get("CHRONOVM_TRACKS_TIMEOUT", "60"))
_EDGE_ROOT: Final[str] = os.environ.get(
    "CHRONOVM_EDGE_URL", "https://127.0.0.1:8446"
)
_TIMEOUT: Final[int] = int(os.environ.get("CHRONOVM_TIMEOUT", "30"))


_DEFAULT_VERIFY_CTX: Optional[ssl.SSLContext] = None
_DEFAULT_VERIFY_CTX_INIT: bool = False


def _ssl_context(verify_tls: bool = True) -> Optional[ssl.SSLContext]:
    global _DEFAULT_VERIFY_CTX, _DEFAULT_VERIFY_CTX_INIT
    if not verify_tls or os.environ.get("CHRONOVM_TLS_INSECURE", "0") == "1":
        ctx = ssl.create_default_context()
        ctx.check_hostname = False
        ctx.verify_mode = ssl.CERT_NONE
        return ctx
    if not _DEFAULT_VERIFY_CTX_INIT:
        _DEFAULT_VERIFY_CTX_INIT = True
        paths = ssl.get_default_verify_paths()
        has_system_ca = bool(
            os.environ.get("SSL_CERT_FILE")
            or os.environ.get("SSL_CERT_DIR")
            or (paths.cafile and os.path.exists(paths.cafile))
            or (paths.openssl_cafile and os.path.exists(paths.openssl_cafile))
        )
        if not has_system_ca:
            try:
                import importlib

                _certifi: Any = importlib.import_module("certifi")
                _DEFAULT_VERIFY_CTX = ssl.create_default_context(
                    cafile=str(_certifi.where())
                )
            except Exception:
                _DEFAULT_VERIFY_CTX = None
    return _DEFAULT_VERIFY_CTX

# ---------------------------------------------------------------------------
# Exceptions
# ---------------------------------------------------------------------------


class ChronoVMError(RuntimeError):
    """Base SDK exception."""


class ChronoVMHTTPError(ChronoVMError):
    """Raised when the server returns a non-2xx HTTP status."""

    def __init__(self, status: int, body: str, url: str) -> None:
        self.status = status
        self.body = body
        self.url = url
        super().__init__(f"HTTP {status} from {url}: {body[:200]}")


# ---------------------------------------------------------------------------
# Low-level HTTP helpers (stdlib urllib only)
# ---------------------------------------------------------------------------


def _request(
    method: str,
    url: str,
    payload: Optional[Dict[str, Any]] = None,
    timeout: int = _TIMEOUT,
    extra_headers: Optional[Dict[str, str]] = None,
    verify_tls: bool = True,
) -> Dict[str, Any]:
    """Issue an HTTP/HTTPS request and return parsed JSON response."""
    body: Optional[bytes] = json.dumps(payload).encode("utf-8") if payload is not None else None
    headers: Dict[str, str] = {"Content-Type": "application/json", "User-Agent": "chronovm-python/0.4.8"}
    api_key = os.environ.get("CHRONOVM_API_KEY", "")
    if api_key:
        headers["Authorization"] = f"Bearer {api_key}"
    if extra_headers:
        headers.update(extra_headers)
    req = urllib.request.Request(url, data=body, headers=headers, method=method)
    ctx = _ssl_context(verify_tls) if url.startswith("https://") else None
    try:
        with urllib.request.urlopen(req, timeout=timeout, context=ctx) as resp:
            raw: bytes = resp.read()
    except urllib.error.HTTPError as exc:
        detail: str = exc.read().decode("utf-8", errors="replace")
        raise ChronoVMHTTPError(exc.code, detail, url) from exc
    except urllib.error.URLError as exc:
        raise ChronoVMError(f"Cannot reach {url}: {exc}") from exc
    if not raw:
        return {}
    parsed: Any = json.loads(raw)
    return parsed if isinstance(parsed, dict) else {"result": parsed}


def _post(
    path: str,
    payload: Optional[Dict[str, Any]] = None,
    root: str = _API_ROOT,
    timeout: int = _TIMEOUT,
    extra_headers: Optional[Dict[str, str]] = None,
    verify_tls: bool = True,
) -> Dict[str, Any]:
    return _request(
        "POST",
        root.rstrip("/") + path,
        payload,
        timeout,
        extra_headers=extra_headers,
        verify_tls=verify_tls,
    )


def _get(
    path: str,
    root: str = _API_ROOT,
    timeout: int = _TIMEOUT,
    extra_headers: Optional[Dict[str, str]] = None,
    verify_tls: bool = True,
) -> Dict[str, Any]:
    return _request(
        "GET",
        root.rstrip("/") + path,
        None,
        timeout,
        extra_headers=extra_headers,
        verify_tls=verify_tls,
    )


# ---------------------------------------------------------------------------
# Sandbox
# ---------------------------------------------------------------------------


@dataclass
class TurnResult:
    """Result of a sandbox turn execution."""
    ok: bool
    turn: int
    stdout: str
    merkle_root: str
    error: Optional[str] = None


@dataclass
class TunnelInfo:
    """Tunnel handle for a sandbox port."""
    token: str
    tunnel_url: str

    def url_for(self, path: str) -> str:
        return self.tunnel_url.rstrip("/") + "/" + path.lstrip("/")


class Sandbox:
    """ChronoVM next-generation sandbox backed by the Control Plane at :8820.

    Usage::

        sb = Sandbox.create(template="python")
        result = sb.turn("echo hello")
        print(result.stdout)
        sb.rollback(target_turn=0)
        sb.resize(target_mib=2048)
        sb.destroy()
    """

    def __init__(self, vm_id: str, fork_ms: float = 0.0, merkle_root: str = "") -> None:
        self.vm_id: str = vm_id
        self.fork_ms: float = fork_ms
        self.merkle_root: str = merkle_root
        self._current_turn: int = 0
        self._tunnels: Dict[int, TunnelInfo] = {}

    # ------------------------------------------------------------------
    # Lifecycle
    # ------------------------------------------------------------------

    @classmethod
    def create(
        cls,
        *,
        template: str = "base",
        egress_allowlist: Optional[List[str]] = None,
        auto_exit_snapshot: bool = True,
    ) -> "Sandbox":
        """Boot a new sandbox via POST /api/nextgen/sandboxes."""
        payload: Dict[str, Any] = {
            "template": template,
            "egress_allowlist": egress_allowlist or [],
            "auto_exit_snapshot": auto_exit_snapshot,
        }
        data = _post("/api/nextgen/sandboxes", payload)
        vm_id: str = str(data.get("vm_id", ""))
        if not vm_id:
            raise ChronoVMError(f"Sandbox.create returned no vm_id: {data!r}")
        return cls(
            vm_id=vm_id,
            fork_ms=float(data.get("fork_ms", 0.0)),
            merkle_root=str(data.get("merkle_root", "")),
        )

    def destroy(self) -> None:
        """Halt the sandbox (POST /hibernate)."""
        _post(f"/api/nextgen/sandboxes/{self.vm_id}/hibernate", {})

    def exit_snapshot(self) -> Dict[str, Any]:
        """Take an exit snapshot (POST /exit-snapshot)."""
        return _post(f"/api/nextgen/sandboxes/{self.vm_id}/exit-snapshot", {})

    # ------------------------------------------------------------------
    # Command execution
    # ------------------------------------------------------------------

    def turn(self, cmd: str, *, label: str = "agent") -> TurnResult:
        """Execute a command inside the sandbox (POST /turn).

        Returns a :class:`TurnResult` with ok, turn, stdout, merkle_root.
        Raises :class:`ChronoVMHTTPError` with status 403 on admission violation.
        """
        data = _post(
            f"/api/nextgen/sandboxes/{self.vm_id}/turn",
            {"label": label, "cmd": cmd},
        )
        self._current_turn += 1
        return TurnResult(
            ok=bool(data.get("ok", False)),
            turn=int(data.get("turn", self._current_turn)),
            stdout=str(data.get("stdout", "")),
            merkle_root=str(data.get("merkle_root", "")),
        )

    # ------------------------------------------------------------------
    # Time-travel
    # ------------------------------------------------------------------

    def rollback(self, target_turn: int) -> Dict[str, Any]:
        """Roll back to a specific turn (POST /rollback)."""
        return _post(
            f"/api/nextgen/sandboxes/{self.vm_id}/rollback",
            {"target_turn": target_turn},
        )

    def resize(self, target_mib: int) -> Dict[str, Any]:
        """Resize sandbox memory (POST /resize)."""
        return _post(
            f"/api/nextgen/sandboxes/{self.vm_id}/resize",
            {"target_mib": target_mib},
        )

    def scale(
        self,
        vcpus: Optional[int] = None,
        mem_mib: Optional[int] = None,
        net_mbps: Optional[int] = None,
        disk_iops: Optional[int] = None,
        *,
        root: Optional[str] = None,
        token: Optional[str] = None,
    ) -> Dict[str, Any]:
        """Vertically scale a sandbox (POST /edge/v1/sandboxes/<vm_id>/scale).

        Only the fields passed as non-``None`` are sent. ``root`` defaults to
        the edge gateway (``CHRONOVM_TRACKS_URL``, ``http://127.0.0.1:8825``),
        which owns the sandbox scaling endpoint. ``token`` is an optional
        bearer token for orgs registered through
        :meth:`chronovm.ChronoVMClient.register_org` (otherwise the
        ``CHRONOVM_API_KEY`` environment variable is used when present).
        """
        payload: Dict[str, Any] = {}
        if vcpus is not None:
            payload["vcpus"] = vcpus
        if mem_mib is not None:
            payload["mem_mib"] = mem_mib
        if net_mbps is not None:
            payload["net_mbps"] = net_mbps
        if disk_iops is not None:
            payload["disk_iops"] = disk_iops
        if not payload:
            raise ChronoVMError("Sandbox.scale called with no scaling fields")
        headers: Dict[str, str] = (
            {"Authorization": f"Bearer {token}"} if token else {}
        )
        return _post(
            f"/edge/v1/sandboxes/{self.vm_id}/scale",
            payload,
            root=(root or _TRACKS_ROOT),
            extra_headers=headers,
        )

    # ------------------------------------------------------------------
    # File system
    # ------------------------------------------------------------------

    def fs_write(self, path: str, content: str) -> Dict[str, Any]:
        """Write a file inside the sandbox."""
        return _post(
            f"/api/nextgen/sandboxes/{self.vm_id}/fs/write",
            {"path": path, "content": content},
        )

    def fs_read(self, path: str) -> Dict[str, Any]:
        """Read a file inside the sandbox."""
        return _post(
            f"/api/nextgen/sandboxes/{self.vm_id}/fs/read",
            {"path": path},
        )

    def fs_ls(self, path: str = "/") -> Dict[str, Any]:
        """List directory contents."""
        return _post(
            f"/api/nextgen/sandboxes/{self.vm_id}/fs/ls",
            {"path": path},
        )

    # ------------------------------------------------------------------
    # LSP
    # ------------------------------------------------------------------

    def lsp(self, action: str, *, dir: Optional[str] = None, symbol: Optional[str] = None) -> Dict[str, Any]:
        """Invoke LSP action (POST /lsp)."""
        payload: Dict[str, Any] = {"action": action}
        if dir is not None:
            payload["dir"] = dir
        if symbol is not None:
            payload["symbol"] = symbol
        return _post(f"/api/nextgen/sandboxes/{self.vm_id}/lsp", payload)

    # ------------------------------------------------------------------
    # Tunnel (auto-resume)
    # ------------------------------------------------------------------

    def tunnel(self, port: int, ttl_secs: int = 300) -> TunnelInfo:
        """Open a public tunnel to a sandbox port (POST /tunnel).

        Tunnels are cached by port; calling again returns the cached token
        until TTL expires (auto-resume behaviour).
        """
        cached = self._tunnels.get(port)
        if cached is not None:
            return cached
        data = _post(
            f"/api/nextgen/sandboxes/{self.vm_id}/tunnel",
            {"port": port, "ttl_secs": ttl_secs},
        )
        info = TunnelInfo(
            token=str(data.get("token", "")),
            tunnel_url=str(data.get("tunnel_url", "")),
        )
        self._tunnels[port] = info
        return info

    # ------------------------------------------------------------------
    # PTY (WebSocket)
    # ------------------------------------------------------------------

    def pty(self) -> "WebSocketPty":
        """Return a :class:`WebSocketPty` handle connected to this sandbox."""
        return WebSocketPty(self.vm_id)

    # ------------------------------------------------------------------
    # Context manager
    # ------------------------------------------------------------------

    def __enter__(self) -> "Sandbox":
        return self

    def __exit__(self, exc_type: object, exc: object, tb: object) -> None:
        self.destroy()

    def __repr__(self) -> str:
        return f"Sandbox(vm_id={self.vm_id!r}, turn={self._current_turn})"


# ---------------------------------------------------------------------------
# v0.4 — Tracks A/B/C client (production edge gateway, default :8825)
# ---------------------------------------------------------------------------


@dataclass
class ExecResult:
    """Result of ``POST /edge/v1/sandboxes/<vm_id>/exec``."""
    ok: bool
    vm_id: str
    stdout: str
    elapsed_ms: float
    merkle_root: str = ""
    raw: Dict[str, Any] = field(default_factory=dict)


@dataclass
class SwarmTask:
    """A single task in a swarm fan-out."""
    name: str
    tier: str  # "wasm" | "kvm"
    cmd: Optional[str] = None
    module: Optional[str] = None
    args: Optional[List[Any]] = None
    input_data: Optional[Dict[str, Any]] = None
    fuel_limit: Optional[int] = None
    capabilities: Optional[List[str]] = None

    def to_payload(self) -> Dict[str, Any]:
        out: Dict[str, Any] = {"name": self.name, "tier": self.tier}
        if self.cmd is not None:
            out["cmd"] = self.cmd
        if self.module is not None:
            out["module"] = self.module
        if self.args is not None:
            out["args"] = self.args
        if self.input_data is not None:
            out["input_data"] = self.input_data
        if self.fuel_limit is not None:
            out["fuel_limit"] = self.fuel_limit
        if self.capabilities is not None:
            out["capabilities"] = self.capabilities
        return out


class ChronoVMClient:
    """Tracks A/B/C client for the production edge gateway (default ``http://127.0.0.1:8825``).

    Zero-dependency (stdlib urllib). Full coverage of:

    * Track A — SMP 4-vCPU / 8-16 GiB KVM microVMs (fork, exec, sleep/wake, app URLs)
    * Track B — Agent swarms (race / merge / quorum), harnesses, pricing, LLM proxy tokens
    * Track C — Tier 0 ChronoWasm, heterogeneous router, ChronoGate HITL freeze,
      transactional outbox, signed verifiable receipts

    Usage::

        client = ChronoVMClient()
        client.register_org("my-org", "me@corp.dev", "Str0ngPassword!")
        vm = client.fork_vm(template="coding-agent")           # ~2 ms fork
        res = vm.exec("echo hi", idempotency_key="k1")
        print(res.stdout)
    """

    def __init__(
        self,
        base_url: Optional[str] = None,
        *,
        token: Optional[str] = None,
        api_key: Optional[str] = None,
        timeout: int = _TRACKS_TIMEOUT,
        verify_tls: bool = True,
    ) -> None:
        env_url: Optional[str] = (
            os.environ.get("CHRONOVM_TRACKS_URL")
            or os.environ.get("CHRONOVM_URL")
        )
        default_url: str = "https://chronovm.com" if api_key is not None else _TRACKS_ROOT
        self.base_url: str = (base_url or env_url or default_url).rstrip("/")
        self.token: Optional[str] = (
            token or api_key or os.environ.get("CHRONOVM_API_KEY") or None
        )
        self._timeout: int = timeout
        self._verify_tls: bool = verify_tls

    # ------------------------------------------------------------------
    # HTTP plumbing
    # ------------------------------------------------------------------

    def _headers(self) -> Dict[str, str]:
        return {"Authorization": f"Bearer {self.token}"} if self.token else {}

    def _url(self, path: str) -> str:
        return self.base_url + path

    def _post(
        self, path: str, payload: Optional[Dict[str, Any]] = None,
        *, timeout: Optional[int] = None,
    ) -> Dict[str, Any]:
        return _request("POST", self._url(path), payload, timeout or self._timeout,
                        extra_headers=self._headers(), verify_tls=self._verify_tls)

    def _get(self, path: str, *, timeout: Optional[int] = None) -> Dict[str, Any]:
        return _request("GET", self._url(path), None, timeout or self._timeout,
                        extra_headers=self._headers(), verify_tls=self._verify_tls)

    def _delete(self, path: str, *, timeout: Optional[int] = None) -> Dict[str, Any]:
        return _request("DELETE", self._url(path), None, timeout or self._timeout,
                        extra_headers=self._headers(), verify_tls=self._verify_tls)

    # ------------------------------------------------------------------
    # Org / auth
    # ------------------------------------------------------------------

    def health(self) -> Dict[str, Any]:
        """GET /edge/health — capabilities & RLS status."""
        return self._get("/edge/health")

    def register_org(self, org_id: str, email: str, password: str) -> Dict[str, Any]:
        """POST /edge/auth/register — registers and stores the session token."""
        data = self._post("/edge/auth/register",
                          {"org_id": org_id, "email": email, "password": password})
        if data.get("session_token"):
            self.token = str(data["session_token"])
        return data

    def set_budget(self, cap_micros: int, *, reset_spent: bool = False) -> Dict[str, Any]:
        """POST /edge/v1/budget."""
        return self._post("/edge/v1/budget",
                          {"cap_micros": cap_micros, "reset_spent": reset_spent})

    # ------------------------------------------------------------------
    # Track A — sandboxes
    # ------------------------------------------------------------------

    def fork_vm(
        self, *, template: str = "coding-agent", vm_id: Optional[str] = None,
        **extra: Any,
    ) -> "TracksSandbox":
        """POST /edge/v1/sandboxes — fork a fresh microVM (~2 ms from checkpoint)."""
        payload: Dict[str, Any] = {"template": template, **extra}
        if vm_id:
            payload["vm_id"] = vm_id
        else:
            payload["vm_id"] = f"vm-{int(time.time() * 1000)}-{os.urandom(3).hex()}"
        data = self._post("/edge/v1/sandboxes", payload)
        new_vm_id = str(data.get("vm_id", payload["vm_id"]))
        return TracksSandbox(self, new_vm_id, fork_ms=float(data.get("fork_ms", 0.0) or 0.0),
                             raw=data)

    def create_sandbox(
        self, *, template: str = "coding-agent", vm_id: Optional[str] = None,
        **extra: Any,
    ) -> "TracksSandbox":
        """Alias for ``fork_vm`` — fork a fresh microVM (~2 ms from checkpoint)."""
        return self.fork_vm(template=template, vm_id=vm_id, **extra)

    def stop_vm(self, vm_id: str) -> Dict[str, Any]:
        """POST /edge/v1/sandboxes/<vm_id>/stop."""
        return self._post(f"/edge/v1/sandboxes/{vm_id}/stop", {})

    def delete_sandbox(self, vm_id: str) -> Dict[str, Any]:
        """Stop & destroy a sandbox (alias for ``stop_vm``)."""
        return self.stop_vm(vm_id)

    def get_sandbox(self, vm_id: str) -> Dict[str, Any]:
        """GET /edge/v1/sandboxes/<vm_id> — inspect status & metadata (FORCE RLS)."""
        return self._get(f"/edge/v1/sandboxes/{vm_id}")

    def list_sandboxes(self) -> Dict[str, Any]:
        """GET /edge/v1/sandboxes."""
        return self._get("/edge/v1/sandboxes")

    def redeem_promo(self, code: str) -> Dict[str, Any]:
        """POST /edge/v1/promo/redeem — redeem a Founding Swarm Partner or launch promo code."""
        cleaned = code.strip()
        if not cleaned:
            raise ChronoVMError("redeem_promo called with empty code")
        return self._post("/edge/v1/promo/redeem", {"code": cleaned})

    def scale_sandbox(
        self,
        vm_id: str,
        vcpus: Optional[int] = None,
        mem_mib: Optional[int] = None,
        net_mbps: Optional[int] = None,
        disk_iops: Optional[int] = None,
    ) -> Dict[str, Any]:
        """POST /edge/v1/sandboxes/<vm_id>/scale — vertical scale of a microVM.

        Only non-``None`` fields are included in the request body. Raises
        :class:`ChronoVMError` when every field is ``None`` (empty payload).
        """
        payload: Dict[str, Any] = {}
        if vcpus is not None:
            payload["vcpus"] = vcpus
        if mem_mib is not None:
            payload["mem_mib"] = mem_mib
        if net_mbps is not None:
            payload["net_mbps"] = net_mbps
        if disk_iops is not None:
            payload["disk_iops"] = disk_iops
        if not payload:
            raise ChronoVMError("scale_sandbox called with no scaling fields")
        return self._post(f"/edge/v1/sandboxes/{vm_id}/scale", payload)

    # ------------------------------------------------------------------
    # Track C — Tier 0 ChronoWasm
    # ------------------------------------------------------------------

    def wasm_modules(self) -> Dict[str, Any]:
        """GET /edge/v1/wasm/modules — built-in Tier 0 module registry."""
        return self._get("/edge/v1/wasm/modules")

    def wasm_run(
        self,
        *,
        module: str = "",
        wasm_base64: Optional[str] = None,
        args: Optional[List[Any]] = None,
        input_data: Optional[Dict[str, Any]] = None,
        fuel_limit: Optional[int] = None,
        capabilities: Optional[List[str]] = None,
    ) -> Dict[str, Any]:
        """POST /edge/v1/wasm/run — sandboxed WASM run (sub-millisecond, fuel-metered)."""
        payload: Dict[str, Any] = {}
        if module:
            payload["module"] = module
        if wasm_base64 is not None:
            payload["wasm_base64"] = wasm_base64
        if args is not None:
            payload["args"] = args
        if input_data is not None:
            payload["input_data"] = input_data
        if fuel_limit is not None:
            payload["fuel_limit"] = fuel_limit
        if capabilities is not None:
            payload["capabilities"] = capabilities
        return self._post("/edge/v1/wasm/run", payload)

    def wasm_executions(self) -> Dict[str, Any]:
        """GET /edge/v1/wasm/executions."""
        return self._get("/edge/v1/wasm/executions")

    # ------------------------------------------------------------------
    # Track C — heterogeneous router
    # ------------------------------------------------------------------

    def execute(
        self,
        *,
        tier: str = "auto",
        cmd: Optional[str] = None,
        module: Optional[str] = None,
        args: Optional[List[Any]] = None,
        input_data: Optional[Dict[str, Any]] = None,
        idempotency_key: Optional[str] = None,
        post_conditions: Optional[Dict[str, Any]] = None,
        vm_id: Optional[str] = None,
    ) -> Dict[str, Any]:
        """POST /edge/v1/execute — unified Tier 0 Wasm / Tier 1 KVM router."""
        payload: Dict[str, Any] = {"tier": tier}
        if cmd is not None:
            payload["cmd"] = cmd
        if module is not None:
            payload["module"] = module
        if args is not None:
            payload["args"] = args
        if input_data is not None:
            payload["input_data"] = input_data
        if idempotency_key is not None:
            payload["idempotency_key"] = idempotency_key
        if post_conditions is not None:
            payload["post_conditions"] = post_conditions
        if vm_id is not None:
            payload["vm_id"] = vm_id
        return self._post("/edge/v1/execute", payload)

    # ------------------------------------------------------------------
    # Track C — ChronoGate HITL freeze
    # ------------------------------------------------------------------

    def create_gate_policy(self, name: str, action_type: str, rules: Dict[str, Any]) -> Dict[str, Any]:
        """POST /edge/v1/gate/policies."""
        return self._post("/edge/v1/gate/policies",
                          {"name": name, "action_type": action_type, "rules": rules})

    def gate_propose(
        self, action_type: str, resource_id: str, params: Dict[str, Any],
        *, vm_id: Optional[str] = None, idempotency_key: Optional[str] = None,
    ) -> Dict[str, Any]:
        """POST /edge/v1/gate/propose — ALLOW (200), DENY (403) or REQUIRE_APPROVAL (202 + freeze)."""
        payload: Dict[str, Any] = {
            "action_type": action_type, "resource_id": resource_id, "params": params,
        }
        if vm_id:
            payload["vm_id"] = vm_id
        if idempotency_key:
            payload["idempotency_key"] = idempotency_key
        return self._post("/edge/v1/gate/propose", payload)

    def gate_approve(self, approval_id: str) -> Dict[str, Any]:
        """POST /edge/v1/gate/approvals/<id>/approve — resume from $0 Merkle freeze."""
        return self._post(f"/edge/v1/gate/approvals/{approval_id}/approve", {})

    def gate_reject(self, approval_id: str) -> Dict[str, Any]:
        """POST /edge/v1/gate/approvals/<id>/reject."""
        return self._post(f"/edge/v1/gate/approvals/{approval_id}/reject", {})

    def gate_approvals(self) -> Dict[str, Any]:
        """GET /edge/v1/gate/approvals."""
        return self._get("/edge/v1/gate/approvals")

    # ------------------------------------------------------------------
    # Track C — transactional outbox
    # ------------------------------------------------------------------

    def outbox_dispatch(
        self, idempotency_key: str, action_type: str, resource_id: str,
        *, payload: Optional[Dict[str, Any]] = None,
    ) -> Dict[str, Any]:
        """POST /edge/v1/outbox/dispatch — exactly-once side-effect dispatch."""
        body: Dict[str, Any] = {
            "idempotency_key": idempotency_key,
            "action_type": action_type,
            "resource_id": resource_id,
        }
        if payload is not None:
            body["payload"] = payload
        return self._post("/edge/v1/outbox/dispatch", body)

    def outbox_replay(self, idempotency_key: str) -> Dict[str, Any]:
        """POST /edge/v1/outbox/replay — zero-extra-side-effect replay."""
        return self._post("/edge/v1/outbox/replay", {"idempotency_key": idempotency_key})

    def outbox_compensate(self, idempotency_key: str) -> Dict[str, Any]:
        """POST /edge/v1/outbox/<key>/compensate."""
        return self._post(f"/edge/v1/outbox/{idempotency_key}/compensate", {})

    def outbox_list(self) -> Dict[str, Any]:
        """GET /edge/v1/outbox."""
        return self._get("/edge/v1/outbox")

    # ------------------------------------------------------------------
    # Track C — verifiable receipts
    # ------------------------------------------------------------------

    def verify_receipt(self, receipt_id: str) -> Dict[str, Any]:
        """POST /edge/v1/verifiable-receipts/verify."""
        return self._post("/edge/v1/verifiable-receipts/verify", {"receipt_id": receipt_id})

    def list_verifiable_receipts(self) -> Dict[str, Any]:
        """GET /edge/v1/verifiable-receipts."""
        return self._get("/edge/v1/verifiable-receipts")

    # ------------------------------------------------------------------
    # Track B — swarms, harnesses, pricing, proxy tokens
    # ------------------------------------------------------------------

    def swarm_run(
        self, tasks: Union[List[SwarmTask], List[Dict[str, Any]]], *,
        mode: str = "race",
        base_vm: Optional[str] = None,
        auto_commit: bool = False,
        quorum_threshold: Optional[int] = None,
    ) -> Dict[str, Any]:
        """POST /edge/v1/swarms/run — race / 3-way merge / quorum fan-out."""
        task_payloads: List[Dict[str, Any]] = [
            t.to_payload() if isinstance(t, SwarmTask) else t for t in tasks
        ]
        body: Dict[str, Any] = {"mode": mode, "tasks": task_payloads}
        if base_vm:
            body["base_vm"] = base_vm
        if auto_commit:
            body["auto_commit"] = True
        if quorum_threshold is not None:
            body["quorum_threshold"] = quorum_threshold
        return self._post("/edge/v1/swarms/run", body)

    def harnesses(self) -> Dict[str, Any]:
        """GET /edge/v1/harnesses — pre-warmed agent templates."""
        return self._get("/edge/v1/harnesses")

    def pricing(self) -> Dict[str, Any]:
        """GET /edge/v1/pricing."""
        return self._get("/edge/v1/pricing")

    def create_proxy_token(
        self, label: str, *, spend_cap_usd: float = 5.0, allowed_models: str = "*",
        vm_id: str = "",
    ) -> Dict[str, Any]:
        """POST /edge/v1/proxy-tokens — per-worker revocable LLM spend token."""
        return self._post("/edge/v1/proxy-tokens", {
            "label": label,
            "spend_cap_usd": spend_cap_usd,
            "allowed_models": allowed_models,
            "vm_id": vm_id,
        })

    def charge_proxy_token(self, token: str, model: str, cost_micros: int) -> Dict[str, Any]:
        """POST /edge/v1/proxy-tokens/charge."""
        return self._post("/edge/v1/proxy-tokens/charge", {
            "token": token, "model": model, "cost_micros": cost_micros,
        })

    def revoke_proxy_token(self, token_id: str) -> Dict[str, Any]:
        """POST /edge/v1/proxy-tokens/<token_id>/revoke."""
        return self._post(f"/edge/v1/proxy-tokens/{token_id}/revoke", {})

    def list_proxy_tokens(self) -> Dict[str, Any]:
        """GET /edge/v1/proxy-tokens."""
        return self._get("/edge/v1/proxy-tokens")

    def __repr__(self) -> str:
        return f"ChronoVMClient(base_url={self.base_url!r}, authed={self.token is not None})"


class TracksSandbox:
    """Handle on an edge-gateway microVM created via :meth:`ChronoVMClient.fork_vm`.

    Auto-sleep/wake gives $0 idle compute and $0 wake fee — ideal for
    long-running agents that only need CPU when a task arrives.
    """

    def __init__(self, client: ChronoVMClient, vm_id: str, *,
                 fork_ms: float = 0.0,
                 raw: Optional[Dict[str, Any]] = None) -> None:
        self.client = client
        self.vm_id: str = vm_id
        self.fork_ms: float = fork_ms
        self.raw: Dict[str, Any] = raw or {}
        self._app_urls: Dict[int, str] = {}

    def scale(
        self,
        vcpus: Optional[int] = None,
        mem_mib: Optional[int] = None,
        net_mbps: Optional[int] = None,
        disk_iops: Optional[int] = None,
    ) -> Dict[str, Any]:
        """POST /edge/v1/sandboxes/<vm_id>/scale through the owning client."""
        return self.client.scale_sandbox(
            self.vm_id, vcpus=vcpus, mem_mib=mem_mib,
            net_mbps=net_mbps, disk_iops=disk_iops,
        )

    def exec(
        self, cmd: str, *, idempotency_key: Optional[str] = None,
        timeout_secs: Optional[int] = None,
    ) -> ExecResult:
        """POST /edge/v1/sandboxes/<vm_id>/exec — idempotent, daemon-mediated."""
        payload: Dict[str, Any] = {"cmd": cmd}
        if idempotency_key is not None:
            payload["idempotency_key"] = idempotency_key
        if timeout_secs is not None:
            payload["timeout_secs"] = timeout_secs
        data = self.client._post(f"/edge/v1/sandboxes/{self.vm_id}/exec", payload)
        daemon = data.get("daemon", {})
        stdout = str(daemon.get("stdout", ""))
        # Strip PTY echo + completion marker for a clean result.
        lines = [ln for ln in stdout.splitlines()
                 if ln and not ln.startswith("setsid -c sh -c") and not ln.startswith("__CMD_DONE__")]
        return ExecResult(
            ok=bool(data.get("ok", False)) and bool(daemon.get("ok", True)),
            vm_id=self.vm_id,
            stdout="\n".join(lines) if lines else stdout,
            elapsed_ms=float(daemon.get("elapsed_ms", 0.0) or 0.0),
            merkle_root=str(daemon.get("merkle_disk_root", "")),
            raw=data,
        )

    def sleep(self) -> Dict[str, Any]:
        """POST /sleep — snapshot to $0 idle (idle_compute_cost_usd_per_hr == 0)."""
        return self.client._post(f"/edge/v1/sandboxes/{self.vm_id}/sleep", {})

    def wake(self) -> Dict[str, Any]:
        """POST /wake — resume from checkpoint (wake_fee_usd == 0)."""
        return self.client._post(f"/edge/v1/sandboxes/{self.vm_id}/wake", {})

    def stop(self) -> Dict[str, Any]:
        """POST /stop."""
        return self.client.stop_vm(self.vm_id)

    def app_url(self, port: int, subpath: str = "/") -> str:
        """Deterministic public app URL for a sandbox port.

        The edge gateway serves guest ports through its own listener; the URL
        embeds the vm_id and port so it stays stable across sleep/wake cycles.
        """
        cached = self._app_urls.get(port)
        if cached:
            return cached
        path = subpath if subpath.startswith("/") else "/" + subpath
        url = f"{self.client.base_url}/vms/{self.vm_id}/ports/{port}{path}"
        self._app_urls[port] = url
        return url

    def __enter__(self) -> "TracksSandbox":
        return self

    def __exit__(self, exc_type: object, exc: object, tb: object) -> None:
        try:
            self.stop()
        except ChronoVMError:
            pass

    def __repr__(self) -> str:
        return f"TracksSandbox(vm_id={self.vm_id!r}, fork_ms={self.fork_ms})"


# ---------------------------------------------------------------------------
# Simulations
# ---------------------------------------------------------------------------


class Simulations:
    """ChronoVM simulation suite runner.

    Usage::

        sim = Simulations()
        result = sim.run(suite="suite-stripe-support")
    """

    def run(self, *, suite: str = "all", **kwargs: Any) -> Dict[str, Any]:
        """POST /api/simulations/run."""
        payload: Dict[str, Any] = {"suite_id": suite, **kwargs}
        return _post("/api/simulations/run", payload)

    def sandbox(self, *, suite: str = "all", sandbox_id: Optional[str] = None,
                **kwargs: Any) -> Dict[str, Any]:
        """POST /api/simulations/sandbox."""
        payload: Dict[str, Any] = {"suite_id": suite, **kwargs}
        if sandbox_id:
            payload["sandbox_id"] = sandbox_id
        return _post("/api/simulations/sandbox", payload)

    def judge(self, *, scenario: str = "", output: str = "", expected: str = "",
              **kwargs: Any) -> Dict[str, Any]:
        """POST /api/simulations/judge (Qwen LLM-as-judge)."""
        payload: Dict[str, Any] = {
            "scenario": scenario, "output": output, "expected": expected, **kwargs
        }
        return _post("/api/simulations/judge", payload)

    def synthesize_twin(self, *, persona: str = "", domain: str = "",
                        **kwargs: Any) -> Dict[str, Any]:
        """POST /api/simulations/synthesize-twin."""
        payload: Dict[str, Any] = {"persona": persona, "domain": domain, **kwargs}
        return _post("/api/simulations/synthesize-twin", payload)


# ---------------------------------------------------------------------------
# RL / Rollout / Experiments
# ---------------------------------------------------------------------------


class RLRollout:
    """ChronoVM RL rollout, experiments, and self-heal.

    Usage::

        rl = RLRollout()
        result = rl.rollout(policy="default", steps=10)
    """

    def rollout(self, *, policy: str = "default", steps: int = 1,
                **kwargs: Any) -> Dict[str, Any]:
        """POST /api/nextgen/rl/rollout."""
        payload: Dict[str, Any] = {"policy": policy, "steps": steps, **kwargs}
        return _post("/api/nextgen/rl/rollout", payload)

    def experiment(self, *, name: str = "", config: Optional[Dict[str, Any]] = None,
                   **kwargs: Any) -> Dict[str, Any]:
        """POST /api/nextgen/experiments/run."""
        payload: Dict[str, Any] = {"name": name, "config": config or {}, **kwargs}
        return _post("/api/nextgen/experiments/run", payload)

    def self_heal(self, **kwargs: Any) -> Dict[str, Any]:
        """POST /api/nextgen/self-heal."""
        return _post("/api/nextgen/self-heal", kwargs or {})


# ---------------------------------------------------------------------------
# GPU Bridge (Blackwell RTX PRO 6000)
# ---------------------------------------------------------------------------


class GpuBridge:
    """Blackwell GPU Bridge client.

    Supports both:
    - Authenticated multi-tenant TLS 1.3 Edge proxy (``https://127.0.0.1:8446/edge/v1/gpu`` + Bearer token)
    - Direct host bridge (``http://127.0.0.1:8823``) with optional HMAC-SHA256 tenant signing
      via ``CHRONOVM_GPU_SECRET`` (when ``CHRONOVM_GPU_REQUIRE_AUTH=1`` is enabled).
    """

    def __init__(
        self,
        root: Optional[str] = None,
        *,
        api_key: Optional[str] = None,
        tenant_id: str = "org-alpha",
        hmac_secret: Optional[str] = None,
        verify_tls: bool = True,
    ) -> None:
        self._root: str = (root or os.environ.get("CHRONOVM_GPU_URL", _GPU_ROOT)).rstrip("/")
        self._api_key: Optional[str] = api_key or os.environ.get("CHRONOVM_API_KEY") or None
        self._tenant_id: str = tenant_id
        self._hmac_secret: Optional[str] = hmac_secret or os.environ.get("CHRONOVM_GPU_SECRET") or None
        self._verify_tls: bool = verify_tls
        self._is_edge: bool = "/edge/v1/gpu" in self._root

    def _path(self, op: str) -> str:
        return f"/{op}" if self._is_edge else f"/cuda/{op}"

    def _headers(self, method: str, path: str, payload: Optional[Dict[str, Any]] = None) -> Dict[str, str]:
        hdrs: Dict[str, str] = {}
        if self._api_key:
            hdrs["Authorization"] = f"Bearer {self._api_key}"
        if not self._is_edge and self._hmac_secret:
            ts = str(int(time.time()))
            nonce = os.urandom(12).hex()
            body_bytes = json.dumps(payload).encode("utf-8") if payload is not None else b""
            body_sha = hashlib.sha256(body_bytes).hexdigest()
            msg = f"{self._tenant_id}|{ts}|{nonce}|{method}|{path}|{body_sha}".encode("utf-8")
            sig = hmac.new(self._hmac_secret.encode("utf-8"), msg, hashlib.sha256).hexdigest()
            hdrs["X-ChronoVM-Tenant"] = self._tenant_id
            hdrs["X-ChronoVM-Bridge-Ts"] = ts
            hdrs["X-ChronoVM-Bridge-Nonce"] = nonce
            hdrs["X-ChronoVM-Bridge-Sig"] = sig
        return hdrs

    def status(self) -> Dict[str, Any]:
        """GET /cuda/status (or /edge/v1/gpu/status)."""
        p = self._path("status")
        return _get(p, root=self._root, extra_headers=self._headers("GET", p), verify_tls=self._verify_tls)

    def matmul(self, slot_id: str, size: int, dtype: str = "fp16", **kwargs: Any) -> Dict[str, Any]:
        """POST /cuda/matmul (or /edge/v1/gpu/matmul)."""
        p = self._path("matmul")
        payload: Dict[str, Any] = {"slot_id": slot_id, "size": size, "dtype": dtype, **kwargs}
        return _post(p, payload, root=self._root, extra_headers=self._headers("POST", p, payload), verify_tls=self._verify_tls)

    def checkpoint(self, slot_id: str, ckpt_id: str, **kwargs: Any) -> Dict[str, Any]:
        """POST /cuda/checkpoint (or /edge/v1/gpu/checkpoint)."""
        p = self._path("checkpoint")
        payload: Dict[str, Any] = {"slot_id": slot_id, "ckpt_id": ckpt_id, **kwargs}
        return _post(p, payload, root=self._root, extra_headers=self._headers("POST", p, payload), verify_tls=self._verify_tls)

    def fork(self, from_ckpt: str, new_slot_id: str, **kwargs: Any) -> Dict[str, Any]:
        """POST /cuda/fork (or /edge/v1/gpu/fork)."""
        p = self._path("fork")
        payload: Dict[str, Any] = {"from_ckpt": from_ckpt, "new_slot_id": new_slot_id, **kwargs}
        return _post(p, payload, root=self._root, extra_headers=self._headers("POST", p, payload), verify_tls=self._verify_tls)

    def free(self, slot_id: str, **kwargs: Any) -> Dict[str, Any]:
        """POST /cuda/free (or /edge/v1/gpu/free)."""
        p = self._path("free")
        payload: Dict[str, Any] = {"slot_id": slot_id, **kwargs}
        return _post(p, payload, root=self._root, extra_headers=self._headers("POST", p, payload), verify_tls=self._verify_tls)


# ---------------------------------------------------------------------------
# Authenticated Multi-Tenant TLS 1.3 Edge Client
# ---------------------------------------------------------------------------


class EdgeClient:
    """Client for the production standard-Rust TLS 1.3 Edge Gateway (https://127.0.0.1:8446)."""

    def __init__(
        self,
        root: Optional[str] = None,
        *,
        token: Optional[str] = None,
        verify_tls: bool = True,
    ) -> None:
        self.root: str = (root or os.environ.get("CHRONOVM_EDGE_URL", _EDGE_ROOT)).rstrip("/")
        self.token: Optional[str] = token or os.environ.get("CHRONOVM_API_KEY") or None
        self.verify_tls: bool = verify_tls

    def _auth_headers(self) -> Dict[str, str]:
        return {"Authorization": f"Bearer {self.token}"} if self.token else {}

    def health(self) -> Dict[str, Any]:
        return _get("/edge/health", root=self.root, verify_tls=self.verify_tls)

    def register(self, org_id: str, email: str, password: str) -> Dict[str, Any]:
        """Register a new user (POST /edge/auth/register)."""
        return _post("/edge/auth/register", {"org_id": org_id, "email": email, "password": password}, root=self.root, verify_tls=self.verify_tls)

    def login(self, email: str, password: str) -> Dict[str, Any]:
        data = _post("/edge/auth/login", {"email": email, "password": password}, root=self.root, verify_tls=self.verify_tls)
        if data.get("session_token"):
            self.token = str(data["session_token"])
        return data

    def logout(self) -> Dict[str, Any]:
        return _post("/edge/auth/logout", {}, root=self.root, extra_headers=self._auth_headers(), verify_tls=self.verify_tls)

    def me(self) -> Dict[str, Any]:
        return _get("/edge/v1/me", root=self.root, extra_headers=self._auth_headers(), verify_tls=self.verify_tls)

    # ------------------------------------------------------------------
    # API Keys
    # ------------------------------------------------------------------

    def create_api_key(self, label: str, role: str = "developer") -> Dict[str, Any]:
        """Create an API key (POST /edge/v1/api-keys)."""
        return _post("/edge/v1/api-keys", {"label": label, "role": role}, root=self.root, extra_headers=self._auth_headers(), verify_tls=self.verify_tls)

    def list_api_keys(self) -> Dict[str, Any]:
        """List API keys (GET /edge/v1/api-keys)."""
        return _get("/edge/v1/api-keys", root=self.root, extra_headers=self._auth_headers(), verify_tls=self.verify_tls)

    def revoke_api_key(self, key_id: str) -> Dict[str, Any]:
        """Revoke an API key (DELETE /edge/v1/api-keys/<key_id>)."""
        return _request("DELETE", f"{self.root}/edge/v1/api-keys/{key_id}", None, _TIMEOUT, extra_headers=self._auth_headers(), verify_tls=self.verify_tls)

    # ------------------------------------------------------------------
    # Volumes
    # ------------------------------------------------------------------

    def create_volume(self, name: str, size_mib: int = 64) -> Dict[str, Any]:
        """Create a volume (POST /edge/v1/volumes)."""
        return _post("/edge/v1/volumes", {"name": name, "size_mib": size_mib}, root=self.root, extra_headers=self._auth_headers(), verify_tls=self.verify_tls)

    def list_volumes(self) -> Dict[str, Any]:
        """List volumes (GET /edge/v1/volumes)."""
        return _get("/edge/v1/volumes", root=self.root, extra_headers=self._auth_headers(), verify_tls=self.verify_tls)

    def delete_volume(self, volume_id: str) -> Dict[str, Any]:
        """Delete a volume (DELETE /edge/v1/volumes/<volume_id>)."""
        return _request("DELETE", f"{self.root}/edge/v1/volumes/{volume_id}", None, _TIMEOUT, extra_headers=self._auth_headers(), verify_tls=self.verify_tls)

    # ------------------------------------------------------------------
    # Templates
    # ------------------------------------------------------------------

    def build_dockerfile(self, name: str, dockerfile: str, files: Optional[Dict[str, str]] = None) -> Dict[str, Any]:
        """Build a Dockerfile template (POST /edge/v1/templates/dockerfile)."""
        payload: Dict[str, Any] = {"name": name, "dockerfile": dockerfile}
        if files:
            payload["files"] = files
        return _post("/edge/v1/templates/dockerfile", payload, root=self.root, extra_headers=self._auth_headers(), verify_tls=self.verify_tls)

    # ------------------------------------------------------------------
    # Sandboxes (advanced operations)
    # ------------------------------------------------------------------

    def signal_sandbox(self, vm_id: str) -> Dict[str, Any]:
        """Signal a sandbox (POST /edge/v1/sandboxes/<vm_id>/signal)."""
        return _post(f"/edge/v1/sandboxes/{vm_id}/signal", {}, root=self.root, extra_headers=self._auth_headers(), verify_tls=self.verify_tls)

    def hotplug_ram(self, vm_id: str, mem_mib: int) -> Dict[str, Any]:
        """Hot-plug RAM to a sandbox (POST /edge/v1/sandboxes/<vm_id>/hotplug)."""
        return _post(f"/edge/v1/sandboxes/{vm_id}/hotplug", {"mem_mib": mem_mib}, root=self.root, extra_headers=self._auth_headers(), verify_tls=self.verify_tls)

    def commit_volume(self, vm_id: str, volume_id: str = "") -> Dict[str, Any]:
        """Commit volume changes (POST /edge/v1/sandboxes/<vm_id>/commit-volume)."""
        payload: Dict[str, Any] = {}
        if volume_id:
            payload["volume_id"] = volume_id
        return _post(f"/edge/v1/sandboxes/{vm_id}/commit-volume", payload, root=self.root, extra_headers=self._auth_headers(), verify_tls=self.verify_tls)

    def exec_stream(self, vm_id: str, cmd: str, timeout_secs: int = 120) -> Any:
        """Execute a streaming command via SSE (POST /edge/v1/sandboxes/<vm_id>/exec/stream).
        
        Returns an iterator over SSE event data dicts.
        """
        url = f"{self.root}/edge/v1/sandboxes/{vm_id}/exec/stream"
        payload: Dict[str, Any] = {"cmd": cmd, "timeout_secs": timeout_secs}
        
        def stream_events() -> Any:
            body_bytes = json.dumps(payload).encode("utf-8")
            headers: Dict[str, str] = {"Content-Type": "application/json", "User-Agent": "chronovm-python/0.4.8"}
            if self.token:
                headers["Authorization"] = f"Bearer {self.token}"
            req = urllib.request.Request(url, data=body_bytes, headers=headers, method="POST")
            ctx = _ssl_context(self.verify_tls) if url.startswith("https://") else None
            try:
                with urllib.request.urlopen(req, timeout=timeout_secs, context=ctx) as resp:
                    for line in resp:
                        line_str = line.decode("utf-8", errors="replace").strip()
                        if line_str.startswith("data: "):
                            data_str = line_str[6:]
                            try:
                                data_json = json.loads(data_str)
                                if isinstance(data_json, dict):
                                    yield data_json
                            except json.JSONDecodeError:
                                pass
            except urllib.error.URLError as exc:
                raise ChronoVMError(f"Cannot reach {url}: {exc}") from exc
        
        return stream_events()

    def gpu(self) -> GpuBridge:
        return GpuBridge(f"{self.root}/edge/v1/gpu", api_key=self.token, verify_tls=self.verify_tls)

    def mcp(self, method: str, params: Optional[Dict[str, Any]] = None, req_id: int = 1) -> Dict[str, Any]:
        payload: Dict[str, Any] = {"jsonrpc": "2.0", "id": req_id, "method": method}
        if params is not None:
            payload["params"] = params
        return _post("/edge/v1/mcp", payload, root=self.root, extra_headers=self._auth_headers(), verify_tls=self.verify_tls)


# ---------------------------------------------------------------------------
# WebSocket PTY (RFC 6455, stdlib only)
# ---------------------------------------------------------------------------


class WebSocketPty:
    """RFC 6455 WebSocket PTY client using stdlib only (no external deps).

    Connects to ``GET /ws/pty/<vm_id>`` and provides a simple send/recv API.

    Usage::

        pty = sb.pty()
        pty.connect()
        pty.send("echo hello\\n")
        output = pty.recv()
        pty.close()
    """

    _OPCODE_TEXT: int = 0x1
    _OPCODE_BINARY: int = 0x2
    _OPCODE_CLOSE: int = 0x8
    _OPCODE_PING: int = 0x9
    _OPCODE_PONG: int = 0xA

    def __init__(self, vm_id: str, host: str = _API_ROOT) -> None:
        self._vm_id: str = vm_id
        self._host: str = host.rstrip("/")
        self._sock: Any = None
        self._connected: bool = False
        self._lock: threading.Lock = threading.Lock()

    def connect(self, timeout: int = 10) -> None:
        """Establish WebSocket connection via raw TCP + HTTP upgrade handshake."""
        import socket
        from urllib.parse import urlparse

        parsed = urlparse(self._host)
        ws_host: str = parsed.hostname or "127.0.0.1"
        ws_port: int = parsed.port or 80
        path: str = f"/ws/pty/{self._vm_id}"

        # Generate WebSocket key
        key_bytes = os.urandom(16)
        ws_key: str = base64.b64encode(key_bytes).decode("ascii")

        # Raw TCP connection
        sock = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
        sock.settimeout(timeout)
        sock.connect((ws_host, ws_port))

        # HTTP upgrade request
        upgrade_req = (
            f"GET {path} HTTP/1.1\r\n"
            f"Host: {ws_host}:{ws_port}\r\n"
            f"Upgrade: websocket\r\n"
            f"Connection: Upgrade\r\n"
            f"Sec-WebSocket-Key: {ws_key}\r\n"
            f"Sec-WebSocket-Version: 13\r\n"
            f"\r\n"
        )
        sock.sendall(upgrade_req.encode("ascii"))

        # Read handshake response (consume until \r\n\r\n)
        buf = b""
        while b"\r\n\r\n" not in buf:
            chunk = sock.recv(4096)
            if not chunk:
                break
            buf += chunk

        header_end = buf.find(b"\r\n\r\n")
        if header_end == -1:
            sock.close()
            raise ChronoVMError(f"WebSocket handshake failed for {path}")

        headers_raw = buf[:header_end].decode("ascii", errors="replace")
        status_line = headers_raw.split("\r\n")[0]
        if "101" not in status_line:
            sock.close()
            raise ChronoVMError(f"WebSocket upgrade rejected: {status_line}")

        self._sock = sock
        self._connected = True

    def _send_frame(self, data: bytes, opcode: int = _OPCODE_TEXT) -> None:
        """Send a masked WebSocket text/binary frame."""
        if self._sock is None:
            raise ChronoVMError("Not connected")
        frame_len = len(data)
        header = bytearray()
        header.append(0x80 | opcode)  # FIN + opcode

        mask_key = os.urandom(4)

        if frame_len < 126:
            header.append(0x80 | frame_len)
        elif frame_len < 65536:
            header.append(0x80 | 126)
            header.extend(struct.pack(">H", frame_len))
        else:
            header.append(0x80 | 127)
            header.extend(struct.pack(">Q", frame_len))

        header.extend(mask_key)

        masked = bytearray(len(data))
        for i, b in enumerate(data):
            masked[i] = b ^ mask_key[i % 4]

        with self._lock:
            self._sock.sendall(bytes(header) + bytes(masked))

    def _recv_frame(self, timeout: float = 5.0) -> Optional[str]:
        """Receive a WebSocket frame and return decoded text (or None on close)."""
        if self._sock is None:
            raise ChronoVMError("Not connected")
        self._sock.settimeout(timeout)

        def _read_exact(n: int) -> bytes:
            buf = b""
            while len(buf) < n:
                chunk = self._sock.recv(n - len(buf))
                if not chunk:
                    return buf
                buf += chunk
            return buf

        try:
            header = _read_exact(2)
            if len(header) < 2:
                return None

            fin = bool(header[0] & 0x80)
            opcode = header[0] & 0x0F
            masked = bool(header[1] & 0x80)
            payload_len = header[1] & 0x7F

            if payload_len == 126:
                ext = _read_exact(2)
                payload_len = struct.unpack(">H", ext)[0]
            elif payload_len == 127:
                ext = _read_exact(8)
                payload_len = struct.unpack(">Q", ext)[0]

            mask_key = _read_exact(4) if masked else b""
            payload = _read_exact(payload_len) if payload_len > 0 else b""

            if masked and len(mask_key) == 4:
                payload = bytes(b ^ mask_key[i % 4] for i, b in enumerate(payload))

            if opcode == self._OPCODE_CLOSE:
                self._send_frame(b"", self._OPCODE_CLOSE)
                self._connected = False
                return None

            if opcode == self._OPCODE_PING:
                self._send_frame(payload, self._OPCODE_PONG)
                return self._recv_frame(timeout)

            if not fin:
                # Continuation frame — accumulate
                while not fin:
                    h2 = _read_exact(2)
                    fin = bool(h2[0] & 0x80)
                    pl = h2[1] & 0x7F
                    if pl == 126:
                        pl = struct.unpack(">H", _read_exact(2))[0]
                    elif pl == 127:
                        pl = struct.unpack(">Q", _read_exact(8))[0]
                    payload += _read_exact(pl) if pl > 0 else b""

            return payload.decode("utf-8", errors="replace")

        except Exception:
            return None

    def send(self, text: str) -> None:
        """Send a text frame to the PTY."""
        self._send_frame(text.encode("utf-8"), self._OPCODE_TEXT)

    def recv(self, timeout: float = 5.0) -> Optional[str]:
        """Receive one text frame (auto-responds to pings). Returns None on close."""
        return self._recv_frame(timeout)

    def close(self) -> None:
        """Close the WebSocket PTY connection."""
        if self._sock is not None:
            try:
                self._send_frame(b"", self._OPCODE_CLOSE)
            except Exception:
                pass
            try:
                self._sock.close()
            except Exception:
                pass
            self._sock = None
            self._connected = False

    def __enter__(self) -> "WebSocketPty":
        self.connect()
        return self

    def __exit__(self, exc_type: object, exc: object, tb: object) -> None:
        self.close()

    def __repr__(self) -> str:
        return f"WebSocketPty(vm_id={self._vm_id!r}, connected={self._connected})"