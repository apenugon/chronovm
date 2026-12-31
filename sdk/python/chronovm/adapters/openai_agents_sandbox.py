"""OpenAI Agents SDK external sandbox provider for ChronoVM (zero dependencies).

Provides ``ChronoVMSandboxClient`` — a drop-in, stdlib-only wrapper implementing
the OpenAI Agents SDK external sandbox provider contract. Backed by bare-metal
Zen 5 Linux 6.12 KVM microVMs via ChronoVM Edge REST API.

This adapter enables ChronoVM microVMs as an execution backend for sandboxed
agent tool invocations (bash, text_editor, apply_patch) without importing
third-party libraries.

Usage::

    from openai_agents_sandbox import ChronoVMSandboxClient, ChronoVMSandboxClientOptions

    client = ChronoVMSandboxClient(
        base_url="https://chronovm.com",
        api_key="cvm_...",
    )
    options = ChronoVMSandboxClientOptions(vcpus=4, memory_mb=2048)
    session = client.create(options)

    # Execute code in sandbox
    result = session.exec("python3 -c 'print(2 + 2)'")
    assert result.exit_code == 0 and "4" in result.stdout

    # Persist workspace as checkpoint
    ckpt_id = session.persist_workspace()

    # Resume from checkpoint later
    state = session.state
    resumed = client.resume(state)
    assert resumed.read("probe.txt") == "isolated"

    # Clean shutdown
    client.delete(session)

The adapter implements:

- **ChronoVMSandboxClientOptions**: typed configuration (vcpus, memory, template, working_dir, timeout)
- **ChronoVMSandboxSessionState**: JSON-serializable state (vm_id, checkpoint_id, working_dir)
- **ChronoVMSandboxSession**: lifecycle (start, exec, read/write, checkpoint/fork, sleep/wake, shutdown)
- **ChronoVMSandboxClient**: factory (create, resume, delete, deserialize state)

All HTTP calls use the ChronoVM Edge REST API verbatim:

- Create: POST /edge/v1/sandboxes {"vcpus": 4, "memory_mb": 2048}
- Fork: POST /edge/v1/sandboxes {"template": ckpt_id}
- Exec: POST /edge/v1/sandboxes/{vm_id}/exec {"cmd": "..."}
- Checkpoint: POST /edge/v1/sandboxes/{vm_id}/checkpoint {"ckpt_id": "..."}
- Sleep: POST /edge/v1/sandboxes/{vm_id}/sleep
- Wake: POST /edge/v1/sandboxes/{vm_id}/wake
- Delete: DELETE /edge/v1/sandboxes/{vm_id}
"""

from __future__ import annotations

import base64
import json
import posixpath
import shlex
import time
import urllib.error
import urllib.parse
import urllib.request
from dataclasses import dataclass
from typing import Any, ClassVar, Dict, Final, Literal, Optional

__all__: list[str] = [
    "ChronoVMSandboxClientOptions",
    "ChronoVMSandboxSessionState",
    "ChronoVMSandboxSession",
    "ChronoVMSandboxClient",
]


@dataclass
class ChronoVMSandboxClientOptions:
    """Typed options for configuring a ChronoVM sandbox session.

    Serialized to dict for API calls; deserialized from dict for state reconstruction.

    Attributes:
        type: Provider identifier (always "chronovm").
        vcpus: Number of virtual CPUs (default 4).
        memory_mb: Memory allocation in MB (default 2048).
        template: Optional VM template name (default None).
        working_dir: Working directory inside sandbox (default "/workspace").
        timeout_seconds: Default command timeout (default 30.0).
    """

    type: Literal["chronovm"] = "chronovm"
    vcpus: int = 4
    memory_mb: int = 2048
    template: Optional[str] = None
    working_dir: str = "/workspace"
    timeout_seconds: float = 30.0

    def to_dict(self) -> Dict[str, Any]:
        """Serialize to JSON-compatible dict for API calls.

        Returns:
            Dict with all option fields (excluding None values for template).
        """
        result: Dict[str, Any] = {
            "type": self.type,
            "vcpus": self.vcpus,
            "memory_mb": self.memory_mb,
            "working_dir": self.working_dir,
            "timeout_seconds": self.timeout_seconds,
        }
        if self.template is not None:
            result["template"] = self.template
        return result

    @classmethod
    def from_dict(cls, data: Dict[str, Any]) -> "ChronoVMSandboxClientOptions":
        """Deserialize from dict, rejecting unknown keys.

        Args:
            data: Dict with option fields.

        Returns:
            New ChronoVMSandboxClientOptions instance.

        Raises:
            ValueError: If unknown keys are present.
        """
        known_keys: Final[set[str]] = {
            "type",
            "vcpus",
            "memory_mb",
            "template",
            "working_dir",
            "timeout_seconds",
        }
        unknown = set(data.keys()) - known_keys
        if unknown:
            raise ValueError(f"ChronoVMSandboxClientOptions: unknown keys {sorted(unknown)}")

        return cls(
            type=data.get("type", "chronovm"),
            vcpus=data.get("vcpus", 4),
            memory_mb=data.get("memory_mb", 2048),
            template=data.get("template"),
            working_dir=data.get("working_dir", "/workspace"),
            timeout_seconds=data.get("timeout_seconds", 30.0),
        )


@dataclass
class ChronoVMSandboxSessionState:
    """JSON-serializable state for persisting and resuming a sandbox session.

    Never stores API keys or credentials (they live on the client, not state).

    Attributes:
        type: Provider identifier (always "chronovm").
        backend_id: Backend identifier (always "chronovm").
        vm_id: ChronoVM virtual machine ID.
        ckpt_id: Optional checkpoint ID (if persisted).
        working_dir: Working directory (default "/workspace").
    """

    type: Literal["chronovm"] = "chronovm"
    backend_id: str = "chronovm"
    vm_id: str = ""
    ckpt_id: Optional[str] = None
    working_dir: str = "/workspace"

    def to_json(self) -> str:
        """Serialize to JSON string (no credentials stored).

        Returns:
            JSON string of session state.
        """
        return json.dumps({
            "type": self.type,
            "backend_id": self.backend_id,
            "vm_id": self.vm_id,
            "ckpt_id": self.ckpt_id,
            "working_dir": self.working_dir,
        })

    @classmethod
    def from_json(cls, raw: str | Dict[str, Any]) -> "ChronoVMSandboxSessionState":
        """Deserialize from JSON string or dict, rejecting unknown keys.

        Args:
            raw: JSON string or dict with state fields.

        Returns:
            New ChronoVMSandboxSessionState instance.

        Raises:
            ValueError: If unknown keys are present or malformed.
        """
        data: dict[str, Any]
        if isinstance(raw, str):
            parsed = json.loads(raw)
            if not isinstance(parsed, dict):
                raise ValueError("ChronoVMSandboxSessionState: expected JSON object")
            data = parsed
        else:
            data = raw

        known_keys: Final[set[str]] = {
            "type",
            "backend_id",
            "vm_id",
            "ckpt_id",
            "working_dir",
        }
        unknown = set(data.keys()) - known_keys
        if unknown:
            raise ValueError(f"ChronoVMSandboxSessionState: unknown keys {sorted(unknown)}")

        return cls(
            type=data.get("type", "chronovm"),
            backend_id=data.get("backend_id", "chronovm"),
            vm_id=data.get("vm_id", ""),
            ckpt_id=data.get("ckpt_id"),
            working_dir=data.get("working_dir", "/workspace"),
        )


@dataclass
class ExecResult:
    """Result of executing a command in a sandbox.

    Attributes:
        exit_code: Process exit code.
        stdout: Cleaned stdout output.
        stderr: Stderr output.
        success: True if exit_code == 0.
    """

    exit_code: int
    stdout: str
    stderr: str
    success: bool


class ChronoVMSandboxSession:
    """Single ChronoVM sandbox session lifecycle.

    Manages a microVM from creation through exec, file I/O, checkpointing,
    sleep/wake, and idempotent shutdown.

    Implements the OpenAI Agents SDK Sandbox contract:
        - ``running``: property indicating VM is alive.
        - ``start()``: no-op (already running from create).
        - ``exec(cmd, timeout)``: execute shell command.
        - ``read(path)`` / ``write(path, content)``: file I/O with traversal check.
        - ``persist_workspace()``: create Merkle CoW checkpoint.
        - ``hydrate_workspace(ckpt_id)``: fork from checkpoint.
        - ``sleep()`` / ``wake()``: suspend/resume VM.
        - ``shutdown()``: idempotent teardown.

    Attributes:
        state: Current session state (JSON-serializable).
        options: Client options for this session.
        client: Parent client for HTTP calls.
    """

    def __init__(
        self,
        client: "ChronoVMSandboxClient",
        state: ChronoVMSandboxSessionState,
        options: ChronoVMSandboxClientOptions,
    ) -> None:
        """Initialize session (called by client, not directly).

        Args:
            client: Parent ChronoVMSandboxClient.
            state: Session state (vm_id, ckpt_id, working_dir).
            options: Client options.
        """
        self._client = client
        self.state = state
        self.options = options
        self._running = True

    @property
    def running(self) -> bool:
        """Whether the VM is currently alive and usable."""
        return self._running

    def _exec_internal(self, cmd: str, timeout: Optional[float] = None) -> ExecResult:
        """Execute command via POST /edge/v1/sandboxes/{vm_id}/exec.

        Args:
            cmd: Shell command to execute.
            timeout: Optional timeout in seconds (default from options).

        Returns:
            ExecResult with exit_code, stdout, stderr.

        Raises:
            RuntimeError: If VM is not running.
        """
        if not self._running or not self.state.vm_id:
            raise RuntimeError("Sandbox session is not running")

        timeout_secs = timeout if timeout is not None else self.options.timeout_seconds
        resp = self._client._post(
            f"/edge/v1/sandboxes/{self.state.vm_id}/exec",
            {"cmd": cmd, "timeout_ms": int(timeout_secs * 1000)},
            timeout=timeout_secs + 5,
        )

        daemon = resp.get("daemon", {})
        if not isinstance(daemon, dict):
            daemon = resp

        exit_code = int(daemon.get("exit_code", 0))
        stdout = str(daemon.get("clean_stdout", daemon.get("stdout", "")))
        stderr = str(daemon.get("stderr", ""))

        return ExecResult(
            exit_code=exit_code,
            stdout=stdout,
            stderr=stderr,
            success=(exit_code == 0),
        )

    def start(self) -> None:
        """Start the session (no-op; already running from create/resume).

        Raises:
            RuntimeError: If session is not running.
        """
        if not self._running:
            raise RuntimeError("Session already shut down")

    def exec(self, cmd: str, timeout: Optional[float] = None) -> ExecResult:
        """Execute shell command in the sandbox.

        Args:
            cmd: Shell command.
            timeout: Optional timeout in seconds.

        Returns:
            ExecResult with exit_code, stdout, stderr.
        """
        return self._exec_internal(cmd, timeout)

    def _validate_path(self, path: str) -> str:
        """Validate and resolve path strictly inside working_dir (no .. traversal).

        Relative paths are joined against ``working_dir`` before normalization.
        Rejects both ``..`` escapes and prefix collisions (e.g. ``/workspace_evil``).
        """
        raw = path.strip()
        if not raw:
            raise ValueError("Path must not be empty")
        working = posixpath.normpath(self.options.working_dir)
        joined = raw if raw.startswith("/") else posixpath.join(working, raw)
        resolved = posixpath.normpath(joined)
        if resolved != working and not resolved.startswith(working + "/"):
            raise ValueError(f"Path {path!r} escapes working_dir {working!r}")
        return resolved

    def read(self, path: str) -> str:
        """Read file from sandbox via base64-safe shell transfer."""
        validated = self._validate_path(path)
        result = self._exec_internal(f"base64 {shlex.quote(validated)} | tr -d '\\n\\r '")
        if not result.success:
            raise RuntimeError(f"Failed to read {path}: {result.stderr}")
        payload = result.stdout.strip()
        return base64.b64decode(payload).decode("utf-8") if payload else ""

    def write(self, path: str, content: str) -> None:
        """Write file to sandbox (base64-safe shell transfer).

        Args:
            path: File path (must be within working_dir, no ..).
            content: String content to write.

        Raises:
            ValueError: If path traversal detected.
            RuntimeError: If session not running or write fails.
        """
        validated = self._validate_path(path)
        encoded = base64.b64encode(content.encode("utf-8")).decode("ascii")
        q_path = shlex.quote(validated)
        q_b64 = shlex.quote(encoded)

        # mkdir -p + base64 decode + write
        cmd = f"mkdir -p \"$(dirname {q_path})\" && printf %s {q_b64} | base64 -d > {q_path}"
        result = self._exec_internal(cmd)
        if not result.success:
            raise RuntimeError(f"Failed to write {path}: {result.stderr}")

    def persist_workspace(self) -> str:
        """Create Merkle CoW checkpoint of this session's workspace.

        POST /edge/v1/sandboxes/{vm_id}/checkpoint {"ckpt_id": "..."}

        Returns:
            Checkpoint ID.

        Raises:
            RuntimeError: If session not running or checkpoint fails.
        """
        if not self._running or not self.state.vm_id:
            raise RuntimeError("Sandbox session is not running")

        ckpt_id = f"agents-{self.state.vm_id}-{int(time.time() * 1000)}"
        self._client._post(
            f"/edge/v1/sandboxes/{self.state.vm_id}/checkpoint",
            {"ckpt_id": ckpt_id},
        )
        self.state.ckpt_id = ckpt_id
        return ckpt_id

    def hydrate_workspace(self, ckpt_id: str) -> "ChronoVMSandboxSession":
        """Fork new session from checkpoint (Merkle CoW child VM).

        POST /edge/v1/sandboxes {"template": ckpt_id}

        Args:
            ckpt_id: Checkpoint ID to fork from.

        Returns:
            New ChronoVMSandboxSession for the forked child VM.

        Raises:
            RuntimeError: If fork fails.
        """
        resp = self._client._post("/edge/v1/sandboxes", {"template": ckpt_id})
        child_vm_id = str(resp.get("vm_id") or resp.get("id") or "")
        if not child_vm_id:
            raise RuntimeError(f"ChronoVM hydrate_workspace failed: {resp!r}")

        child_state = ChronoVMSandboxSessionState(
            vm_id=child_vm_id,
            ckpt_id=ckpt_id,
            working_dir=self.options.working_dir,
        )
        return ChronoVMSandboxSession(self._client, child_state, self.options)

    def sleep(self) -> None:
        """Suspend the VM (POST /edge/v1/sandboxes/{vm_id}/sleep).

        Raises:
            RuntimeError: If session not running or sleep fails.
        """
        if not self._running or not self.state.vm_id:
            raise RuntimeError("Sandbox session is not running")

        self._client._post(f"/edge/v1/sandboxes/{self.state.vm_id}/sleep", {})
        self._running = False

    def wake(self) -> None:
        """Resume the VM (POST /edge/v1/sandboxes/{vm_id}/wake).

        Raises:
            RuntimeError: If session not running or wake fails.
        """
        if self._running or not self.state.vm_id:
            raise RuntimeError("Sandbox session is not sleeping")

        self._client._post(f"/edge/v1/sandboxes/{self.state.vm_id}/wake", {})
        self._running = True

    def shutdown(self) -> None:
        """Destroy the VM and release resources (idempotent).

        DELETE /edge/v1/sandboxes/{vm_id}

        Safe to call multiple times.
        """
        if not self.state.vm_id:
            return

        self._client._delete(f"/edge/v1/sandboxes/{self.state.vm_id}")
        self._running = False
        self.state.vm_id = ""


class ChronoVMSandboxClient:
    """ChronoVM external sandbox provider for OpenAI Agents SDK.

    Implements the client contract for creating, resuming, and deleting
    sandbox sessions. Holds API credentials and base URL (never in options/state).

    Usage::

        client = ChronoVMSandboxClient(
            base_url="https://chronovm.com",
            api_key="cvm_...",
        )
        options = ChronoVMSandboxClientOptions(vcpus=4, memory_mb=2048)
        session = client.create(options)
        # ... use session ...
        client.delete(session)

    Attributes:
        backend_id: Provider identifier (ClassVar, always "chronovm").
    """

    backend_id: ClassVar[str] = "chronovm"

    def __init__(self, base_url: str, api_key: str) -> None:
        """Initialize client with credentials.

        Args:
            base_url: ChronoVM Edge API base URL.
            api_key: API key (held on client, never in state).
        """
        self._base_url = base_url.rstrip("/")
        self._api_key = api_key

    def _post(self, path: str, body: Dict[str, Any], timeout: Optional[float] = 30.0) -> Dict[str, Any]:
        """Make POST request to ChronoVM Edge API.

        Args:
            path: API endpoint path.
            body: JSON request body.
            timeout: Request timeout in seconds.

        Returns:
            JSON response dict.

        Raises:
            urllib.error.URLError: On HTTP failure.
        """
        url = f"{self._base_url}{path}"
        data = json.dumps(body).encode("utf-8")
        req = urllib.request.Request(
            url,
            data=data,
            headers={
                "Authorization": f"Bearer {self._api_key}",
                "Content-Type": "application/json",
            },
            method="POST",
        )

        with urllib.request.urlopen(req, timeout=timeout) as resp:
            raw_bytes: bytes = resp.read()
            parsed: object = json.loads(raw_bytes.decode("utf-8")) if raw_bytes else {}
            return parsed if isinstance(parsed, dict) else {"result": parsed}

    def _delete(self, path: str, timeout: Optional[float] = 10.0) -> None:
        """Make idempotent DELETE request to ChronoVM Edge API (treats 404 as already deleted)."""
        url = f"{self._base_url}{path}"
        req = urllib.request.Request(
            url,
            headers={"Authorization": f"Bearer {self._api_key}"},
            method="DELETE",
        )

        try:
            with urllib.request.urlopen(req, timeout=timeout) as resp:
                resp.read()
        except urllib.error.HTTPError as exc:
            if exc.code != 404:
                raise

    def create(
        self,
        options: Optional[ChronoVMSandboxClientOptions] = None,
        manifest: Optional[Dict[str, Any]] = None,
        snapshot: Optional[Dict[str, Any]] = None,
    ) -> ChronoVMSandboxSession:
        """Create a new ChronoVM sandbox session.

        POST /edge/v1/sandboxes {"vcpus": 4, "memory_mb": 2048}

        Args:
            options: Client options (default: ChronoVMSandboxClientOptions()).
            manifest: Optional manifest (unused, for API compat).
            snapshot: Optional snapshot (unused, for API compat).

        Returns:
            New ChronoVMSandboxSession.

        Raises:
            RuntimeError: If creation fails.
        """
        opts = options if options is not None else ChronoVMSandboxClientOptions()
        body: Dict[str, Any] = {
            "vcpus": opts.vcpus,
            "memory_mb": opts.memory_mb,
        }
        if opts.template is not None:
            body["template"] = opts.template

        resp = self._post("/edge/v1/sandboxes", body)
        vm_id = str(resp.get("vm_id") or resp.get("id") or "")
        if not vm_id:
            raise RuntimeError(f"ChronoVM create did not return vm_id: {resp!r}")

        state = ChronoVMSandboxSessionState(vm_id=vm_id, working_dir=opts.working_dir)
        return ChronoVMSandboxSession(self, state, opts)

    def resume(self, state: ChronoVMSandboxSessionState) -> ChronoVMSandboxSession:
        """Resume an existing session from state.

        Args:
            state: Session state with vm_id and optional ckpt_id.

        Returns:
            ChronoVMSandboxSession.

        Raises:
            RuntimeError: If resume fails (e.g., vm_id not found).
        """
        opts = ChronoVMSandboxClientOptions(working_dir=state.working_dir)

        if state.ckpt_id:
            resp = self._post("/edge/v1/sandboxes", {"template": state.ckpt_id})
            new_vm_id = str(resp.get("vm_id") or resp.get("id") or "")
            if not new_vm_id:
                raise RuntimeError(f"ChronoVM resume (fork) failed: {resp!r}")
            resumed_state = ChronoVMSandboxSessionState(
                vm_id=new_vm_id,
                ckpt_id=state.ckpt_id,
                working_dir=state.working_dir,
            )
            return ChronoVMSandboxSession(self, resumed_state, opts)
        else:
            # Otherwise, wake the existing VM
            if not state.vm_id:
                raise RuntimeError("ChronoVM resume: state has no vm_id or ckpt_id")
            self._post(f"/edge/v1/sandboxes/{state.vm_id}/wake", {})
            resumed_state = ChronoVMSandboxSessionState(
                vm_id=state.vm_id,
                ckpt_id=state.ckpt_id,
                working_dir=state.working_dir,
            )
            return ChronoVMSandboxSession(self, resumed_state, opts)

    def delete(
        self, state_or_session: ChronoVMSandboxSessionState | ChronoVMSandboxSession
    ) -> None:
        """Delete a session (idempotent teardown).

        Args:
            state_or_session: State or session to delete.
        """
        if isinstance(state_or_session, ChronoVMSandboxSession):
            state_or_session.shutdown()
        elif state_or_session.vm_id:
            self._delete(f"/edge/v1/sandboxes/{state_or_session.vm_id}")

    def deserialize_session_state(self, raw: str | Dict[str, Any]) -> ChronoVMSandboxSessionState:
        """Deserialize session state from JSON string or dict.

        Args:
            raw: JSON string or dict.

        Returns:
            ChronoVMSandboxSessionState.

        Raises:
            ValueError: If malformed or unknown keys.
        """
        return ChronoVMSandboxSessionState.from_json(raw)