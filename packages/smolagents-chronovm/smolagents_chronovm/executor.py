"""ChronoVM RemotePythonExecutor & Tool implementations for Hugging Face smolagents."""

from __future__ import annotations

import base64
import json
import os
import shlex
from types import TracebackType
from typing import Any, Protocol

from chronovm.client import ChronoVMClient
from smolagents.local_python_executor import CodeOutput
from smolagents.monitoring import AgentLogger, LogLevel
from smolagents.remote_executors import RemotePythonExecutor
from smolagents.tools import Tool
from smolagents.utils import AgentError

DEFAULT_BASE_URL = "https://chronovm.com"
_REPL_SOCK = "/tmp/_cvm_smol_repl.sock"

_REPL_SERVER_SCRIPT = r"""
import ast, contextlib, io, json, os, socket, subprocess, traceback

SOCK = "/tmp/_cvm_smol_repl.sock"
try:
    os.unlink(SOCK)
except FileNotFoundError:
    pass

ns = {"__name__": "__main__", "__builtins__": __builtins__}

def run_snippet(code: str) -> dict:
    out_buf = io.StringIO()
    err_buf = io.StringIO()
    result_val = None
    is_final = False
    final_encoded = None
    err_info = None
    try:
        lines = code.splitlines()
        py_lines = []
        for line in lines:
            stripped = line.lstrip()
            if stripped.startswith("!"):
                cmd = stripped[1:].strip()
                proc = subprocess.run(cmd, shell=True, capture_output=True, text=True)
                if proc.stdout:
                    out_buf.write(proc.stdout)
                if proc.stderr:
                    err_buf.write(proc.stderr)
                if proc.returncode != 0:
                    raise RuntimeError(f"Shell command failed ({proc.returncode}): {cmd}\n{proc.stderr}")
            else:
                py_lines.append(line)
        py_code = "\n".join(py_lines)
        if py_code.strip():
            tree = ast.parse(py_code, mode="exec")
            with contextlib.redirect_stdout(out_buf), contextlib.redirect_stderr(err_buf):
                if tree.body and isinstance(tree.body[-1], ast.Expr):
                    last_expr = ast.Expression(tree.body.pop().value)
                    if tree.body:
                        exec(compile(tree, "<smolagents>", "exec"), ns, ns)
                    result_val = eval(compile(last_expr, "<smolagents>", "eval"), ns, ns)
                else:
                    exec(compile(tree, "<smolagents>", "exec"), ns, ns)
    except BaseException as exc:
        if type(exc).__name__ == "FinalAnswerException":
            is_final = True
            final_encoded = getattr(exc, "value", None)
        else:
            err_info = {
                "name": type(exc).__name__,
                "value": str(exc),
                "traceback": traceback.format_exc(),
            }
    logs = out_buf.getvalue()
    if err_buf.getvalue():
        logs = (logs + "\n" + err_buf.getvalue()) if logs else err_buf.getvalue()
    out_repr = None
    if result_val is not None:
        if isinstance(result_val, (str, int, float, bool, list, dict)):
            try:
                json.dumps(result_val)
                out_repr = result_val
            except Exception:
                out_repr = repr(result_val)
        else:
            out_repr = repr(result_val)
    return {
        "output": out_repr,
        "logs": logs,
        "is_final": is_final,
        "final_encoded": final_encoded,
        "error": err_info,
    }

srv = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
srv.bind(SOCK)
srv.listen(8)
while True:
    conn, _ = srv.accept()
    with conn:
        chunks = []
        while True:
            data = conn.recv(65536)
            if not data:
                break
            chunks.append(data)
        req = json.loads(b"".join(chunks).decode("utf-8"))
        resp = run_snippet(req.get("code", ""))
        conn.sendall(json.dumps(resp).encode("utf-8"))
"""

_REPL_CLIENT_SCRIPT = r"""
import base64, json, socket, sys
code = base64.b64decode(sys.argv[1]).decode("utf-8")
s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
s.connect("/tmp/_cvm_smol_repl.sock")
s.sendall(json.dumps({"code": code}).encode("utf-8"))
s.shutdown(socket.SHUT_WR)
chunks = []
while True:
    d = s.recv(65536)
    if not d:
        break
    chunks.append(d)
sys.stdout.write(b"".join(chunks).decode("utf-8"))
"""


class _ClientLike(Protocol):
    def create_sandbox(
        self,
        *,
        template: str = "coding-agent",
        vm_id: str | None = None,
        **extra: Any,
    ) -> Any: ...
    def _post(self, path: str, payload: dict[str, Any]) -> dict[str, Any]: ...
    def scale_sandbox(
        self,
        vm_id: str,
        vcpus: int | None = None,
        mem_mib: int | None = None,
        net_mbps: int | None = None,
        disk_iops: int | None = None,
    ) -> dict[str, Any]: ...
    def stop_vm(self, vm_id: str) -> dict[str, Any]: ...


def _resolve_client(
    api_key: str | None = None,
    base_url: str | None = None,
    timeout: int = 60,
    client: _ClientLike | None = None,
) -> _ClientLike:
    if client is not None:
        return client
    resolved_key = api_key or os.environ.get("CHRONOVM_API_KEY", "")
    if not resolved_key:
        raise ValueError(
            "ChronoVM API key required: pass api_key=... or set CHRONOVM_API_KEY "
            "(free $5 key at https://chronovm.com/studio?tab=billing&mode=register&utm_source=pypi_smolagents_chronovm "
            "or POST https://chronovm.com/edge/v1/agent/trial)."
        )
    resolved_url = base_url or os.environ.get("CHRONOVM_EDGE_URL") or DEFAULT_BASE_URL
    return ChronoVMClient(base_url=resolved_url, api_key=resolved_key, timeout=timeout)


def _exec_cmd(
    client: _ClientLike,
    vm_id: str,
    cmd: str,
    timeout_secs: int,
) -> tuple[str, str, int]:
    data = client._post(
        f"/edge/v1/sandboxes/{vm_id}/exec",
        {"cmd": cmd, "timeout_secs": timeout_secs},
    )
    daemon = data.get("daemon", {})
    if not isinstance(daemon, dict):
        daemon = {}
    stdout = daemon.get("clean_stdout")
    if not isinstance(stdout, str):
        stdout = str(daemon.get("stdout", ""))
    stderr = str(daemon.get("stderr", ""))
    exit_code = int(daemon.get("exit_code", 0))
    return stdout, stderr, exit_code


class ChronoVMExecutor(RemotePythonExecutor):  # type: ignore[misc]
    """Stateful smolagents ``RemotePythonExecutor`` backed by a bare-metal ChronoVM KVM microVM."""

    def __init__(
        self,
        additional_imports: list[str] | None = None,
        logger: Any | None = None,
        allow_pickle: bool = False,
        *,
        api_key: str | None = None,
        base_url: str | None = None,
        template: str = "base",
        cpus: int = 2,
        mem_mb: int = 2048,
        timeout: int = 60,
        client: _ClientLike | None = None,
    ) -> None:
        resolved_logger = logger if logger is not None else AgentLogger(level=LogLevel.INFO)
        imports = list(additional_imports or [])
        super().__init__(imports, resolved_logger, allow_pickle)

        self._client: _ClientLike = _resolve_client(api_key, base_url, timeout, client)
        self._timeout = timeout
        self._closed = False

        self.sandbox = self._client.create_sandbox(
            template=template,
            vcpus=cpus,
            memory_mb=mem_mb,
        )
        self.vm_id: str = str(self.sandbox.vm_id)
        self._start_repl_server()
        self.installed_packages: list[str] = self.install_packages(imports)
        self.logger.log(f"ChronoVM KVM microVM ready (vm_id={self.vm_id})", level=LogLevel.INFO)

    def _start_repl_server(self) -> None:
        srv_b64 = base64.b64encode(_REPL_SERVER_SCRIPT.encode("utf-8")).decode("ascii")
        cli_b64 = base64.b64encode(_REPL_CLIENT_SCRIPT.encode("utf-8")).decode("ascii")
        boot_cmd = (
            f"python3 -c 'import base64; "
            f"open(\"/tmp/_cvm_smol_srv.py\",\"w\").write(base64.b64decode(\"{srv_b64}\").decode()); "
            f"open(\"/tmp/_cvm_smol_cli.py\",\"w\").write(base64.b64decode(\"{cli_b64}\").decode())' && "
            f"nohup python3 /tmp/_cvm_smol_srv.py >/tmp/_cvm_smol_srv.log 2>&1 </dev/null & "
            f"for i in $(seq 1 50); do [ -S {_REPL_SOCK} ] && echo REPL_READY && exit 0; sleep 0.02; done; "
            f"cat /tmp/_cvm_smol_srv.log; exit 1"
        )
        stdout, stderr, _ = _exec_cmd(self._client, self.vm_id, boot_cmd, self._timeout)
        if "REPL_READY" not in stdout:
            raise AgentError(
                f"Failed to start ChronoVM smolagents REPL: {stdout}\n{stderr}",
                self.logger,
            )

    def run_code_raise_errors(self, code: str) -> CodeOutput:
        """Execute Python code inside the persistent ChronoVM KVM microVM."""
        payload_b64 = base64.b64encode(code.encode("utf-8")).decode("ascii")
        stdout, stderr, exit_code = _exec_cmd(
            self._client,
            self.vm_id,
            f"python3 /tmp/_cvm_smol_cli.py {shlex.quote(payload_b64)}",
            self._timeout,
        )
        raw = stdout.strip()
        if not raw:
            raise AgentError(
                f"Empty response from ChronoVM REPL (exit={exit_code}): {stderr}",
                self.logger,
            )
        try:
            data = json.loads(raw)
        except json.JSONDecodeError as exc:
            raise AgentError(
                f"Invalid JSON from ChronoVM REPL: {raw[:400]} ({exc})",
                self.logger,
            ) from exc

        logs = str(data.get("logs") or "")
        if data.get("is_final"):
            encoded = str(data.get("final_encoded") or "")
            final_answer = self._deserialize_final_answer(encoded, self.allow_pickle)
            return CodeOutput(output=final_answer, logs=logs, is_final_answer=True)

        err = data.get("error")
        if err:
            error_message = (
                f"{logs}\n"
                f"Executing code yielded an error:\n"
                f"{err.get('name', 'Error')}\n"
                f"{err.get('value', '')}\n"
                f"{err.get('traceback', '')}"
            )
            raise AgentError(error_message, self.logger)

        return CodeOutput(output=data.get("output"), logs=logs, is_final_answer=False)

    def install_packages(self, additional_imports: list[str]) -> list[str]:
        """Install requested Python packages inside the microVM (skips already-importable modules)."""
        if not additional_imports:
            return []
        pkgs_json = json.dumps(list(additional_imports))
        install_snippet = (
            f"import importlib.util, json, subprocess, sys\n"
            f"_pkgs = json.loads({pkgs_json!r})\n"
            f"_missing = [p for p in _pkgs if importlib.util.find_spec(p.split('[')[0].replace('-', '_')) is None and not (p.lower() == 'pillow' and importlib.util.find_spec('PIL') is not None)]\n"
            f"if _missing:\n"
            f"    _res = subprocess.run([sys.executable, '-m', 'pip', 'install', '--quiet', '--break-system-packages', *_missing], capture_output=True, text=True)\n"
            f"    if _res.returncode != 0:\n"
            f"        _res2 = subprocess.run([sys.executable, '-m', 'pip', 'install', '--quiet', *_missing], capture_output=True, text=True)\n"
            f"        if _res2.returncode != 0:\n"
            f"            print(_res2.stderr or _res.stderr)\n"
            f"    else:\n"
            f"        if _res.stdout:\n"
            f"            print(_res.stdout)\n"
        )
        code_output = self.run_code_raise_errors(install_snippet)
        if code_output.logs:
            self.logger.log(code_output.logs)
        return list(additional_imports)

    def scale(self, *, cpus: int | None = None, mem_mb: int | None = None) -> dict[str, Any]:
        """Resize vCPUs and RAM live with zero reboot (up to 32 vCPU / 64 GiB)."""
        return self._client.scale_sandbox(self.vm_id, vcpus=cpus, mem_mib=mem_mb)

    def sleep(self) -> dict[str, Any]:
        """Freeze the microVM at $0.00/hr while preserving full RAM + disk state."""
        return self._client._post(f"/edge/v1/sandboxes/{self.vm_id}/sleep", {})

    def wake(self) -> dict[str, Any]:
        """Wake a frozen microVM in ~7 ms."""
        return self._client._post(f"/edge/v1/sandboxes/{self.vm_id}/wake", {})

    def cleanup(self) -> None:
        """Destroy the underlying ChronoVM KVM microVM."""
        if self._closed:
            return
        self._closed = True
        try:
            self._client.stop_vm(self.vm_id)
        except Exception as exc:
            self.logger.log_error(f"Error cleaning up ChronoVM microVM {self.vm_id}: {exc}")

    def __enter__(self) -> ChronoVMExecutor:
        return self

    def __exit__(
        self,
        exc_type: type[BaseException] | None,
        exc: BaseException | None,
        tb: TracebackType | None,
    ) -> None:
        self.cleanup()


class ChronoVMSandboxTool(Tool):  # type: ignore[misc]
    """Standalone smolagents ``Tool`` that runs shell commands in a fresh ChronoVM KVM microVM."""

    name: str = "chronovm_sandbox_exec"
    description: str = (
        "Execute a shell or Python command inside a fresh, hardware-isolated ChronoVM "
        "bare-metal Linux 6.12 KVM microVM (sub-15 ms boot, automatic teardown)."
    )
    inputs: dict[str, dict[str, Any]] = {
        "command": {
            "type": "string",
            "description": "Shell command to execute inside the Linux 6.12 KVM microVM.",
        },
        "cpus": {
            "type": "integer",
            "description": "Number of vCPUs to allocate (1-32 on AMD Zen 5).",
            "nullable": True,
        },
    }
    output_type: str = "string"

    def __init__(
        self,
        *,
        api_key: str | None = None,
        base_url: str | None = None,
        template: str = "base",
        default_cpus: int = 2,
        mem_mb: int = 2048,
        timeout: int = 60,
        client: _ClientLike | None = None,
    ) -> None:
        super().__init__()
        self._api_key = api_key
        self._base_url = base_url
        self._template = template
        self._default_cpus = default_cpus
        self._mem_mb = mem_mb
        self._timeout = timeout
        self._client = client

    def forward(self, command: str, cpus: int | None = None) -> str:
        """Boot a fresh ChronoVM KVM microVM, execute ``command``, and tear it down."""
        client = _resolve_client(self._api_key, self._base_url, self._timeout, self._client)
        vcpus = cpus if cpus is not None else self._default_cpus
        sbx = client.create_sandbox(template=self._template, vcpus=vcpus, memory_mb=self._mem_mb)
        vm_id = str(sbx.vm_id)
        try:
            stdout, stderr, exit_code = _exec_cmd(client, vm_id, command, self._timeout)
            parts: list[str] = []
            if stdout:
                parts.append(stdout)
            if stderr:
                parts.append(f"[stderr]\n{stderr}")
            if not parts:
                parts.append(f"exit_code={exit_code}")
            return "\n".join(parts).strip()
        finally:
            client.stop_vm(vm_id)
