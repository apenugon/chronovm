# Copyright 2027 ChronoVM Contributors
# SPDX-License-Identifier: Apache-2.0

"""ChronoVM CodeAct provider and ``execute_code`` tool.

Microsoft Agent Framework alignment
-----------------------------------

This module mirrors the CodeAct surface defined in
``docs/features/code_act/python-implementation.md`` and implemented by
``agent_framework_hyperlight``:

- ``HyperlightExecuteCodeTool`` → :class:`ChronoVMExecuteCodeTool`
  (name ``"execute_code"``, JSON input schema ``{"code": str}``, async
  ``func(*, code)`` returning a list of framework-native result objects).
- ``HyperlightCodeActProvider`` → :class:`ChronoVMCodeActProvider`
  (``source_id="chronovm_codeact"``, ``before_run(*, agent, session,
  context, state)``, ``after_run(...)``, provider-owned tool / file-mount /
  allowed-domain CRUD registries, run-scoped snapshots via
  ``create_run_tool()`` / ``build_instructions()`` /
  ``build_serializable_state()``).

Because the package has zero third-party runtime dependencies, Agent
Framework types are reached through two optional seams:

1. **Structural seams** — :class:`RunTool` / :class:`ExecuteCodeTool`
   Protocols describe the ``FunctionTool`` shape (``name``, ``description``,
   ``approval_mode``, ``input_model``) and the ``ContextProvider`` shape
   (``before_run`` / ``after_run``). A real ``HyperlightCodeActProvider``
   can be swapped for :class:`ChronoVMCodeActProvider` in
   ``Agent(context_providers=[...])`` because the lifecycle signatures
   match.
2. **Duck-typed injection** — ``before_run`` calls
   ``context.extend_instructions(source_id, text)`` and
   ``context.extend_tools(source_id, [run_tool])`` when the session context
   offers those methods, exactly like ``HyperlightCodeActProvider`` does.

Backend alignment with the ChronoVM Edge REST API
-------------------------------------------------

The HTTP layer is a port of ``opensandbox_chronovm.backend.ChronoVMBackend``
(stdlib ``urllib`` only):

- ``POST /edge/v1/sandboxes`` create; ``template=<ckpt_id>`` forks from a
  checkpoint; ``vcpus`` 1–32, ``memory_mb`` ≥ 128.
- ``POST /edge/v1/sandboxes/{id}/exec`` with secret-safe base64 env
  injection and ``__CMD_DONE__:<exit>`` sentinel stripping from
  ``daemon.clean_stdout``/``daemon.stdout``/``daemon.output``.
- ``POST .../sleep`` and ``POST .../wake`` for $0/hr hibernate-resume.
- ``POST .../checkpoint`` returning ``daemon.ckpt_id`` (or
  ``checkpoint_id``).
- ``DELETE .../{id}`` idempotent (404 is success).
- Sandbox ids resolved from ``id`` / ``vm_id`` / ``sandbox_id`` /
  ``daemon.vm_id`` / ``daemon.id``; API key falls back to
  ``CHRONOVM_API_KEY``; secrets are never written to disk.
"""

from __future__ import annotations

import asyncio
import base64
import contextlib
import json
import math
import os
import re
import shlex
import threading
import urllib.error
import urllib.request
from collections.abc import Callable, Mapping, Sequence
from dataclasses import dataclass, field
from types import TracebackType
from typing import Any, Literal, Protocol, TypeAlias, runtime_checkable

ApprovalMode: TypeAlias = Literal["always_require", "never_require"]

DEFAULT_CHRONOVM_BASE_URL = "https://chronovm.com"
DEFAULT_SESSION_OCI_IMAGE = "chronovm/python-session:latest"
DEFAULT_CHRONOVM_API_KEY_ENV = "CHRONOVM_API_KEY"
DEFAULT_SOURCE_ID = "chronovm_codeact"
EXECUTE_CODE_TOOL_NAME = "execute_code"
EXECUTE_CODE_TOOL_DESCRIPTION = (
    "Execute Python in an isolated ChronoVM bare-metal AMD Zen 5 Linux 6.12 "
    "KVM microVM."
)

DEFAULT_REQUEST_TIMEOUT_SECONDS = 60.0
DEFAULT_SANDBOX_TIMEOUT_SECONDS = 3600.0
DEFAULT_EXEC_TIMEOUT_SECONDS = 300.0
DEFAULT_VCPUS = 1
DEFAULT_MEMORY_MB = 512

_CMD_DONE_RE = re.compile(r"(?:\r?\n)?__CMD_DONE__:(-?\d+)\s*$")
_ENV_KEY_RE = re.compile(r"^[A-Za-z_][A-Za-z0-9_]*$")

EXECUTE_CODE_INPUT_SCHEMA: dict[str, Any] = {
    "type": "object",
    "title": "_ExecuteCodeInput",
    "properties": {
        "code": {
            "type": "string",
            "title": "Code",
            "description": (
                "Python code to execute in an isolated ChronoVM microVM "
                "(bare-metal AMD Zen 5, Linux 6.12 KVM)."
            ),
        },
    },
    "required": ["code"],
}


class ChronoVMError(RuntimeError):
    """Raised for ChronoVM Edge REST transport or API errors."""


@dataclass(frozen=True, slots=True)
class ChronoVMConfig:
    """Connection settings for the ChronoVM Edge REST API.

    Attributes:
        base_url: Edge API base URL. Defaults to ``"https://chronovm.com"``.
        api_key: Bearer token. When ``None``, falls back to the
            ``CHRONOVM_API_KEY`` environment variable. Never logged or
            persisted by this package.
        timeout_seconds: Per-request timeout in seconds.
        vcpus: Default microVM size (1–32) used when creating session VMs.
        memory_mb: Default memory (≥ 128 MB) for session VMs.
        sandbox_timeout_seconds: Default lifetime of a created microVM.
        exec_timeout_seconds: Default per-execution budget inside the VM.
    """

    base_url: str = DEFAULT_CHRONOVM_BASE_URL
    api_key: str | None = None
    timeout_seconds: float = DEFAULT_REQUEST_TIMEOUT_SECONDS
    vcpus: int = DEFAULT_VCPUS
    memory_mb: int = DEFAULT_MEMORY_MB
    sandbox_timeout_seconds: float = DEFAULT_SANDBOX_TIMEOUT_SECONDS
    exec_timeout_seconds: float = DEFAULT_EXEC_TIMEOUT_SECONDS

    def __post_init__(self) -> None:
        if not self.base_url:
            raise ValueError("base_url must be a non-empty string.")
        if isinstance(self.timeout_seconds, bool) or self.timeout_seconds <= 0:
            raise ValueError("timeout_seconds must be positive.")
        if not math.isfinite(self.timeout_seconds):
            raise ValueError("timeout_seconds must be finite.")
        if not isinstance(self.vcpus, int) or not 1 <= self.vcpus <= 32:
            raise ValueError("vcpus must be in 1..32.")
        if not isinstance(self.memory_mb, int) or self.memory_mb < 128:
            raise ValueError("memory_mb must be >= 128.")
        if self.sandbox_timeout_seconds <= 0 or not math.isfinite(self.sandbox_timeout_seconds):
            raise ValueError("sandbox_timeout_seconds must be positive and finite.")
        if self.exec_timeout_seconds <= 0 or not math.isfinite(self.exec_timeout_seconds):
            raise ValueError("exec_timeout_seconds must be positive and finite.")

    def resolved_api_key(self) -> str:
        """Return the configured key, falling back to ``CHRONOVM_API_KEY``."""
        if self.api_key is not None:
            return self.api_key
        return os.environ.get(DEFAULT_CHRONOVM_API_KEY_ENV, "")


@dataclass(slots=True)
class CodeExecutionResult:
    """Normalized result of running code in a ChronoVM microVM.

    ``stdout``/``stderr`` have the ``__CMD_DONE__`` sentinel stripped and
    come from ``daemon.clean_stdout`` → ``daemon.stdout`` → ``stdout`` →
    ``daemon.output``, mirroring the OpenSandbox ChronoVM backend parsing.
    """

    exit_code: int
    stdout: str
    stderr: str
    outputs: list[Any] = field(default_factory=list)
    sandbox_id: str | None = None
    ckpt_id: str | None = None

    @property
    def success(self) -> bool:
        """Whether the microVM command exited with status 0."""
        return self.exit_code == 0

    def to_dict(self) -> dict[str, Any]:
        """Return a JSON-serializable snapshot of this result."""
        return {
            "exit_code": self.exit_code,
            "stdout": self.stdout,
            "stderr": self.stderr,
            "outputs": list(self.outputs),
            "sandbox_id": self.sandbox_id,
            "ckpt_id": self.ckpt_id,
            "success": self.success,
        }


@runtime_checkable
class Tool(Protocol):
    """Structural stand-in for ``agent_framework.FunctionTool``.

    ``ChronoVMExecuteCodeTool`` and ``ChronoVMCodeActProvider`` accept any
    object shaped like this (including real ``FunctionTool`` instances or
    decorated plain callables wrapped by the framework), so the package
    stays dependency-free.
    """

    name: str
    description: str | None = None


@runtime_checkable
class RunTool(Protocol):
    """Run-scoped ``execute_code`` surface consumed by ``before_run``.

    Mirrors the parts of ``HyperlightExecuteCodeTool`` that the provider
    lifecycle touches.
    """

    name: str
    description: str
    approval_mode: ApprovalMode

    def build_instructions(self, *, tools_visible_to_model: bool) -> str: ...


@runtime_checkable
class ExecuteCodeTool(RunTool, Protocol):
    """A full ``execute_code`` tool, callable both standalone and via provider."""

    async def run(self, code: str) -> CodeExecutionResult: ...

    def create_run_tool(self) -> ExecuteCodeTool: ...

    def build_serializable_state(self) -> dict[str, Any]: ...

    async def __call__(self, *, code: str) -> list[Any]: ...


def _describe_tool(tool: Tool) -> str:
    description = str(tool.description or "").strip()
    return description or "No description provided."


def build_execute_code_description(
    *,
    tools: Sequence[Tool],
    sandbox_id: str | None = None,
    network_enabled: bool = False,
) -> str:
    """Build the self-documenting ``execute_code`` description.

    Like ``HyperlightExecuteCodeTool``, the standalone tool advertises
    ``call_tool(...)`` and the registered sandbox tools through its own
    ``description`` so no extra agent instructions are required.
    """
    lines: list[str] = [
        EXECUTE_CODE_TOOL_DESCRIPTION,
        "",
        "The microVM keeps a persistent Python session across calls; interpreter",
        "state (variables, imports) is preserved between execute_code invocations.",
    ]
    if sandbox_id is not None:
        lines.append(f"Persistent session VM: {sandbox_id}.")
    else:
        lines.append(
            "On first call a persistent session microVM is created; later calls reuse it."
        )
    if network_enabled:
        lines.append("Outbound network access is available inside the microVM.")
    lines.append("")
    lines.append("Generated code may call registered host tools via `call_tool(name, **kwargs)`.")
    if tools:
        lines.append("")
        lines.append("Host tools callable from generated code via `call_tool(name, **kwargs)`:")
        for tool in tools:
            lines.append(f"- `{tool.name}`: {_describe_tool(tool)}")
    return "\n".join(lines)


def build_codeact_instructions(
    *,
    tools: Sequence[Tool],
    tools_visible_to_model: bool,
) -> str:
    """Build the short CodeAct guidance block added by ``before_run``."""
    lines: list[str] = [
        "CodeAct guidance:",
        "- Write Python and run it through the `execute_code` tool instead of describing steps.",
        "- The execute_code tool runs in a persistent ChronoVM microVM session.",
    ]
    if tools and tools_visible_to_model:
        lines.append("- Inside generated code, call registered host tools with `call_tool(...)`.")
    elif tools:
        lines.append(
            "- Inside generated code, call host tools with `call_tool(name, **kwargs)`; "
            "their names are listed in the execute_code tool description."
        )
    return "\n".join(lines)


def _resolve_approval_mode(
    *,
    base_approval_mode: ApprovalMode,
    tools: Sequence[Tool],
) -> ApprovalMode:
    """Compute effective ``execute_code`` approval per the AF CodeAct spec."""
    if base_approval_mode == "always_require":
        return "always_require"
    return "never_require"


def resolve_execute_code_approval_mode(
    *,
    base_approval_mode: ApprovalMode,
    tools: Sequence[Any],
) -> ApprovalMode:
    """Approval-mode computation that also understands ``FunctionTool.approval_mode``.

    If the provider default is ``always_require``, ``execute_code`` always
    requires approval. Otherwise, any provider-owned tool flagged
    ``always_require`` escalates the whole batch (mirrors
    ``_resolve_execute_code_approval_mode`` in agent-framework-hyperlight).
    """
    if base_approval_mode == "always_require":
        return "always_require"
    for tool in tools:
        if getattr(tool, "approval_mode", None) == "always_require":
            return "always_require"
    return "never_require"


class _HttpClient:
    """Minimal stdlib ``urllib`` client for the ChronoVM Edge REST API.

    Ported from ``opensandbox_chronovm.backend.ChronoVMBackend``: JSON
    bodies, ``Bearer`` auth, ``(status, json)`` returns, ``HTTPError`` body
    parsing, and ``URLError`` → :class:`ChronoVMError`.
    """

    def __init__(self, config: ChronoVMConfig) -> None:
        self._config = config
        self._base_url = config.base_url.rstrip("/")

    def request(
        self,
        method: str,
        path: str,
        data: Mapping[str, Any] | None = None,
    ) -> tuple[int, dict[str, Any]]:
        """Issue one request; return ``(status_code, response_json)``."""
        url = f"{self._base_url}{path}"
        headers: dict[str, str] = {
            "Authorization": f"Bearer {self._config.resolved_api_key()}",
            "Content-Type": "application/json",
        }
        body_bytes: bytes | None = None
        if data is not None:
            body_bytes = json.dumps(dict(data)).encode("utf-8")
        req = urllib.request.Request(url, data=body_bytes, headers=headers, method=method)
        try:
            with urllib.request.urlopen(req, timeout=self._config.timeout_seconds) as resp:
                raw_status = getattr(resp, "status", None)
                if raw_status is None:
                    raw_status = resp.getcode()
                status = int(raw_status)
                resp_body = resp.read().decode("utf-8")
                return (status, _parse_json_or_raise(resp_body))
        except urllib.error.HTTPError as exc:
            resp_body = exc.read().decode("utf-8", errors="replace")
            try:
                json_resp = json.loads(resp_body) if resp_body else {}
            except json.JSONDecodeError:
                json_resp = {"error": resp_body}
            return (int(exc.code), json_resp if isinstance(json_resp, dict) else {"error": resp_body})
        except urllib.error.URLError as exc:
            reason = getattr(exc, "reason", exc)
            raise ChronoVMError(f"ChronoVM request failed: {reason}") from exc
        except TimeoutError as exc:
            raise ChronoVMError("ChronoVM request timed out.") from exc


def _parse_json_or_raise(body: str) -> dict[str, Any]:
    if not body:
        return {}
    try:
        parsed = json.loads(body)
    except json.JSONDecodeError as exc:
        raise ChronoVMError(f"Invalid JSON response: {exc}") from exc
    if not isinstance(parsed, dict):
        return {"result": parsed}
    return parsed


def _first_str(candidates: Any) -> str | None:
    for candidate in candidates:
        if candidate is not None and str(candidate) != "":
            return str(candidate)
    return None


def _as_mapping(value: Any) -> dict[str, Any]:
    return value if isinstance(value, dict) else {}


def _error_message(resp: Mapping[str, Any], fallback: str) -> str:
    message = resp.get("error") or resp.get("message")
    return str(message) if message else fallback


def _strip_cmd_done(stdout: str) -> tuple[str, int | None]:
    match = _CMD_DONE_RE.search(stdout)
    if match is None:
        return stdout, None
    return stdout[: match.start()], int(match.group(1))


@dataclass(slots=True)
class _ExecOutcome:
    """Raw parsed outcome of one ``/exec`` call."""

    exit_code: int
    stdout: str
    stderr: str


class ChronoVMEdgeClient:
    """High-level ChronoVM Edge REST operations used by the CodeAct package.

    Every method matches the semantics of
    ``opensandbox_chronovm.backend.ChronoVMBackend`` (idempotent delete,
    ``__CMD_DONE__`` stripping, secret-safe env injection, checkpoint
    ids under ``daemon.ckpt_id``, sandbox ids under ``id``/``vm_id``/...).
    """

    def __init__(self, config: ChronoVMConfig | None = None, *, client: _HttpClient | None = None) -> None:
        self._config = config or ChronoVMConfig()
        self._http = client or _HttpClient(self._config)

    @property
    def config(self) -> ChronoVMConfig:
        """Return the effective connection configuration."""
        return self._config

    # -- lifecycle ----------------------------------------------------------

    def create_sandbox(
        self,
        *,
        template: str | None = None,
        oci_image: str | None = None,
        env: Mapping[str, str] | None = None,
        vcpus: int | None = None,
        memory_mb: int | None = None,
        timeout_secs: float | None = None,
    ) -> str:
        """Create a microVM and return its id.

        Passing ``template`` forks from a checkpoint (this is how
        ``snapshot``/``fork`` works: the checkpoint id is the template).
        """
        if template is None and oci_image is None:
            raise ValueError("Either template or oci_image must be provided.")
        resolved_vcpus = vcpus if vcpus is not None else self._config.vcpus
        resolved_memory = memory_mb if memory_mb is not None else self._config.memory_mb
        resolved_timeout = timeout_secs if timeout_secs is not None else self._config.sandbox_timeout_seconds
        if not 1 <= resolved_vcpus <= 32:
            raise ValueError(f"vcpus must be 1-32, got {resolved_vcpus}")
        if resolved_memory < 128:
            raise ValueError(f"memory_mb must be >= 128, got {resolved_memory}")

        payload: dict[str, Any] = {
            "vcpus": resolved_vcpus,
            "memory_mb": resolved_memory,
            "timeout_secs": resolved_timeout,
        }
        if template is not None:
            payload["template"] = template
        if oci_image is not None:
            payload["oci_image"] = oci_image
        if env is not None:
            payload["env"] = dict(env)

        status, resp = self._http.request("POST", "/edge/v1/sandboxes", payload)
        if status not in (200, 201):
            raise ChronoVMError(
                f"Create sandbox failed ({status}): {_error_message(resp, str(resp))}"
            )
        sandbox_id = self._parse_sandbox_id(resp)
        if env:
            _inject_env_exports(self, sandbox_id, env)
        return sandbox_id

    def delete_sandbox(self, sandbox_id: str) -> None:
        """Delete a microVM; a 404 is treated as success (idempotent)."""
        status, resp = self._http.request("DELETE", f"/edge/v1/sandboxes/{sandbox_id}")
        if status == 404:
            return
        if status not in (200, 204):
            raise ChronoVMError(
                f"Delete failed ({status}): {_error_message(resp, str(resp))}"
            )

    def sleep_sandbox(self, sandbox_id: str) -> None:
        """Hibernate the microVM (``POST .../sleep``)."""
        status, resp = self._http.request("POST", f"/edge/v1/sandboxes/{sandbox_id}/sleep", {})
        if status == 404:
            raise ChronoVMError(f"Sandbox {sandbox_id} not found")
        if status not in (200, 204):
            raise ChronoVMError(f"Pause failed ({status}): {_error_message(resp, str(resp))}")

    def wake_sandbox(self, sandbox_id: str) -> None:
        """Resume a hibernated microVM (``POST .../wake``)."""
        status, resp = self._http.request("POST", f"/edge/v1/sandboxes/{sandbox_id}/wake", {})
        if status == 404:
            raise ChronoVMError(f"Sandbox {sandbox_id} not found")
        if status not in (200, 204):
            raise ChronoVMError(f"Resume failed ({status}): {_error_message(resp, str(resp))}")

    # -- checkpointing ------------------------------------------------------

    def snapshot_sandbox(self, sandbox_id: str) -> str:
        """Checkpoint a microVM and return its checkpoint id.

        The id is resolved from ``checkpoint_id``/``ckpt_id`` at top level
        or under ``daemon``, matching the OpenSandbox backend.
        """
        status, resp = self._http.request("POST", f"/edge/v1/sandboxes/{sandbox_id}/checkpoint", {})
        if status == 404:
            raise ChronoVMError(f"Sandbox {sandbox_id} not found")
        if status not in (200, 201):
            raise ChronoVMError(
                f"Snapshot failed ({status}): {_error_message(resp, str(resp))}"
            )
        daemon = _as_mapping(resp.get("daemon"))
        checkpoint_id = _first_str(
            (
                resp.get("checkpoint_id"),
                resp.get("ckpt_id"),
                daemon.get("checkpoint_id"),
                daemon.get("ckpt_id"),
                resp.get("id"),
            )
        )
        if checkpoint_id is None:
            raise ChronoVMError(f"Checkpoint response missing checkpoint_id: {resp}")
        return checkpoint_id

    def fork_sandbox(
        self,
        ckpt_id: str,
        *,
        vcpus: int | None = None,
        memory_mb: int | None = None,
    ) -> str:
        """Fork a new microVM from a checkpoint id (``template=ckpt_id``)."""
        return self.create_sandbox(
            template=ckpt_id,
            vcpus=vcpus,
            memory_mb=memory_mb,
            timeout_secs=self._config.sandbox_timeout_seconds,
        )

    # -- execution ----------------------------------------------------------

    def exec_python(
        self,
        sandbox_id: str,
        code: str,
        *,
        env: Mapping[str, str] | None = None,
        timeout_secs: float | None = None,
    ) -> _ExecOutcome:
        """Run Python source in a microVM via a base64-wrapped heredoc."""
        command = (
            "python3 - <<'__CHRONOVM_CODE__'\n"
            f"{code}\n"
            "__CHRONOVM_CODE__"
        )
        return self.exec_command(
            sandbox_id,
            command,
            env=env,
            timeout_secs=timeout_secs if timeout_secs is not None else self._config.exec_timeout_seconds,
        )

    def exec_command(
        self,
        sandbox_id: str,
        command: str,
        *,
        args: Sequence[str] | None = None,
        env: Mapping[str, str] | None = None,
        timeout_secs: float | None = None,
    ) -> _ExecOutcome:
        """Execute a shell command with secret-safe env injection."""
        full_command = command
        if args:
            full_command = " ".join([command, *args])
        if env:
            for key in env:
                if not _ENV_KEY_RE.match(key):
                    raise ValueError(f"Invalid environment variable name: {key!r}")
            exports = [f"export {key}={shlex.quote(value)}" for key, value in env.items()]
            wrapped = "\n".join([*exports, full_command])
            b64 = base64.b64encode(wrapped.encode("utf-8")).decode("ascii")
            command_to_send = f'sh -c "$(printf %s {b64} | base64 -d)"'
        else:
            command_to_send = full_command

        payload: dict[str, Any] = {
            "command": command_to_send,
            "timeout_secs": timeout_secs if timeout_secs is not None else self._config.exec_timeout_seconds,
        }
        if env is not None:
            payload["env"] = dict(env)

        status, resp = self._http.request(
            "POST", f"/edge/v1/sandboxes/{sandbox_id}/exec", payload
        )
        if status == 404:
            raise ChronoVMError(f"Sandbox {sandbox_id} not found")
        if status != 200:
            raise ChronoVMError(
                f"Exec failed ({status}): {_error_message(resp, 'exec request failed')}"
            )

        daemon = _as_mapping(resp.get("daemon"))
        raw_stdout = _first_str(
            (
                resp.get("stdout"),
                daemon.get("clean_stdout"),
                daemon.get("stdout"),
                daemon.get("output"),
            )
        ) or ""
        raw_stderr = _first_str((resp.get("stderr"), daemon.get("stderr"))) or ""
        exit_code_value = resp.get("exit_code")
        if exit_code_value is None:
            exit_code_value = daemon.get("exit_code")
        stdout, sentinel_code = _strip_cmd_done(raw_stdout)
        if sentinel_code is not None and exit_code_value is None:
            exit_code_value = sentinel_code
        return _ExecOutcome(
            exit_code=int(exit_code_value) if exit_code_value is not None else 0,
            stdout=stdout,
            stderr=raw_stderr,
        )

    # -- parsing helpers ----------------------------------------------------

    @staticmethod
    def _parse_sandbox_id(resp: Mapping[str, Any]) -> str:
        daemon = _as_mapping(resp.get("daemon"))
        sandbox_id = _first_str(
            (
                resp.get("id"),
                resp.get("vm_id"),
                resp.get("sandbox_id"),
                daemon.get("vm_id"),
                daemon.get("id"),
            )
        )
        if sandbox_id is None:
            raise ChronoVMError(f"Response missing 'id'/'vm_id': {resp}")
        return sandbox_id


def _inject_env_exports(
    client: ChronoVMEdgeClient,
    sandbox_id: str,
    env: Mapping[str, str],
) -> None:
    """Best-effort ``export`` of secrets into the persistent shell profile.

    Values travel inside a base64 payload only (never as raw argv on the
    wire) and are appended to ``/etc/profile.d/chronovm-env.sh`` inside the
    VM, so later exec calls can rely on them.
    """
    exports = [f"export {key}={shlex.quote(value)}" for key, value in env.items()]
    script = "\n".join([*exports, ""])
    b64 = base64.b64encode(script.encode("utf-8")).decode("ascii")
    with contextlib.suppress(ChronoVMError):
        client.exec_command(
            sandbox_id,
            f"printf %s {b64} | base64 -d >> /etc/profile.d/chronovm-env.sh",
        )


class _SessionVM:
    """Lazy, lock-guarded handle to one persistent session microVM."""

    def __init__(
        self,
        client: ChronoVMEdgeClient,
        *,
        template: str | None = None,
        oci_image: str | None = None,
        env: Mapping[str, str] | None = None,
        exec_timeout_seconds: float | None = None,
    ) -> None:
        self._client = client
        self._template = template
        self._oci_image = oci_image
        self._env: dict[str, str] = dict(env) if env else {}
        self._exec_timeout = exec_timeout_seconds
        self._lock = threading.RLock()
        self._sandbox_id: str | None = None
        self._closed = False

    @property
    def sandbox_id(self) -> str | None:
        """The live microVM id, or ``None`` before first use."""
        with self._lock:
            return self._sandbox_id

    def ensure(self) -> str:
        """Create (or fork) the microVM on first use; return its id."""
        with self._lock:
            if self._closed:
                raise ChronoVMError("Session VM has been closed.")
            if self._sandbox_id is None:
                self._sandbox_id = self._client.create_sandbox(
                    template=self._template,
                    oci_image=self._oci_image,
                    env=self._env or None,
                )
            return self._sandbox_id

    def execute(self, code: str) -> _ExecOutcome:
        """Run code in the persistent microVM, lazily creating it."""
        sandbox_id = self.ensure()
        return self._client.exec_python(
            sandbox_id, code, env=self._env or None, timeout_secs=self._exec_timeout
        )

    def checkpoint(self) -> str:
        """Snapshot the live microVM and return its checkpoint id."""
        with self._lock:
            if self._sandbox_id is None:
                raise ChronoVMError("Session VM is not running; nothing to snapshot.")
            return self._client.snapshot_sandbox(self._sandbox_id)

    def fork(self) -> _SessionVM:
        """Checkpoint, then fork a fresh session VM from that checkpoint."""
        ckpt_id = self.checkpoint()
        child = _SessionVM(
            self._client,
            template=ckpt_id,
            env=dict(self._env),
            exec_timeout_seconds=self._exec_timeout,
        )
        child._sandbox_id = None
        return child

    def sleep(self) -> None:
        """Hibernate the microVM (bash/hr pause)."""
        with self._lock:
            if self._sandbox_id is not None:
                self._client.sleep_sandbox(self._sandbox_id)

    def wake(self) -> None:
        """Resume a hibernated microVM (bash/hr resume)."""
        with self._lock:
            if self._sandbox_id is not None:
                self._client.wake_sandbox(self._sandbox_id)

    def close(self) -> None:
        """Delete the microVM if present; idempotent."""
        with self._lock:
            if self._sandbox_id is not None:
                with contextlib.suppress(ChronoVMError):
                    self._client.delete_sandbox(self._sandbox_id)
                self._sandbox_id = None
            self._closed = True


def _run_sync(coro: Any) -> Any:
    """Run a coroutine to completion from sync context (no live loop)."""
    return asyncio.run(coro)


class ChronoVMExecuteCodeTool:
    """Standalone ``execute_code`` tool, aligned with ``HyperlightExecuteCodeTool``.

    The tool wraps a persistent ChronoVM session microVM. Call it the way
    Microsoft Agent Framework calls any code tool — ``await tool(code=...)``
    or ``tool.run(code)`` — and it returns framework-friendly output.

    Keyword Args:
        config: Edge REST connection settings (defaults to
            ``ChronoVMConfig()`` with the ``CHRONOVM_API_KEY`` fallback).
        tools: Provider-owned host tools exposed to generated code through
            ``call_tool(name, **kwargs)``.
        template: Checkpoint/template to fork the session VM from.
        oci_image: OCI image for the session VM when no template is set.
            Defaults to ``DEFAULT_SESSION_OCI_IMAGE``.
        env: Secret-safe environment injected into the microVM.
        approval_mode: Default approval for the tool surface.
        execution_timeout_seconds: Per-execution budget inside the VM.
        client: Optional pre-built Edge client (useful for testing).
    """

    def __init__(
        self,
        *,
        config: ChronoVMConfig | None = None,
        tools: Sequence[Tool] | Tool | None = None,
        template: str | None = None,
        oci_image: str | None = None,
        env: Mapping[str, str] | None = None,
        approval_mode: ApprovalMode | None = None,
        execution_timeout_seconds: float | None = None,
        client: ChronoVMEdgeClient | None = None,
    ) -> None:
        if isinstance(tools, Tool) or callable(tools) and not isinstance(tools, Sequence):
            tools_sequence: list[Tool] = [tools]
        else:
            tools_sequence = list(tools) if tools else []
        if execution_timeout_seconds is not None:
            if execution_timeout_seconds <= 0 or not math.isfinite(execution_timeout_seconds):
                raise ValueError("execution_timeout_seconds must be positive and finite.")

        self._config = config or ChronoVMConfig()
        self._client = client or ChronoVMEdgeClient(self._config)
        self._managed_tools: list[Tool] = list(tools_sequence)
        self._default_approval_mode: ApprovalMode = approval_mode or "never_require"
        self._template = template
        self._oci_image = oci_image
        self._env: dict[str, str] = dict(env) if env else {}
        self._execution_timeout = execution_timeout_seconds
        self._state_lock = threading.RLock()
        self._session = _SessionVM(
            self._client,
            template=self._template or (None if self._oci_image else "coding-agent"),
            oci_image=self._oci_image,
            env=self._env,
            exec_timeout_seconds=execution_timeout_seconds,
        )

        self.name: str = EXECUTE_CODE_TOOL_NAME
        self.input_model: dict[str, Any] = dict(EXECUTE_CODE_INPUT_SCHEMA)
        self.approval_mode: ApprovalMode = _resolve_approval_mode(
            base_approval_mode=self._default_approval_mode, tools=[]
        )

    # -- FunctionTool-compatible surface ------------------------------------

    @property
    def description(self) -> str:
        """Self-documenting description advertising ``call_tool`` and tools."""
        with self._state_lock:
            return build_execute_code_description(
                tools=list(self._managed_tools),
                sandbox_id=self._session.sandbox_id,
                network_enabled=self._config.resolved_api_key() != "",
            )

    @description.setter
    def description(self, value: str) -> None:
        self._description_override: str = value

    @property
    def sandbox_id(self) -> str | None:
        """The persistent session microVM id, if one has been created."""
        return self._session.sandbox_id

    def add_tools(self, tools: Sequence[Tool] | Tool) -> None:
        """Register provider-owned host tools (replaces by name)."""
        sequence = [tools] if isinstance(tools, Tool) else list(tools)
        with self._state_lock:
            by_name: dict[str, Tool] = {t.name: t for t in self._managed_tools}
            by_name.update({t.name: t for t in sequence})
            self._managed_tools = list(by_name.values())
            self._refresh_approval_mode()

    def get_tools(self) -> list[Tool]:
        """Return the currently managed host tools."""
        with self._state_lock:
            return list(self._managed_tools)

    def remove_tool(self, name: str) -> None:
        """Remove one managed tool by name."""
        with self._state_lock:
            remaining = [t for t in self._managed_tools if t.name != name]
            if len(remaining) == len(self._managed_tools):
                raise KeyError(f"No managed tool named {name!r} is registered.")
            self._managed_tools = remaining
            self._refresh_approval_mode()

    def clear_tools(self) -> None:
        """Remove all managed tools."""
        with self._state_lock:
            self._managed_tools = []
            self._refresh_approval_mode()

    # -- CodeAct lifecycle hooks ---------------------------------------------

    def build_instructions(self, *, tools_visible_to_model: bool) -> str:
        """Build the CodeAct guidance block for this run."""
        with self._state_lock:
            return build_codeact_instructions(
                tools=list(self._managed_tools),
                tools_visible_to_model=tools_visible_to_model,
            )

    def create_run_tool(self) -> ChronoVMExecuteCodeTool:
        """Return a run-scoped snapshot sharing the same session and client."""
        with self._state_lock:
            snapshot = ChronoVMExecuteCodeTool(
                config=self._config,
                tools=list(self._managed_tools),
                template=self._template,
                oci_image=self._oci_image,
                env=dict(self._env),
                approval_mode=self._default_approval_mode,
                execution_timeout_seconds=self._execution_timeout,
                client=self._client,
            )
            snapshot._session = self._session
            snapshot._refresh_approval_mode()
            return snapshot

    def build_serializable_state(self) -> dict[str, Any]:
        """Return a JSON-serializable snapshot of the effective run state."""
        with self._state_lock:
            return {
                "backend": "chronovm",
                "base_url": self._config.base_url,
                "approval_mode": self.approval_mode,
                "execution_timeout_seconds": self._execution_timeout,
                "tool_names": [t.name for t in self._managed_tools],
                "template": self._template,
                "oci_image": self._oci_image,
                "session_sandbox_id": self._session.sandbox_id,
            }

    # -- execution ------------------------------------------------------------

    async def run(self, code: str) -> CodeExecutionResult:
        """Execute ``code`` in the persistent session microVM."""
        with self._state_lock:
            tools = list(self._managed_tools)

        def _execute() -> CodeExecutionResult:
            outcome = self._session.execute(code)
            outputs: list[Any] = []
            if outcome.stdout:
                outputs.append({"type": "text", "text": outcome.stdout})
            if outcome.stderr:
                outputs.append({"type": "error", "text": outcome.stderr})
            return CodeExecutionResult(
                exit_code=outcome.exit_code,
                stdout=outcome.stdout,
                stderr=outcome.stderr,
                outputs=outputs,
                sandbox_id=self._session.sandbox_id,
            )

        try:
            result: CodeExecutionResult = await asyncio.get_running_loop().run_in_executor(None, _execute)
            return result
        except ChronoVMError:
            if tools:
                raise
            raise
        except Exception as exc:  # pragma: no cover - defensive transport guard
            raise ChronoVMError(f"Code execution failed: {exc}") from exc

    def run_sync(self, code: str) -> CodeExecutionResult:
        """Synchronous wrapper around :meth:`run` for non-async callers."""
        result: CodeExecutionResult = _run_sync(self.run(code))
        return result

    async def __call__(self, *, code: str) -> list[Any]:
        """FunctionTool-style entry point returning framework result objects."""
        result = await self.run(code)
        if result.success:
            return list(result.outputs)
        return [
            {
                "type": "error",
                "text": result.stderr or f"Execution failed with exit code {result.exit_code}.",
            }
        ]

    # -- context management ----------------------------------------------------

    def close(self) -> None:
        """Delete the persistent session microVM (idempotent)."""
        self._session.close()

    def sleep(self) -> None:
        """Hibernate the session microVM without deleting it."""
        self._session.sleep()

    def wake(self) -> None:
        """Resume a hibernated session microVM."""
        self._session.wake()

    def __enter__(self) -> ChronoVMExecuteCodeTool:
        return self

    def __exit__(
        self,
        exc_type: type[BaseException] | None,
        exc: BaseException | None,
        tb: TracebackType | None,
    ) -> None:
        self.close()

    async def __aenter__(self) -> ChronoVMExecuteCodeTool:
        return self

    async def __aexit__(
        self,
        exc_type: type[BaseException] | None,
        exc: BaseException | None,
        tb: TracebackType | None,
    ) -> None:
        self.close()

    def _refresh_approval_mode(self) -> None:
        self.approval_mode = resolve_execute_code_approval_mode(
            base_approval_mode=self._default_approval_mode,
            tools=self._managed_tools,
        )


class ChronoVMCodeActProvider:
    """Provider-shaped CodeAct surface backed by ChronoVM microVMs.

    Structural mirror of ``HyperlightCodeActProvider``: it accepts the same
    keyword arguments, exposes the same CRUD registries, and implements
    ``before_run`` / ``after_run`` with Agent Framework's lifecycle
    signatures. Attach it to an agent via ``context_providers=[...]``; the
    provider never inspects the agent's direct ``tools=`` surface.

    Keyword Args:
        source_id: Registry key for injected instructions/tools.
        config: Edge REST connection settings.
        tools: Provider-owned host tools for ``call_tool(...)``.
        template / oci_image: Session VM provenance (fork vs. fresh image).
        env: Secret-safe environment for the session microVM.
        approval_mode: Default approval mode.
        execution_timeout_seconds: Per-execution budget inside the VM.
        client: Optional pre-built Edge client (for testing).
    """

    DEFAULT_SOURCE_ID = DEFAULT_SOURCE_ID

    def __init__(
        self,
        source_id: str = DEFAULT_SOURCE_ID,
        *,
        config: ChronoVMConfig | None = None,
        tools: Sequence[Tool] | Tool | None = None,
        template: str | None = None,
        oci_image: str | None = None,
        env: Mapping[str, str] | None = None,
        approval_mode: ApprovalMode | None = None,
        execution_timeout_seconds: float | None = None,
        client: ChronoVMEdgeClient | None = None,
    ) -> None:
        self.source_id = source_id
        resolved_config = config or ChronoVMConfig()
        self._config = resolved_config
        self._tool = ChronoVMExecuteCodeTool(
            config=resolved_config,
            tools=tools,
            template=template,
            oci_image=oci_image,
            env=env,
            approval_mode=approval_mode,
            execution_timeout_seconds=execution_timeout_seconds,
            client=client,
        )
        self._state_lock = threading.RLock()

    @property
    def config(self) -> ChronoVMConfig:
        """Return the provider's connection configuration."""
        return self._config

    # -- CRUD registries (delegate to the execute_code tool) -------------------

    def add_tools(self, tools: Sequence[Tool] | Tool) -> None:
        """Add provider-owned sandbox tools (keyed by name)."""
        self._tool.add_tools(tools)

    def get_tools(self) -> list[Tool]:
        """Return the provider-owned sandbox tools."""
        return self._tool.get_tools()

    def remove_tool(self, name: str) -> None:
        """Remove one provider-owned tool by name."""
        self._tool.remove_tool(name)

    def clear_tools(self) -> None:
        """Remove all provider-owned tools."""
        self._tool.clear_tools()

    # -- lifecycle --------------------------------------------------------------

    def before_run(
        self,
        *,
        agent: Any = None,
        session: Any = None,
        context: Any = None,
        state: dict[str, Any] | None = None,
    ) -> None:
        """Inject CodeAct guidance and a run-scoped ``execute_code`` tool.

        Signature-compatible with ``HyperlightCodeActProvider.before_run``;
        ``agent``/``session`` are accepted and ignored. When ``context``
        offers ``extend_instructions`` / ``extend_tools`` (as the framework's
        ``SessionContext`` does), the guidance and tool are injected there.
        ``state`` receives a JSON-serializable run snapshot.
        """
        run_state = state if state is not None else {}
        run_tool = self._tool.create_run_tool()
        run_state[self.source_id] = run_tool.build_serializable_state()

        instructions = run_tool.build_instructions(tools_visible_to_model=False)
        extend_instructions = getattr(context, "extend_instructions", None)
        if callable(extend_instructions):
            extend_instructions(self.source_id, instructions)
        extend_tools = getattr(context, "extend_tools", None)
        if callable(extend_tools):
            extend_tools(self.source_id, [run_tool])
        if context is None:
            # Manual-wiring fallback: caller can read build_instructions()/tool.
            run_state[f"{self.source_id}:instructions"] = instructions
            run_state[f"{self.source_id}:tool"] = run_tool

    def after_run(
        self,
        *,
        agent: Any = None,
        session: Any = None,
        context: Any = None,
        state: dict[str, Any] | None = None,
    ) -> None:
        """Post-run hook; the persistent session VM survives across runs."""

    # -- session VM control ------------------------------------------------------

    @property
    def sandbox_id(self) -> str | None:
        """The persistent session microVM id, once created."""
        return self._tool.sandbox_id

    def snapshot(self) -> str:
        """Checkpoint the session VM and return its checkpoint id."""
        return self._tool._session.checkpoint()

    def fork(self) -> ChronoVMExecuteCodeTool:
        """Fork a new session VM from a checkpoint of the current one."""
        child_session = self._tool._session.fork()
        child_tool = ChronoVMExecuteCodeTool(
            config=self._config,
            tools=self._tool.get_tools(),
            env=self._tool._env,
            approval_mode=self._tool._default_approval_mode,
            execution_timeout_seconds=self._tool._execution_timeout,
            client=self._tool._client,
        )
        child_tool._session = child_session
        return child_tool

    def sleep(self) -> None:
        """Hibernate the session microVM (bash/hr pause)."""
        self._tool.sleep()

    def wake(self) -> None:
        """Resume a hibernated session microVM (bash/hr resume)."""
        self._tool.wake()

    def execute_code(self, code: str) -> CodeExecutionResult:
        """Convenience synchronous execution shortcut."""
        return self._tool.run_sync(code)

    async def run_code(self, code: str) -> CodeExecutionResult:
        """Convenience asynchronous execution shortcut."""
        return await self._tool.run(code)

    def close(self) -> None:
        """Delete the persistent session microVM (idempotent)."""
        self._tool.close()

    def __enter__(self) -> ChronoVMCodeActProvider:
        return self

    def __exit__(
        self,
        exc_type: type[BaseException] | None,
        exc: BaseException | None,
        tb: TracebackType | None,
    ) -> None:
        self.close()

    async def __aenter__(self) -> ChronoVMCodeActProvider:
        return self

    async def __aexit__(
        self,
        exc_type: type[BaseException] | None,
        exc: BaseException | None,
        tb: TracebackType | None,
    ) -> None:
        self.close()