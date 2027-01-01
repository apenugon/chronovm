# Copyright 2026 ChronoVM Contributors
# SPDX-License-Identifier: Apache-2.0

"""
open-webui-chronovm: an Open WebUI Tool & Code Execution integration backed by
ChronoVM bare-metal AMD Zen 5 / Linux 6.12 KVM microVMs.

The package is stdlib-only at runtime. It exposes:

- :class:`ChronoVMBackend` -- a thin, typed client for the ChronoVM Edge REST API.
- :class:`Tools` -- an Open WebUI community tool (nested ``Valves``, async tool
  methods, optional ``__event_emitter__`` callback) that provisions a microVM and
  runs code/commands inside it.

Both are importable and also usable as a single-file drop-in pasted directly into
the Open WebUI *Workspace -> Tools* editor (see ``chronovm_openwebui_tool.py``).
"""

from __future__ import annotations

import base64
import json
import os
import re
import shlex
import urllib.error
import urllib.request
from dataclasses import dataclass, field
from typing import Any, Awaitable, Callable, Dict, List, Optional, Tuple

__all__ = [
    "ChronoVMBackend",
    "ChronoVMError",
    "SandboxNotFoundError",
    "SandboxInfo",
    "ExecResult",
    "Tools",
    "Valves",
    "EventEmitter",
]

__version__ = "0.1.0"

# ---------------------------------------------------------------------------
# ChronoVM Edge REST wire-format constants (mirrors opensandbox_chronovm.backend)
# ---------------------------------------------------------------------------

_CMD_DONE_RE = re.compile(r"(?:\r?\n)?__CMD_DONE__:(-?\d+)\s*$")
_ENV_KEY_RE = re.compile(r"^[A-Za-z_][A-Za-z0-9_]*$")

DEFAULT_BASE_URL = "https://chronovm.com"
DEFAULT_TEMPLATE = "coding-agent"

# An optional ``__event_emitter__`` async callback is injected by Open WebUI.
# Its exact shape is internal to Open WebUI, so we type it loosely as an async
# callable taking a single dict payload. ``None`` means "no emitter available".
EventEmitter = Callable[[Dict[str, Any]], Awaitable[None]]


class ChronoVMError(Exception):
    """Raised for ChronoVM API errors or transport/parse failures."""


class SandboxNotFoundError(Exception):
    """Raised when a sandbox ID is not found on the ChronoVM Edge."""


@dataclass
class SandboxInfo:
    """Sandbox state information returned by ChronoVM."""

    id: str
    status: str
    template: Optional[str] = None
    vcpus: int = 1
    memory_mb: int = 512
    env: Dict[str, str] = field(default_factory=dict)
    created_at: str = ""
    timeout_secs: int = 3600


@dataclass
class ExecResult:
    """Result of a command executed inside a sandbox."""

    exit_code: int
    stdout: str
    stderr: str


class ChronoVMBackend:
    """
    Typed client for the ChronoVM Edge REST API.

    Uses bare-metal AMD Zen 5 Linux 6.12 KVM microVMs. Zero runtime dependencies
    beyond the Python standard library (``urllib``). Secrets are injected via
    base64-wrapped shell scripts and are never written to disk.
    """

    def __init__(
        self,
        api_base: str = DEFAULT_BASE_URL,
        api_key: Optional[str] = None,
        timeout_secs: int = 60,
    ) -> None:
        """
        Args:
            api_base: Base URL for the ChronoVM Edge (default ``https://chronovm.com``).
            api_key: API key; defaults to the ``CHRONOVM_API_KEY`` env var when unset.
            timeout_secs: Per-request HTTP timeout in seconds.
        """
        resolved_key: str
        if api_key is not None:
            resolved_key = api_key
        else:
            resolved_key = os.environ.get("CHRONOVM_API_KEY", "")
        self.api_base: str = api_base.rstrip("/")
        self.api_key: str = resolved_key
        self.timeout_secs: int = timeout_secs

    # -- low-level transport -------------------------------------------------

    def _request(
        self,
        method: str,
        path: str,
        data: Optional[Dict[str, Any]] = None,
    ) -> Tuple[int, Dict[str, Any]]:
        """Perform an HTTP request against the ChronoVM Edge.

        Returns a ``(status_code, json_body)`` tuple. ``HTTPError`` responses are
        normalised to the same shape (their body is parsed as JSON when possible),
        so callers only need to branch on the integer status.
        """
        url: str = f"{self.api_base}{path}"
        headers: Dict[str, str] = {
            "Authorization": f"Bearer {self.api_key}",
            "Content-Type": "application/json",
        }

        body_bytes: Optional[bytes]
        if data is not None:
            body_bytes = json.dumps(data).encode("utf-8")
        else:
            body_bytes = None

        req = urllib.request.Request(
            url, data=body_bytes, headers=headers, method=method
        )

        try:
            with urllib.request.urlopen(  # noqa: S310 - trusted https base
                req, timeout=self.timeout_secs
            ) as resp:
                status: int = resp.status
                resp_body: str = resp.read().decode("utf-8")
                return (status, _parse_json_body(resp_body))
        except urllib.error.HTTPError as exc:
            resp_body = exc.read().decode("utf-8", errors="replace")
            json_resp: Dict[str, Any]
            if resp_body:
                try:
                    json_resp = json.loads(resp_body)
                except json.JSONDecodeError:
                    json_resp = {"error": resp_body}
            else:
                json_resp = {}
            return (exc.code, json_resp)
        except urllib.error.URLError as exc:
            raise ChronoVMError(f"Request failed: {exc.reason}") from exc

    # -- lifecycle -----------------------------------------------------------

    def create_sandbox(
        self,
        template: Optional[str] = None,
        oci_image: Optional[str] = None,
        vcpus: int = 1,
        memory_mb: int = 512,
        env: Optional[Dict[str, str]] = None,
        timeout_secs: int = 3600,
    ) -> SandboxInfo:
        """Create a new microVM sandbox.

        Raises:
            ValueError: If neither ``template`` nor ``oci_image`` is provided, or
                if ``vcpus``/``memory_mb`` are out of range.
            ChronoVMError: If the create call fails.
        """
        if template is None and oci_image is None:
            raise ValueError("Either template or oci_image must be provided")
        _validate_shape(vcpus, memory_mb)

        payload: Dict[str, Any] = {
            "vcpus": vcpus,
            "memory_mb": memory_mb,
            "timeout_secs": timeout_secs,
        }
        if template is not None:
            payload["template"] = template
        if oci_image is not None:
            payload["oci_image"] = oci_image
        if env is not None:
            payload["env"] = env

        status, resp = self._request("POST", "/edge/v1/sandboxes", payload)
        if status not in (200, 201):
            raise ChronoVMError(
                f"Create sandbox failed ({status}): {_error_message(resp)}"
            )
        return self._parse_sandbox_info(resp)

    def get_sandbox(self, sandbox_id: str) -> SandboxInfo:
        """Fetch sandbox info.

        Raises:
            SandboxNotFoundError: If the sandbox does not exist (404).
            ChronoVMError: On other failures.
        """
        status, resp = self._request("GET", f"/edge/v1/sandboxes/{sandbox_id}")
        if status == 404:
            raise SandboxNotFoundError(f"Sandbox {sandbox_id} not found")
        if status != 200:
            raise ChronoVMError(
                f"Get sandbox failed ({status}): {_error_message(resp)}"
            )
        return self._parse_sandbox_info(resp)

    def list_sandboxes(
        self, state: Optional[str] = None, limit: int = 100
    ) -> List[SandboxInfo]:
        """List sandboxes, optionally filtered by ``state``."""
        path: str = f"/edge/v1/sandboxes?limit={limit}"
        if state:
            path += f"&state={state}"
        status, resp = self._request("GET", path)
        if status != 200:
            raise ChronoVMError(
                f"List sandboxes failed ({status}): {_error_message(resp)}"
            )
        sandboxes: List[Dict[str, Any]] = _as_dict_list(resp.get("sandboxes"))
        return [self._parse_sandbox_info(item) for item in sandboxes]

    def exec_command(
        self,
        sandbox_id: str,
        command: str,
        args: Optional[List[str]] = None,
        env: Optional[Dict[str, str]] = None,
        timeout_secs: int = 300,
    ) -> ExecResult:
        """Execute a command in the sandbox.

        ``env`` values are secret-safely injected via a base64-wrapped shell
        script so they never appear in the process argument list in plain text.
        The trailing ``__CMD_DONE__:<code>`` marker is stripped from stdout and,
        when the daemon omits an explicit ``exit_code``, recovered from it.
        """
        full_command: str = command
        if args:
            full_command = " ".join([command] + list(args))

        cmd_to_send: str
        if env:
            cmd_to_send = _wrap_with_env(full_command, env)
        else:
            cmd_to_send = full_command

        payload: Dict[str, Any] = {
            "command": cmd_to_send,
            "timeout_secs": timeout_secs,
        }
        if env is not None:
            payload["env"] = env

        status, resp = self._request(
            "POST", f"/edge/v1/sandboxes/{sandbox_id}/exec", payload
        )
        if status == 404:
            raise SandboxNotFoundError(f"Sandbox {sandbox_id} not found")
        if status != 200:
            raise ChronoVMError(
                f"Exec failed ({status}): {_error_message(resp, 'exec request failed')}"
            )

        daemon: Dict[str, Any]
        daemon_raw = resp.get("daemon")
        daemon = daemon_raw if isinstance(daemon_raw, dict) else {}

        raw_stdout: str = _first_string(
            resp.get("stdout"),
            daemon.get("clean_stdout"),
            daemon.get("stdout"),
            daemon.get("output", ""),
        )
        raw_stderr: str = _first_string(resp.get("stderr"), daemon.get("stderr", ""))

        exit_code_val: Optional[int] = _coerce_int(
            resp.get("exit_code"), daemon.get("exit_code")
        )

        match = _CMD_DONE_RE.search(raw_stdout)
        if match:
            if exit_code_val is None:
                exit_code_val = int(match.group(1))
            raw_stdout = raw_stdout[: match.start()]

        return ExecResult(
            exit_code=exit_code_val if exit_code_val is not None else 0,
            stdout=raw_stdout,
            stderr=raw_stderr,
        )

    def pause_sandbox(self, sandbox_id: str) -> None:
        """Pause a sandbox (sleep state)."""
        self._transition(sandbox_id, "sleep")

    def resume_sandbox(self, sandbox_id: str) -> None:
        """Resume a sandbox (wake state)."""
        self._transition(sandbox_id, "wake")

    def _transition(self, sandbox_id: str, verb: str) -> None:
        status, resp = self._request(
            "POST", f"/edge/v1/sandboxes/{sandbox_id}/{verb}", {}
        )
        if status == 404:
            raise SandboxNotFoundError(f"Sandbox {sandbox_id} not found")
        if status not in (200, 204):
            raise ChronoVMError(
                f"{verb.capitalize()} failed ({status}): {_error_message(resp)}"
            )

    def snapshot_sandbox(self, sandbox_id: str) -> str:
        """Checkpoint a sandbox and return its checkpoint ID (for forking)."""
        status, resp = self._request(
            "POST", f"/edge/v1/sandboxes/{sandbox_id}/checkpoint", {}
        )
        if status == 404:
            raise SandboxNotFoundError(f"Sandbox {sandbox_id} not found")
        if status not in (200, 201):
            raise ChronoVMError(
                f"Snapshot failed ({status}): {_error_message(resp)}"
            )

        daemon_raw = resp.get("daemon")
        daemon: Dict[str, Any] = daemon_raw if isinstance(daemon_raw, dict) else {}
        checkpoint_id = _first_optional_string(
            resp.get("checkpoint_id"),
            resp.get("ckpt_id"),
            daemon.get("checkpoint_id"),
            daemon.get("ckpt_id"),
            resp.get("id"),
        )
        if checkpoint_id is None:
            raise ChronoVMError(f"Checkpoint response missing checkpoint_id: {resp}")
        return checkpoint_id

    def fork_sandbox(
        self, checkpoint_id: str, vcpus: int = 1, memory_mb: int = 512
    ) -> SandboxInfo:
        """Fork a new sandbox from a checkpoint (``template=checkpoint_id``)."""
        _validate_shape(vcpus, memory_mb)
        payload: Dict[str, Any] = {
            "template": checkpoint_id,
            "vcpus": vcpus,
            "memory_mb": memory_mb,
        }
        status, resp = self._request("POST", "/edge/v1/sandboxes", payload)
        if status not in (200, 201):
            raise ChronoVMError(
                f"Fork failed ({status}): {_error_message(resp)}"
            )
        return self._parse_sandbox_info(resp)

    def delete_sandbox(self, sandbox_id: str) -> None:
        """Delete a sandbox. Idempotent: a 404 (already gone) is treated as success."""
        status, resp = self._request("DELETE", f"/edge/v1/sandboxes/{sandbox_id}")
        if status == 404:
            return
        if status not in (200, 204):
            raise ChronoVMError(
                f"Delete failed ({status}): {_error_message(resp)}"
            )

    # -- parsing -------------------------------------------------------------

    def _parse_sandbox_info(self, resp: Dict[str, Any]) -> SandboxInfo:
        daemon_raw = resp.get("daemon")
        daemon: Dict[str, Any] = daemon_raw if isinstance(daemon_raw, dict) else {}
        sandbox_id = _first_optional_string(
            resp.get("id"),
            resp.get("vm_id"),
            resp.get("sandbox_id"),
            daemon.get("vm_id"),
            daemon.get("id"),
        )
        if sandbox_id is None:
            raise ChronoVMError(f"Response missing 'id'/'vm_id': {resp}")

        default_status: str = "running" if resp.get("ok") is True else "unknown"
        status = _first_optional_string(
            resp.get("status"), daemon.get("status")
        ) or default_status

        env_raw = resp.get("env", {})
        env: Dict[str, str] = (
            {str(k): str(v) for k, v in env_raw.items()}
            if isinstance(env_raw, dict)
            else {}
        )

        return SandboxInfo(
            id=sandbox_id,
            status=str(status),
            template=_first_optional_string(resp.get("template"), daemon.get("template")),
            vcpus=_coerce_int(resp.get("vcpus"), daemon.get("vcpus")) or 1,
            memory_mb=_coerce_int(resp.get("memory_mb"), daemon.get("memory_mb")) or 512,
            env=env,
            created_at=str(resp.get("created_at", "")),
            timeout_secs=_coerce_int(resp.get("timeout_secs")) or 3600,
        )


# ---------------------------------------------------------------------------
# Module-level helpers (kept private; typed for mypy --strict)
# ---------------------------------------------------------------------------


def _parse_json_body(resp_body: str) -> Dict[str, Any]:
    if not resp_body:
        return {}
    try:
        parsed = json.loads(resp_body)
    except json.JSONDecodeError as exc:
        raise ChronoVMError(f"Invalid JSON response: {exc}") from exc
    if isinstance(parsed, dict):
        return parsed
    return {"value": parsed}


def _error_message(resp: Dict[str, Any], default: str = "") -> str:
    for key in ("error", "message", "detail"):
        val = resp.get(key)
        if isinstance(val, str) and val:
            return val
    if default:
        return default
    return str(resp)


def _first_string(*values: Any) -> str:
    for val in values:
        if val is not None:
            return str(val)
    return ""


def _first_optional_string(*values: Any) -> Optional[str]:
    for val in values:
        if val is not None and val != "":
            return str(val)
    return None


def _coerce_int(*values: Any) -> Optional[int]:
    for val in values:
        if val is None:
            continue
        try:
            return int(val)
        except (TypeError, ValueError):
            continue
    return None


def _as_dict_list(value: Any) -> List[Dict[str, Any]]:
    if isinstance(value, list):
        return [item for item in value if isinstance(item, dict)]
    return []


def _validate_shape(vcpus: int, memory_mb: int) -> None:
    if vcpus < 1 or vcpus > 32:
        raise ValueError(f"vcpus must be 1-32, got {vcpus}")
    if memory_mb < 128:
        raise ValueError(f"memory_mb must be >= 128, got {memory_mb}")


def _wrap_with_env(full_command: str, env: Dict[str, str]) -> str:
    """Secret-safe env injection: validate keys, then wrap the command in a
    base64-encoded shell script so secret values never appear as plain argv."""
    exports: List[str] = []
    for key, val in env.items():
        if not _ENV_KEY_RE.match(key):
            raise ValueError(f"Invalid environment variable name: {key!r}")
        exports.append(f"export {key}={shlex.quote(val)}")
    wrapped: str = "\n".join(exports + [full_command])
    b64: str = base64.b64encode(wrapped.encode("utf-8")).decode("ascii")
    return f'sh -c "$(printf %s {b64} | base64 -d)"'


# ---------------------------------------------------------------------------
# Valves: Pydantic BaseModel when available, dataclass fallback otherwise.
# ---------------------------------------------------------------------------


def _build_valves() -> Any:
    """Build the ``Valves`` config class.

    Open WebUI ships Pydantic v2, so we prefer a ``BaseModel`` subclass (this is
    what the Open WebUI Valves spec/UI reads via ``Valves.schema()``). For tests
    and ``mypy --strict`` without Pydantic installed we fall back to a
    ``dataclass`` with the same field names, defaults and docstrings.
    """
    try:
        from pydantic import BaseModel, Field  # type: ignore[import-not-found]
    except Exception:  # pragma: no cover - exercised only without pydantic
        return _make_dataclass_valves()

    class Valves(BaseModel):  # type: ignore[misc]
        """Global configuration valves for the ChronoVM Open WebUI tool."""

        CHRONOVM_API_KEY: str = Field(
            default="",
            description=(
                "ChronoVM API key. Leave blank to read from the CHRONOVM_API_KEY "
                "environment variable. Never persisted to disk by the tool."
            ),
        )
        CHRONOVM_BASE_URL: str = Field(
            default=DEFAULT_BASE_URL,
            description="ChronoVM Edge base URL.",
        )
        TEMPLATE: str = Field(
            default=DEFAULT_TEMPLATE,
            description=(
                "Default microVM template used when creating a sandbox "
                "(e.g. 'coding-agent')."
            ),
        )
        VCPUS: int = Field(
            default=1,
            description="Number of vCPUs for the microVM (1-32).",
            ge=1,
            le=32,
        )
        MEMORY_MB: int = Field(
            default=512,
            description="Memory in MB for the microVM (>= 128).",
            ge=128,
        )
        EXEC_TIMEOUT_SECS: int = Field(
            default=300,
            description="Per-command execution timeout in seconds.",
        )
        PYTHON_VERSION: str = Field(
            default="3",
            description="Python major version to run code with inside the VM.",
        )

    return Valves


def _make_dataclass_valves() -> Any:
    """Dataclass fallback mirroring :func:`_build_valves` field-for-field."""

    @dataclass
    class Valves:
        """Global configuration valves for the ChronoVM Open WebUI tool (fallback)."""

        CHRONOVM_API_KEY: str = ""
        CHRONOVM_BASE_URL: str = DEFAULT_BASE_URL
        TEMPLATE: str = DEFAULT_TEMPLATE
        VCPUS: int = 1
        MEMORY_MB: int = 512
        EXEC_TIMEOUT_SECS: int = 300
        PYTHON_VERSION: str = "3"

    return Valves


Valves = _build_valves()


# ---------------------------------------------------------------------------
# Open WebUI Tool
# ---------------------------------------------------------------------------


class Tools:
    """Open WebUI community tool: run code & commands in ChronoVM microVMs.

    Follows the Open WebUI community Tool standard: a module-level docstring
    frontmatter block (title/author/version/license), a nested ``Valves``
    config class, and ``async def`` tool methods with an optional
    ``__event_emitter__`` callback injected by Open WebUI.
    """

    def __init__(self) -> None:
        # ``valves`` is overwritten by Open WebUI (module.Valves(**valves)).
        # Default to a fresh instance so direct instantiation also works.
        self.valves: Any = Valves()
        self._backends: Dict[str, ChronoVMBackend] = {}

    # -- helpers -------------------------------------------------------------

    def _backend(self) -> ChronoVMBackend:
        valves = self.valves
        key: Optional[str] = getattr(valves, "CHRONOVM_API_KEY", None)
        base_url: str = getattr(valves, "CHRONOVM_BASE_URL", DEFAULT_BASE_URL)
        return ChronoVMBackend(
            api_base=base_url or DEFAULT_BASE_URL,
            api_key=key or None,
            timeout_secs=int(getattr(valves, "EXEC_TIMEOUT_SECS", 300)) + 30,
        )

    @staticmethod
    async def _emit(emitter: Optional[EventEmitter], description: str) -> None:
        if emitter is None:
            return
        try:
            await emitter({"type": "status", "data": {"description": description}})
        except Exception:
            # An emitter failure must never break the tool call.
            pass

    # -- tool methods --------------------------------------------------------

    async def create_sandbox(
        self,
        template: str = "",
        vcpus: int = 0,
        memory_mb: int = 0,
        __event_emitter__: Optional[EventEmitter] = None,
    ) -> Dict[str, Any]:
        """
        :param template: MicroVM template to instantiate. Defaults to the configured TEMPLATE valve.
        :param vcpus: Number of vCPUs (1-32). 0 uses the configured VCPUS valve.
        :param memory_mb: Memory in MB (>= 128). 0 uses the configured MEMORY_MB valve.
        :return: A dict describing the created sandbox (id, status, template, ...).
        """
        await self._emit(__event_emitter__, "Creating ChronoVM microVM sandbox...")
        backend = self._backend()
        tpl = template or str(getattr(self.valves, "TEMPLATE", DEFAULT_TEMPLATE))
        vc = vcpus or int(getattr(self.valves, "VCPUS", 1))
        mem = memory_mb or int(getattr(self.valves, "MEMORY_MB", 512))

        info = backend.create_sandbox(template=tpl, vcpus=vc, memory_mb=mem)
        await self._emit(
            __event_emitter__, f"Sandbox ready: {info.id} ({info.status})"
        )
        return _sandbox_info_to_dict(info)

    async def exec_command(
        self,
        sandbox_id: str,
        command: str,
        args: Optional[List[str]] = None,
        __event_emitter__: Optional[EventEmitter] = None,
    ) -> Dict[str, Any]:
        """
        :param sandbox_id: ID of an existing sandbox to run the command in.
        :param command: Shell command to execute inside the microVM.
        :param args: Optional list of arguments appended to the command.
        :return: A dict with exit_code, stdout and stderr.
        """
        await self._emit(__event_emitter__, f"Executing command in {sandbox_id}...")
        backend = self._backend()
        timeout_secs = int(getattr(self.valves, "EXEC_TIMEOUT_SECS", 300))
        result = backend.exec_command(
            sandbox_id=sandbox_id,
            command=command,
            args=args,
            timeout_secs=timeout_secs,
        )
        await self._emit(
            __event_emitter__, f"Command finished (exit={result.exit_code})"
        )
        return {
            "exit_code": result.exit_code,
            "stdout": result.stdout,
            "stderr": result.stderr,
        }

    async def run_code(
        self,
        code: str,
        language: str = "python",
        sandbox_id: str = "",
        __event_emitter__: Optional[EventEmitter] = None,
    ) -> Dict[str, Any]:
        """
        :param code: Source code to execute.
        :param language: Programming language: 'python' (default) or 'bash'.
        :param sandbox_id: Optional existing sandbox; one is created when blank.
        :return: A dict with exit_code, stdout and stderr of the executed code.
        """
        await self._emit(__event_emitter__, "Running code in ChronoVM microVM...")
        backend = self._backend()
        owns_sandbox: bool = not sandbox_id
        if owns_sandbox:
            tpl = str(getattr(self.valves, "TEMPLATE", DEFAULT_TEMPLATE))
            vc = int(getattr(self.valves, "VCPUS", 1))
            mem = int(getattr(self.valves, "MEMORY_MB", 512))
            info = backend.create_sandbox(template=tpl, vcpus=vc, memory_mb=mem)
            sandbox_id = info.id

        timeout_secs = int(getattr(self.valves, "EXEC_TIMEOUT_SECS", 300))
        try:
            if language == "python":
                command = _python_runner_command(code)
            else:
                command = code
            result = backend.exec_command(
                sandbox_id=sandbox_id,
                command=command,
                timeout_secs=timeout_secs,
            )
        finally:
            if owns_sandbox:
                try:
                    backend.delete_sandbox(sandbox_id)
                except Exception:
                    pass

        await self._emit(
            __event_emitter__, f"Code finished (exit={result.exit_code})"
        )
        return {
            "exit_code": result.exit_code,
            "stdout": result.stdout,
            "stderr": result.stderr,
        }

    async def manage_sandbox(
        self,
        sandbox_id: str,
        action: str,
        __event_emitter__: Optional[EventEmitter] = None,
    ) -> Dict[str, Any]:
        """
        :param sandbox_id: ID of the sandbox to act on.
        :param action: One of 'sleep', 'wake', 'checkpoint', 'fork', 'delete', 'get'.
        :return: A dict describing the outcome (and checkpoint_id / sandbox for fork).
        """
        backend = self._backend()
        action_norm = action.strip().lower()
        await self._emit(__event_emitter__, f"Sandbox {action_norm}: {sandbox_id}")

        if action_norm == "sleep":
            backend.pause_sandbox(sandbox_id)
            return {"action": action_norm, "ok": True}
        if action_norm == "wake":
            backend.resume_sandbox(sandbox_id)
            return {"action": action_norm, "ok": True}
        if action_norm == "checkpoint":
            ckpt = backend.snapshot_sandbox(sandbox_id)
            return {"action": action_norm, "checkpoint_id": ckpt}
        if action_norm == "fork":
            ckpt = backend.snapshot_sandbox(sandbox_id)
            info = backend.fork_sandbox(checkpoint_id=ckpt)
            return {"action": action_norm, "sandbox": _sandbox_info_to_dict(info)}
        if action_norm == "delete":
            backend.delete_sandbox(sandbox_id)
            return {"action": action_norm, "ok": True}
        if action_norm == "get":
            info = backend.get_sandbox(sandbox_id)
            return {"action": action_norm, "sandbox": _sandbox_info_to_dict(info)}

        raise ChronoVMError(
            f"Unknown action {action!r}; expected sleep|wake|checkpoint|fork|delete|get"
        )


# ---------------------------------------------------------------------------
# Tool-level helpers
# ---------------------------------------------------------------------------


def _sandbox_info_to_dict(info: SandboxInfo) -> Dict[str, Any]:
    return {
        "id": info.id,
        "status": info.status,
        "template": info.template,
        "vcpus": info.vcpus,
        "memory_mb": info.memory_mb,
        "created_at": info.created_at,
        "timeout_secs": info.timeout_secs,
    }


def _python_runner_command(code: str) -> str:
    """Wrap Python source so it is executed by the VM's python interpreter via a
    base64 payload (no quoting pitfalls, no temp files on the host)."""
    b64 = base64.b64encode(code.encode("utf-8")).decode("ascii")
    return f"printf %s {b64} | base64 -d | python3 -"