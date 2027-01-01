# Copyright 2026 ChronoVM Contributors
# SPDX-License-Identifier: Apache-2.0

"""ChronoVMSandbox: ChronoVM Edge REST adapter matching pydantic-ai-backend's sandbox contract."""

from __future__ import annotations

import base64
import json
import os
import re
import shlex
import urllib.error
import urllib.request
from collections.abc import Mapping
from dataclasses import dataclass
from typing import Any, Optional, TypedDict, Union

_CMD_DONE_RE = re.compile(r"(?:\r?\n)?__CMD_DONE__:(-?\d+)\s*$")
_ENV_KEY_RE = re.compile(r"^[A-Za-z_][A-Za-z0-9_]*$")

DEFAULT_BASE_URL: str = "https://chronovm.com"
"""Default ChronoVM Edge API base URL."""

DEFAULT_TEMPLATE: str = "coding-agent"
"""Default ChronoVM template used when no template/checkpoint is given."""


class ChronoVMError(Exception):
    """Raised for ChronoVM API transport, parsing, or non-success errors."""


class SandboxNotFoundError(ChronoVMError):
    """Raised when a referenced sandbox id does not exist (non-idempotent paths)."""


@dataclass
class ExecuteResponse:
    """Response from command execution in a sandbox (mirrors pydantic_ai_backends.types)."""

    output: str
    exit_code: Optional[int] = None
    truncated: bool = False


@dataclass
class EditResult:
    """Result of an edit operation (mirrors pydantic_ai_backends.types.EditResult)."""

    path: Optional[str] = None
    error: Optional[str] = None
    occurrences: Optional[int] = None


@dataclass
class WriteResult:
    """Result of a write operation (mirrors pydantic_ai_backends.types.WriteResult)."""

    path: Optional[str] = None
    error: Optional[str] = None


class FileInfo(TypedDict, total=False):
    """Information about a file or directory (mirrors pydantic_ai_backends.types.FileInfo)."""

    name: str
    path: str
    is_dir: bool
    size: Optional[int]
    modified_at: Optional[str]


class GrepMatch(TypedDict):
    """A single grep match result (mirrors pydantic_ai_backends.types.GrepMatch)."""

    path: str
    line_number: int
    line: str


@dataclass
class SandboxInfo:
    """Sandbox state information returned by ChronoVM."""

    id: str
    status: str
    template: Optional[str]
    vcpus: int
    memory_mb: int
    env: dict[str, str]
    created_at: str
    timeout_secs: int


def _shell_quote(value: str) -> str:
    """Quote `value` for safe interpolation into an `sh -c` string."""
    return shlex.quote(value)


class ChronoVMSandbox:
    """Backend adapter over the ChronoVM Edge REST API, matching pydantic-ai-backend's sandbox contract.

    Zero runtime dependencies: stdlib ``urllib`` only. Not a coroutine -- it uses
    the same synchronous lifecycle shape (``start``/``stop``/context manager) as
    ``KubernetesPodSandbox``, and layers ``execute``/``read``/``write``/``edit``/
    ``glob_info``/``grep_raw``/``ls_info`` on top of ChronoVM's ``/exec`` endpoint,
    following the same command/exec parsing as
    ``packages/opensandbox-chronovm/src/opensandbox_chronovm/backend.py``.

    ChronoVM-native extras (not part of the base ``CommandRunner`` contract, but
    what issue #201 asks this backend to expose):

    - ``checkpoint()`` -- snapshot to a checkpoint id (``daemon.ckpt_id``).
    - ``fork(checkpoint_id=...)`` -- new sandbox from a checkpoint, or from this
      sandbox's own last checkpoint if none is given.
    - ``sleep()``/``wake()`` -- $0/hr pause/resume between agent turns.

    Example:
        ```python
        from pydantic_ai_backend_chronovm import ChronoVMSandbox

        with ChronoVMSandbox() as sandbox:
            result = sandbox.execute("echo hello")
            print(result.output)
        ```
    """

    def __init__(
        self,
        *,
        api_base: Optional[str] = None,
        api_key: Optional[str] = None,
        template: Optional[str] = None,
        vcpus: int = 1,
        memory_mb: int = 512,
        timeout_secs: int = 60,
        work_dir: str = "/workspace",
    ) -> None:
        """Initialise the adapter.

        Args:
            api_base: Base URL for ChronoVM Edge API. Defaults to ``api_base``
                from the environment-agnostic :data:`DEFAULT_BASE_URL`
                (``https://chronovm.com``).
            api_key: API key for authentication. Falls back to the
                ``CHRONOVM_API_KEY`` environment variable when ``None``.
            template: ChronoVM template name to instantiate the sandbox from.
                Defaults to :data:`DEFAULT_TEMPLATE` (``coding-agent``).
            vcpus: vCPU count for the sandbox (1-32).
            memory_mb: Memory in MB for the sandbox (>= 128).
            timeout_secs: HTTP request timeout, in seconds.
            work_dir: Working directory commands are prefixed with ``cd`` into.
        """
        resolved_base = api_base if api_base is not None else DEFAULT_BASE_URL
        resolved_key = api_key if api_key is not None else os.environ.get("CHRONOVM_API_KEY", "")
        self.api_base: str = resolved_base.rstrip("/")
        self.api_key: str = resolved_key
        self.timeout_secs: int = timeout_secs
        self.template: str = template if template is not None else DEFAULT_TEMPLATE
        self.vcpus: int = vcpus
        self.memory_mb: int = memory_mb
        self.work_dir: str = work_dir

        self._sandbox_id: Optional[str] = None
        self._status: str = "stopped"
        self._last_checkpoint_id: Optional[str] = None

    @property
    def id(self) -> Optional[str]:
        """The ChronoVM sandbox id, or ``None`` before :meth:`start` succeeds."""
        return self._sandbox_id

    @property
    def status(self) -> str:
        """Last known lifecycle status reported by this adapter instance."""
        return self._status

    @property
    def is_alive(self) -> bool:
        """Whether this instance believes a sandbox is currently started."""
        return self._sandbox_id is not None and self._status in {"running", "slept", "paused"}

    @property
    def last_checkpoint_id(self) -> Optional[str]:
        """The checkpoint id from the most recent :meth:`checkpoint` call, if any."""
        return self._last_checkpoint_id

    # -- transport -----------------------------------------------------------------

    def _request(
        self,
        method: str,
        path: str,
        data: Optional[Mapping[str, Any]] = None,
    ) -> tuple[int, dict[str, Any]]:
        """Make an HTTP request to the ChronoVM Edge API.

        Returns ``(status_code, response_json)``. ``response_json`` is ``{}`` for
        an empty body, or ``{"error": <raw body>}`` when a non-success status
        carries a non-JSON body.

        Raises:
            ChronoVMError: On a transport-level failure or unparseable JSON body.
        """
        url = f"{self.api_base}{path}"
        headers: dict[str, str] = {
            "Authorization": f"Bearer {self.api_key}",
            "Content-Type": "application/json",
        }

        body_bytes: Optional[bytes] = None
        if data is not None:
            body_bytes = json.dumps(dict(data)).encode("utf-8")

        req = urllib.request.Request(url, data=body_bytes, headers=headers, method=method)

        try:
            with urllib.request.urlopen(req, timeout=self.timeout_secs) as resp:
                status = int(getattr(resp, "status", 200))
                resp_body = resp.read().decode("utf-8")

                if resp_body:
                    try:
                        parsed: Any = json.loads(resp_body)
                    except json.JSONDecodeError as error:
                        raise ChronoVMError(f"Invalid JSON response: {error}") from error
                    json_resp: dict[str, Any] = parsed if isinstance(parsed, dict) else {}
                else:
                    json_resp = {}

                return (status, json_resp)

        except urllib.error.HTTPError as error:
            raw = error.read().decode("utf-8")
            try:
                parsed_error: Any = json.loads(raw) if raw else {}
            except json.JSONDecodeError:
                parsed_error = {"error": raw}
            json_resp_err: dict[str, Any] = (
                parsed_error if isinstance(parsed_error, dict) else {"error": raw}
            )
            return (error.code, json_resp_err)

        except urllib.error.URLError as error:
            raise ChronoVMError(f"Request failed: {error.reason}") from error

    @staticmethod
    def _error_message(resp: dict[str, Any], fallback: str) -> str:
        """Extract a human-readable message from a ChronoVM error response."""
        raw = resp.get("error") or resp.get("message") or fallback
        return str(raw)

    @staticmethod
    def _daemon_dict(resp: dict[str, Any]) -> dict[str, Any]:
        """The ``daemon`` sub-dict of a ChronoVM response, or ``{}`` when absent."""
        daemon = resp.get("daemon")
        return daemon if isinstance(daemon, dict) else {}

    def _parse_sandbox_info(self, resp: dict[str, Any], *, default_status: str = "unknown") -> SandboxInfo:
        """Parse a ChronoVM sandbox response into :class:`SandboxInfo`.

        Args:
            resp: The parsed JSON response body.
            default_status: The status to assume when neither the response nor
                its ``daemon`` sub-dict reports one explicitly. Callers that
                know the sandbox must be usable immediately after a successful
                ``POST`` (create, fork) pass ``"running"``.
        """
        daemon = self._daemon_dict(resp)
        sandbox_id = (
            resp.get("id")
            or resp.get("vm_id")
            or resp.get("sandbox_id")
            or daemon.get("vm_id")
            or daemon.get("id")
        )
        if sandbox_id is None:
            raise ChronoVMError(f"Response missing 'id'/'vm_id': {resp}")

        if resp.get("ok") is True and default_status == "unknown":
            default_status = "running"
        raw_env = resp.get("env") or {}
        env: dict[str, str] = {str(k): str(v) for k, v in raw_env.items()} if isinstance(raw_env, dict) else {}

        return SandboxInfo(
            id=str(sandbox_id),
            status=str(resp.get("status") or daemon.get("status") or default_status),
            template=resp.get("template") or daemon.get("template"),
            vcpus=int(resp.get("vcpus") or daemon.get("vcpus") or 1),
            memory_mb=int(resp.get("memory_mb") or daemon.get("memory_mb") or 512),
            env=env,
            created_at=str(resp.get("created_at", "")),
            timeout_secs=int(resp.get("timeout_secs", 3600)),
        )

    def _exec_command(
        self,
        command: str,
        *,
        env: Optional[Mapping[str, str]] = None,
        timeout_secs: Optional[int] = None,
    ) -> tuple[int, str, str]:
        """Run `command` in the started sandbox via ChronoVM's ``/exec`` endpoint.

        Returns ``(exit_code, stdout, stderr)`` after stripping ChronoVM's
        ``__CMD_DONE__:<code>`` sentinel from stdout. When `env` is given, keys
        are validated and injected secret-safely via a base64-wrapped ``sh -c``
        script (matching the reference OpenSandbox adapter) instead of being
        interpolated raw into the command string.

        Raises:
            ChronoVMError: If the sandbox has not been started, or the API errors.
        """
        if self._sandbox_id is None:
            raise ChronoVMError("Sandbox not started; call start() first")

        wrapped = command
        if env:
            exports: list[str] = []
            for key, value in env.items():
                if not _ENV_KEY_RE.match(key):
                    raise ChronoVMError(f"Invalid environment variable name: {key!r}")
                exports.append(f"export {key}={_shell_quote(value)}")
            script = "\n".join([*exports, wrapped])
            b64 = base64.b64encode(script.encode("utf-8")).decode("ascii")
            wrapped = f'sh -c "$(printf %s {b64} | base64 -d)"'

        payload: dict[str, Any] = {
            "command": wrapped,
            "timeout_secs": timeout_secs if timeout_secs is not None else self.timeout_secs,
        }
        if env is not None:
            payload["env"] = dict(env)

        status, resp = self._request(
            "POST",
            f"/edge/v1/sandboxes/{self._sandbox_id}/exec",
            payload,
        )

        if status == 404:
            raise SandboxNotFoundError(f"Sandbox {self._sandbox_id} not found")
        if status != 200:
            raise ChronoVMError(
                f"Exec failed ({status}): {self._error_message(resp, 'exec request failed')}"
            )

        daemon = self._daemon_dict(resp)
        raw_stdout = str(
            resp.get("stdout")
            if resp.get("stdout") is not None
            else daemon.get("stdout")
            if daemon.get("stdout") is not None
            else daemon.get("output", "")
        )
        raw_stderr = str(
            resp.get("stderr") if resp.get("stderr") is not None else daemon.get("stderr", "")
        )
        exit_code_val: Union[int, None] = (
            resp.get("exit_code") if resp.get("exit_code") is not None else daemon.get("exit_code")
        )
        match = _CMD_DONE_RE.search(raw_stdout)
        if match:
            if exit_code_val is None:
                exit_code_val = int(match.group(1))
            raw_stdout = raw_stdout[: match.start()]
        return (
            int(exit_code_val) if exit_code_val is not None else 0,
            raw_stdout,
            raw_stderr,
        )

    # -- lifecycle (CommandRunner surface) ------------------------------------------

    def start(self) -> "ChronoVMSandbox":
        """Create the underlying ChronoVM sandbox. Idempotent per-instance.

        Returns:
            ``self``, for chaining.
        """
        if self._sandbox_id is not None and self._status in {"running", "slept", "paused"}:
            return self

        payload: dict[str, Any] = {
            "template": self.template,
            "vcpus": self.vcpus,
            "memory_mb": self.memory_mb,
            "timeout_secs": 3600,
        }

        status, resp = self._request("POST", "/edge/v1/sandboxes", payload)
        if status not in (200, 201):
            raise ChronoVMError(
                f"Create sandbox failed ({status}): {self._error_message(resp, 'create failed')}"
            )

        info = self._parse_sandbox_info(resp, default_status="running")
        self._sandbox_id = info.id
        self._status = info.status
        return self

    def stop(self, purge: bool = False) -> None:
        """Delete the underlying sandbox (idempotent: 404 is treated as success).

        Args:
            purge: Unused alias for parity with ``DockerSandbox.stop(purge=...)``;
                ChronoVM's ``DELETE`` is always a full delete.
        """
        if self._sandbox_id is None:
            return

        status, resp = self._request("DELETE", f"/edge/v1/sandboxes/{self._sandbox_id}")
        if status == 404:
            self._sandbox_id = None
            self._status = "stopped"
            return
        if status not in (200, 204):
            raise ChronoVMError(
                f"Delete failed ({status}): {self._error_message(resp, 'delete failed')}"
            )
        self._sandbox_id = None
        self._status = "stopped"

    def __enter__(self) -> "ChronoVMSandbox":
        """Context-manager entry: calls :meth:`start`."""
        return self.start()

    def __exit__(self, exc_type: object, exc: object, tb: object) -> None:
        """Context-manager exit: calls :meth:`stop`."""
        self.stop()

    def __del__(self) -> None:
        """Best-effort delete of the sandbox if still started and unreferenced."""
        try:
            if self._sandbox_id is not None and self._status in {"running", "slept", "paused"}:
                self.stop()
        except Exception:
            pass

    # -- command contract (execute / read / write / edit / glob / grep / ls) ----------

    def execute(
        self,
        command: str,
        *,
        env: Optional[Mapping[str, str]] = None,
        timeout_secs: Optional[int] = None,
        work_dir: Optional[str] = None,
    ) -> ExecuteResponse:
        """Run `command` through ``bash -lc`` in the sandbox's working directory.

        Args:
            command: The shell command string.
            env: Optional extra environment variables, injected secret-safely.
            timeout_secs: Per-command timeout override, in seconds.
            work_dir: Working directory override for this call only.

        Raises:
            ChronoVMError: If the sandbox is not started, or the API errors.
        """
        cwd = work_dir if work_dir is not None else self.work_dir
        wrapped = f"cd {_shell_quote(cwd)} && {{ {command} ; }}; exit $?"
        exit_code, stdout, _stderr = self._exec_command(
            wrapped, env=env, timeout_secs=timeout_secs
        )
        return ExecuteResponse(output=stdout, exit_code=exit_code)

    def read(self, path: str, *, encoding: str = "utf-8") -> str:
        """Read a file's text content, base64-decoded inside the sandbox.

        Raises:
            ChronoVMError: If the file does not exist or cannot be read.
        """
        exit_code, stdout, stderr = self._exec_command(
            f"base64 {_shell_quote(path)} 2>/dev/null"
        )
        if exit_code != 0:
            raise ChronoVMError(f"read({path!r}) failed: {stderr or 'exit ' + str(exit_code)}")
        raw = base64.b64decode(stdout.strip())
        return raw.decode(encoding)

    def write(self, path: str, content: str, *, mode: str = "overwrite") -> WriteResult:
        """Write `content` to `path`, base64-encoded inside the sandbox.

        Args:
            path: Absolute or work-dir-relative path to write.
            content: Text content to write.
            mode: ``"overwrite"`` (default) or ``"append"``.

        Returns:
            :class:`WriteResult` with ``path`` set on success, or ``error`` set.
        """
        b64 = base64.b64encode(content.encode("utf-8")).decode("ascii")
        redirect = ">>" if mode == "append" else ">"
        quoted_path = _shell_quote(path)
        command = f'mkdir -p "$(dirname {quoted_path})" && printf %s {b64} | base64 -d {redirect} {quoted_path}'
        exit_code, _stdout, stderr = self._exec_command(command)
        if exit_code != 0:
            return WriteResult(path=path, error=stderr or f"exit {exit_code}")
        return WriteResult(path=path)

    def edit(
        self,
        path: str,
        old_text: str,
        new_text: str,
        *,
        count: int = -1,
    ) -> EditResult:
        """Replace `old_text` with `new_text` in `path` using an in-sandbox `python3` script.

        Args:
            path: File path to edit.
            old_text: Exact text to find.
            new_text: Replacement text.
            count: Maximum replacements; ``-1`` (default) replaces all occurrences.

        Returns:
            :class:`EditResult` with ``occurrences`` set to the number of
            replacements made, or ``error`` set when nothing matched or the
            edit failed.
        """
        script = (
            "import sys\n"
            "path, old, new, count = sys.argv[1], sys.argv[2], sys.argv[3], int(sys.argv[4])\n"
            "with open(path, 'r', encoding='utf-8') as f:\n"
            "    data = f.read()\n"
            "if old not in data:\n"
            "    print('__EDIT_NO_MATCH__')\n"
            "    sys.exit(0)\n"
            "n = data.count(old)\n"
            "data = data.replace(old, new) if count < 0 else data.replace(old, new, count)\n"
            "with open(path, 'w', encoding='utf-8') as f:\n"
            "    f.write(data)\n"
            "print('__EDIT_DONE__:' + str(n))\n"
        )
        b64_script = base64.b64encode(script.encode("utf-8")).decode("ascii")
        command = (
            f"printf %s {b64_script} | base64 -d > /tmp/.chronovm_edit.py && "
            f"python3 /tmp/.chronovm_edit.py {_shell_quote(path)} "
            f"{_shell_quote(old_text)} {_shell_quote(new_text)} {count}"
        )
        exit_code, stdout, stderr = self._exec_command(command)
        if exit_code != 0:
            return EditResult(path=path, error=stderr or f"exit {exit_code}")

        match = re.search(r"__EDIT_DONE__:(\d+)", stdout)
        if match:
            return EditResult(path=path, occurrences=int(match.group(1)))
        if "__EDIT_NO_MATCH__" in stdout:
            return EditResult(path=path, error="text not found")
        return EditResult(path=path, error=stderr or "unknown edit result")

    def glob_info(self, pattern: str, *, path: str = ".") -> list[FileInfo]:
        """Glob `pattern` under `path` and return one :class:`FileInfo` per match.

        Implemented via a single ``find``-style shell command emitting
        NUL-separated ``path|is_dir|size`` records, parsed client-side.

        Raises:
            ChronoVMError: If the underlying command fails.
        """
        command = (
            f"cd {_shell_quote(path)} && find . -path {_shell_quote(pattern)} -printf '%p\\t%y\\t%s\\t%T@\\n' 2>/dev/null"
        )
        exit_code, stdout, stderr = self._exec_command(command)
        if exit_code != 0:
            raise ChronoVMError(f"glob_info({pattern!r}) failed: {stderr or 'exit ' + str(exit_code)}")

        results: list[FileInfo] = []
        for line in stdout.splitlines():
            if not line:
                continue
            parts = line.split("\t")
            if len(parts) < 2:
                continue
            rel_path = parts[0]
            is_dir = parts[1] == "d"
            size: Optional[int] = None
            if len(parts) >= 3 and parts[2]:
                try:
                    size = int(parts[2])
                except ValueError:
                    size = None
            info: FileInfo = {"name": rel_path.rsplit("/", 1)[-1], "path": rel_path, "is_dir": is_dir, "size": size}
            results.append(info)
        return results

    def grep_raw(
        self,
        pattern: str,
        *,
        path: str = ".",
        glob: Optional[str] = None,
    ) -> list[GrepMatch]:
        """Search `pattern` (a basic regex) across files under `path`.

        Args:
            pattern: Basic regex pattern (``grep`` syntax).
            path: Directory to search, defaulting to the working directory.
            glob: Optional filename glob to restrict matches (``grep --include``).

        Returns:
            A list of :class:`GrepMatch` (``path``, ``line_number``, ``line``).

        Raises:
            ChronoVMError: If the underlying command fails for a reason other
                than "no matches" (``grep`` exit code 1).
        """
        include_args = f"--include {_shell_quote(glob)}" if glob else ""
        command = f"cd {_shell_quote(path)} && grep -rnH {include_args} -- {_shell_quote(pattern)} . 2>/dev/null"
        exit_code, stdout, _stderr = self._exec_command(command)
        if exit_code not in (0, 1):
            raise ChronoVMError(f"grep_raw({pattern!r}) failed: exit {exit_code}")

        results: list[GrepMatch] = []
        for line in stdout.splitlines():
            if not line:
                continue
            file_part, sep, rest = line.partition(":")
            if not sep:
                continue
            line_number_str, sep2, content = rest.partition(":")
            if not sep2:
                continue
            try:
                line_number = int(line_number_str)
            except ValueError:
                continue
            results.append({"path": file_part, "line_number": line_number, "line": content})
        return results

    def ls_info(self, path: str = ".") -> list[FileInfo]:
        """List entries directly under `path` as :class:`FileInfo` records.

        Raises:
            ChronoVMError: If the underlying command fails.
        """
        command = (
            f"cd {_shell_quote(path)} 2>/dev/null && "
            "(find . -mindepth 1 -maxdepth 1 -printf '%f|%p|%y|%s\\n' 2>/dev/null || "
            "python3 -c 'import os; [print(f\"{e.name}|./{e.name}|{\\\"d\\\" if e.is_dir() else \\\"f\\\"}|{e.stat().st_size}\") for e in sorted(os.scandir(\".\"), key=lambda x: x.name)]')"
        )
        exit_code, stdout, stderr = self._exec_command(command)
        if exit_code != 0:
            raise ChronoVMError(f"ls_info({path!r}) failed: {stderr or 'exit ' + str(exit_code)}")

        results: list[FileInfo] = []
        for line in stdout.splitlines():
            if not line:
                continue
            parts = line.split("\t") if "\t" in line else line.split("|")
            if len(parts) < 3:
                continue
            name = parts[0]
            full_path = parts[1]
            is_dir = parts[2] == "d"
            size: Optional[int] = None
            if len(parts) >= 4 and parts[3]:
                try:
                    size = int(parts[3])
                except ValueError:
                    size = None
            info: FileInfo = {"name": name, "path": full_path, "is_dir": is_dir, "size": size}
            results.append(info)
        return results

    # -- ChronoVM-native extras -------------------------------------------------------

    def checkpoint(self) -> str:
        """Snapshot the running sandbox and return its checkpoint id.

        Raises:
            ChronoVMError: If the sandbox is not started, or the API errors.
        """
        if self._sandbox_id is None:
            raise ChronoVMError("Sandbox not started; call start() first")

        status, resp = self._request(
            "POST",
            f"/edge/v1/sandboxes/{self._sandbox_id}/checkpoint",
            {},
        )
        if status == 404:
            raise SandboxNotFoundError(f"Sandbox {self._sandbox_id} not found")
        if status not in (200, 201):
            raise ChronoVMError(
                f"Checkpoint failed ({status}): {self._error_message(resp, 'checkpoint failed')}"
            )

        daemon = self._daemon_dict(resp)
        checkpoint_id = (
            resp.get("checkpoint_id")
            or resp.get("ckpt_id")
            or daemon.get("checkpoint_id")
            or daemon.get("ckpt_id")
            or resp.get("id")
        )
        if checkpoint_id is None:
            raise ChronoVMError(f"Checkpoint response missing checkpoint_id: {resp}")

        self._last_checkpoint_id = str(checkpoint_id)
        return self._last_checkpoint_id

    def fork(
        self,
        *,
        checkpoint_id: Optional[str] = None,
        vcpus: Optional[int] = None,
        memory_mb: Optional[int] = None,
    ) -> "ChronoVMSandbox":
        """Fork a new sandbox from a checkpoint, as a fresh :class:`ChronoVMSandbox`.

        Args:
            checkpoint_id: Checkpoint id from :meth:`checkpoint`. Defaults to
                this instance's own most recent checkpoint (``last_checkpoint_id``),
                or its current ``template`` if it has never checkpointed.
            vcpus: vCPU override for the forked sandbox; defaults to this
                instance's ``vcpus``.
            memory_mb: Memory override; defaults to this instance's ``memory_mb``.

        Returns:
            A new, already-started :class:`ChronoVMSandbox` instance pointing at
            the forked sandbox id.

        Raises:
            ChronoVMError: If no checkpoint/template is available, or the API errors.
        """
        resolved_checkpoint = checkpoint_id or self._last_checkpoint_id or self.template
        payload: dict[str, Any] = {
            "template": resolved_checkpoint,
            "vcpus": vcpus if vcpus is not None else self.vcpus,
            "memory_mb": memory_mb if memory_mb is not None else self.memory_mb,
        }

        status, resp = self._request("POST", "/edge/v1/sandboxes", payload)
        if status not in (200, 201):
            raise ChronoVMError(
                f"Fork failed ({status}): {self._error_message(resp, 'fork failed')}"
            )

        info = self._parse_sandbox_info(resp, default_status="running")
        forked = ChronoVMSandbox(
            api_base=self.api_base,
            api_key=self.api_key,
            template=resolved_checkpoint,
            vcpus=payload["vcpus"] if isinstance(payload["vcpus"], int) else self.vcpus,
            memory_mb=payload["memory_mb"] if isinstance(payload["memory_mb"], int) else self.memory_mb,
            timeout_secs=self.timeout_secs,
            work_dir=self.work_dir,
        )
        forked._sandbox_id = info.id
        forked._status = info.status
        forked._last_checkpoint_id = resolved_checkpoint if checkpoint_id or self._last_checkpoint_id else None
        return forked

    def sleep(self) -> None:
        """Pause the sandbox ($0/hr between agent turns). Idempotent.

        Raises:
            ChronoVMError: If the sandbox is not started, or the API errors.
        """
        if self._sandbox_id is None:
            raise ChronoVMError("Sandbox not started; call start() first")

        status, resp = self._request("POST", f"/edge/v1/sandboxes/{self._sandbox_id}/sleep", {})
        if status == 404:
            raise SandboxNotFoundError(f"Sandbox {self._sandbox_id} not found")
        if status not in (200, 204):
            raise ChronoVMError(
                f"Sleep failed ({status}): {self._error_message(resp, 'sleep failed')}"
            )
        self._status = "slept"

    def wake(self) -> None:
        """Resume a sandbox previously paused with :meth:`sleep`. Idempotent.

        Raises:
            ChronoVMError: If the sandbox is not started, or the API errors.
        """
        if self._sandbox_id is None:
            raise ChronoVMError("Sandbox not started; call start() first")

        status, resp = self._request("POST", f"/edge/v1/sandboxes/{self._sandbox_id}/wake", {})
        if status == 404:
            raise SandboxNotFoundError(f"Sandbox {self._sandbox_id} not found")
        if status not in (200, 204):
            raise ChronoVMError(
                f"Wake failed ({status}): {self._error_message(resp, 'wake failed')}"
            )
        self._status = "running"