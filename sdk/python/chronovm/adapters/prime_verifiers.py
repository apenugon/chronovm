"""Prime Intellect ``verifiers`` v1 custom runtime backend for ChronoVM.

Implements ``verifiers.v1.runtimes.base.RuntimeBackend`` with native Merkle CoW
memory & filesystem snapshots (``SUPPORTS_MEMORY_SNAPSHOTS = True``), OCI task
images (``SUPPORTS_TASK_IMAGES = True``), separate stdout/stderr streams,
detached background services, and interactive stdin/kill process handles on
bare-metal AMD Zen 5 Linux 6.12 KVM microVMs.

Usage in a ``verifiers`` v1 environment config (TOML)::

    [env.agent.runtime]
    type = "custom"
    import_path = "chronovm.adapters.prime_verifiers.ChronoVMBackend"
    region = "us-east-1"
    vcpus = 4
    memory_mb = 4096

Imports ``verifiers`` lazily so ``chronovm`` retains zero runtime dependencies
when ``verifiers`` is not installed.
"""

from __future__ import annotations

import asyncio
import base64
import importlib
import json
import os
import re
import shlex
import uuid
from collections.abc import AsyncIterator, Callable, Mapping
from typing import Any, ClassVar

from chronovm.client import ChronoVMClient, ChronoVMHTTPError

__all__: list[str] = [
    "ChronoVMConfig",
    "ChronoVMRuntimeInfo",
    "ChronoVMProcess",
    "ChronoVMBackend",
    "build_verifiers_backend",
    "format_argv_command",
]

_SPLIT_RE = re.compile(
    r"__CVM_O__([A-Za-z0-9+/=]*)__CVM_E__([A-Za-z0-9+/=]*)__CVM_R__(-?\d+)"
)

_PY_RUN_HELPER = (
    "import base64,json,os,subprocess,sys;"
    "s=json.loads(base64.b64decode(sys.argv[1]).decode());"
    "wd=s.get('workdir') or '/workspace';"
    "os.makedirs(wd,exist_ok=True);"
    "env=dict(os.environ);"
    "env.update(s.get('env') or {});"
    "r=subprocess.run(s['argv'],input=b'',capture_output=True,cwd=wd,env=env);"
    "o=base64.b64encode(r.stdout).decode();"
    "e=base64.b64encode(r.stderr).decode();"
    "sys.stdout.write(f'__CVM_O__{o}__CVM_E__{e}__CVM_R__{r.returncode}')"
)

_PY_EXEC_RUNNER = (
    "import json,os,subprocess,sys;"
    "d=sys.argv[1];"
    "s=json.load(open(d+'/spec.json'));"
    "wd=s.get('workdir') or '/workspace';"
    "os.makedirs(wd,exist_ok=True);"
    "env=dict(os.environ);"
    "env.update(s.get('env') or {});"
    "hold=os.open(d+'/in',os.O_RDWR);"
    "out_f=open(d+'/out','wb');"
    "err_f=open(d+'/err','wb');"
    "p=subprocess.Popen(s['argv'],stdin=hold,stdout=out_f,stderr=err_f,"
    "cwd=wd,env=env,start_new_session=True,close_fds=True);"
    "tmp=d+'/pid.tmp';"
    "open(tmp,'w').write(str(p.pid));"
    "os.replace(tmp,d+'/pid');"
    "rc=p.wait();"
    "rc=(128-rc) if rc<0 else rc;"
    "out_f.close();err_f.close();os.close(hold);"
    "rtmp=d+'/rc.tmp';"
    "open(rtmp,'w').write(str(rc));"
    "os.replace(rtmp,d+'/rc')"
)

_PY_EXEC_LAUNCHER = (
    "import base64,json,os,subprocess,sys,time\n"
    "d=sys.argv[1]\n"
    "spec=base64.b64decode(sys.argv[2])\n"
    "runner=base64.b64decode(sys.argv[3]).decode()\n"
    "os.makedirs(d,exist_ok=True)\n"
    "os.mkfifo(d+'/in')\n"
    "open(d+'/spec.json','wb').write(spec)\n"
    "rfd,wfd=os.pipe();os.close(wfd)\n"
    "logf=open(d+'/runner.log','wb')\n"
    "subprocess.Popen([sys.executable,'-c',runner,d],"
    "stdin=rfd,stdout=logf,stderr=logf,start_new_session=True,close_fds=True)\n"
    "os.close(rfd);logf.close()\n"
    "t0=time.monotonic()\n"
    "while not os.path.exists(d+'/pid') and time.monotonic()-t0<2.0:\n"
    "    time.sleep(0.01)\n"
)


def format_argv_command(
    argv: list[str],
    *,
    env: Mapping[str, str] | None = None,
    workdir: str | None = None,
    user: str | None = None,
) -> str:
    """Format an argv list into a safe POSIX shell invocation."""
    parts: list[str] = []
    if workdir:
        parts.append(f"mkdir -p {shlex.quote(workdir)} && cd {shlex.quote(workdir)}")
    env_prefix = ""
    if env:
        env_prefix = (
            " ".join(f"{k}={shlex.quote(str(v))}" for k, v in env.items()) + " "
        )
    cmd_str = env_prefix + " ".join(shlex.quote(str(arg)) for arg in argv)
    if user:
        cmd_str = f"su -s /bin/sh {shlex.quote(user)} -c {shlex.quote(cmd_str)}"
    parts.append(cmd_str)
    return " && ".join(parts)


def _extract_exec_fields(raw: dict[str, Any]) -> tuple[int, str, str]:
    """Normalize ChronoVM ``/edge/v1/sandboxes/{id}/exec`` daemon response."""
    daemon_raw = raw.get("daemon")
    daemon: dict[str, Any] = daemon_raw if isinstance(daemon_raw, dict) else raw
    exit_code = int(daemon.get("exit_code", raw.get("exit_code", 0)))
    stdout = str(
        daemon.get("clean_stdout")
        if daemon.get("clean_stdout") is not None
        else daemon.get("stdout", raw.get("stdout", ""))
    )
    stderr = str(daemon.get("stderr", raw.get("stderr", "")))
    return exit_code, stdout, stderr


def _parse_split_io(raw: dict[str, Any]) -> tuple[int, bytes, bytes]:
    """Parse ``__CVM_O__...__CVM_E__...__CVM_R__...`` marker from guest output."""
    code, out_s, err_s = _extract_exec_fields(raw)
    m = _SPLIT_RE.search(out_s)
    if m is not None:
        out_b = base64.b64decode(m.group(1)) if m.group(1) else b""
        err_b = base64.b64decode(m.group(2)) if m.group(2) else b""
        rc = int(m.group(3))
        return rc, out_b, err_b
    return code, out_s.encode("utf-8"), err_s.encode("utf-8")


def build_verifiers_backend(
    base_mod: Any,
    custom_mod: Any,
    config_mod: Any,
    errors_mod: Any,
) -> tuple[Any, Any, Any, Any]:
    """Construct ``(ChronoVMConfig, ChronoVMRuntimeInfo, ChronoVMProcess, ChronoVMBackend)``."""
    CustomRuntimeConfig: Any = config_mod.CustomRuntimeConfig
    CustomRuntimeInfo: Any = custom_mod.CustomRuntimeInfo
    RuntimeBackend: Any = base_mod.RuntimeBackend
    RuntimeProcess: Any = base_mod.RuntimeProcess
    ProgramResult: Any = base_mod.ProgramResult
    Snapshot: Any = base_mod.Snapshot
    SandboxError: Any = errors_mod.SandboxError

    class ChronoVMConfig(CustomRuntimeConfig):  # type: ignore[misc]
        """Typed configuration for the ChronoVM bare-metal KVM microVM backend."""

        import_path: str = "chronovm.adapters.prime_verifiers.ChronoVMBackend"
        base_url: str = "https://chronovm.com"
        region: str = "us-east-1"
        template: str = "base"
        image: str = ""
        workdir: str = "/workspace"
        vcpus: int = 4
        memory_mb: int = 4096
        snapshot_id: str | None = None
        timeout: int = 120

    class ChronoVMRuntimeInfo(CustomRuntimeInfo):  # type: ignore[misc]
        """Resolved runtime metadata for a live ChronoVM microVM."""

        import_path: str = "chronovm.adapters.prime_verifiers.ChronoVMBackend"
        region: str = "us-east-1"
        template: str = "base"
        snapshot_id: str | None = None

    class ChronoVMProcess(RuntimeProcess):  # type: ignore[misc]
        """Async interactive process handle inside a ChronoVM microVM.

        Launches the target command detached inside the microVM with a dedicated
        stdin pipe, separate stdout/stderr capture files, PID tracking, and
        non-blocking ``poll()`` / ``terminate()`` / ``kill()`` / ``write()``.
        """

        def __init__(
            self,
            client: ChronoVMClient,
            vm_id: str,
            proc_dir: str,
        ) -> None:
            self._client = client
            self._vm_id = vm_id
            self._dir = proc_dir
            self._exit_code: int | None = None
            self._stdout_bytes: bytes | None = None
            self._stderr_bytes: bytes | None = None
            self._stdout_done = False
            self._stderr_done = False

        async def _guest_exec(self, cmd: str) -> dict[str, Any]:
            return await asyncio.to_thread(
                self._client._post,
                f"/edge/v1/sandboxes/{self._vm_id}/exec",
                {"cmd": cmd},
            )

        async def _collect_if_done(self) -> int | None:
            if self._exit_code is not None:
                return self._exit_code
            q_dir = shlex.quote(self._dir)
            cmd = (
                f"if [ -f {q_dir}/rc ]; then "
                f"_rc=$(cat {q_dir}/rc); "
                f"printf '__CVM_O__%s__CVM_E__%s__CVM_R__%s' "
                f"\"$(base64 < {q_dir}/out 2>/dev/null | tr -d '\\n')\" "
                f"\"$(base64 < {q_dir}/err 2>/dev/null | tr -d '\\n')\" "
                f"\"$_rc\"; "
                f"else printf '__CVM_RUNNING__'; fi"
            )
            resp = await self._guest_exec(cmd)
            _, out_s, _ = _extract_exec_fields(resp)
            if "__CVM_RUNNING__" in out_s and "__CVM_R__" not in out_s:
                return None
            rc, out_b, err_b = _parse_split_io(resp)
            self._exit_code = rc
            self._stdout_bytes = out_b
            self._stderr_bytes = err_b
            return rc

        @property
        def stdout(self) -> AsyncIterator[bytes]:
            async def _gen() -> AsyncIterator[bytes]:
                if self._stdout_done:
                    return
                self._stdout_done = True
                await self.wait()
                if self._stdout_bytes:
                    yield self._stdout_bytes

            return _gen()

        @property
        def stderr(self) -> AsyncIterator[bytes]:
            async def _gen() -> AsyncIterator[bytes]:
                if self._stderr_done:
                    return
                self._stderr_done = True
                await self.wait()
                if self._stderr_bytes:
                    yield self._stderr_bytes

            return _gen()

        async def write(self, data: bytes) -> None:
            b64 = base64.b64encode(data).decode("ascii")
            q_dir = shlex.quote(self._dir)
            q_b64 = shlex.quote(b64)
            cmd = f"printf %s {q_b64} | base64 -d > {q_dir}/in"
            await self._guest_exec(cmd)

        async def poll(self) -> int | None:
            return await self._collect_if_done()

        async def wait(self) -> int:
            delay = 0.03
            while True:
                rc = await self._collect_if_done()
                if rc is not None:
                    return rc
                await asyncio.sleep(delay)
                delay = min(delay * 1.5, 0.25)

        async def terminate(self) -> None:
            q_dir = shlex.quote(self._dir)
            cmd = (
                f"if [ -f {q_dir}/pid ]; then "
                f"kill -TERM $(cat {q_dir}/pid) 2>/dev/null || true; fi; "
                f"if [ -f {q_dir}/hold.pid ]; then "
                f"kill $(cat {q_dir}/hold.pid) 2>/dev/null || true; rm -f {q_dir}/hold.pid; fi"
            )
            await self._guest_exec(cmd)

        async def kill(self) -> None:
            q_dir = shlex.quote(self._dir)
            cmd = (
                f"if [ -f {q_dir}/pid ]; then "
                f"_p=$(cat {q_dir}/pid); "
                f"kill -9 -$_p $_p 2>/dev/null || true; fi; "
                f"if [ -f {q_dir}/hold.pid ]; then "
                f"kill -9 $(cat {q_dir}/hold.pid) 2>/dev/null || true; rm -f {q_dir}/hold.pid; fi; "
                f"if [ ! -f {q_dir}/rc ]; then printf '137' > {q_dir}/rc; fi"
            )
            await self._guest_exec(cmd)

    class ChronoVMBackend(RuntimeBackend):  # type: ignore[misc]
        """Bare-metal AMD Zen 5 Linux 6.12 KVM microVM runtime backend for ``verifiers`` v1.

        Supports full-state Merkle CoW memory & disk snapshots (``SUPPORTS_MEMORY_SNAPSHOTS``)
        and native OCI task images (``SUPPORTS_TASK_IMAGES``) so parallel RLVR / GRPO
        rollouts can branch from one warm environment in milliseconds.
        """

        is_local: bool = False
        SUPPORTS_TASK_IMAGES: ClassVar[bool] = True
        SUPPORTS_USER_SWITCHING: ClassVar[bool] = False
        SUPPORTS_STOP_CONFIRMATION: ClassVar[bool] = True
        SUPPORTS_MEMORY_LIMIT: ClassVar[bool] = True
        SUPPORTS_DISK_LIMIT: ClassVar[bool] = False
        SUPPORTS_COMPOSE: ClassVar[bool] = False
        SUPPORTS_MEMORY_SNAPSHOTS: ClassVar[bool] = True
        config_class: ClassVar[type[Any]] = ChronoVMConfig

        def __init__(
            self,
            config: ChronoVMConfig,
            name: str | None = None,
            *,
            client: ChronoVMClient | None = None,
        ) -> None:
            super().__init__(name)
            self.config: ChronoVMConfig = config
            base_url = os.environ.get("CHRONOVM_URL", config.base_url)
            api_key = os.environ.get("CHRONOVM_API_KEY", "")
            self._client: ChronoVMClient = client or ChronoVMClient(
                base_url=base_url,
                api_key=api_key,
                timeout=config.timeout,
            )
            self._vm_id: str | None = None
            self.info = ChronoVMRuntimeInfo(
                id=None,
                import_path=config.import_path,
                region=config.region,
                template=config.snapshot_id or config.image or config.template,
                snapshot_id=config.snapshot_id,
            )

        @property
        def vm_id(self) -> str | None:
            return self._vm_id

        def _require_vm_id(self) -> str:
            if not self._vm_id:
                raise SandboxError("ChronoVMBackend has not been started yet")
            return self._vm_id

        def _merged_env(
            self, runtime: Any, env: Mapping[str, str] | None
        ) -> dict[str, str]:
            merged: dict[str, str] = {}
            rt_env = getattr(runtime, "env", None)
            if isinstance(rt_env, Mapping):
                merged.update({str(k): str(v) for k, v in rt_env.items()})
            if env:
                merged.update({str(k): str(v) for k, v in env.items()})
            return merged

        def _effective_workdir(self, runtime: Any) -> str:
            rt_wd = getattr(runtime, "workdir", None)
            if isinstance(rt_wd, str) and rt_wd:
                return rt_wd
            return self.config.workdir or "/workspace"

        async def start(self) -> None:
            payload: dict[str, Any] = {
                "region": self.config.region,
                "vcpus": self.config.vcpus,
                "memory_mb": self.config.memory_mb,
            }
            if self.config.snapshot_id:
                payload["template"] = self.config.snapshot_id
            elif self.config.image:
                payload["oci_image"] = self.config.image
            else:
                payload["template"] = self.config.template

            resp = await asyncio.to_thread(
                self._client._post, "/edge/v1/sandboxes", payload
            )
            vm_id = str(resp.get("vm_id", ""))
            if not vm_id:
                raise SandboxError(f"ChronoVM create returned no vm_id: {resp}")
            self._vm_id = vm_id
            self.info.id = vm_id

        async def snapshot(
            self, taken: Callable[[Any], None] | None = None
        ) -> Any:
            vm_id = self._require_vm_id()
            ckpt_id = f"vf-{uuid.uuid4().hex[:12]}"
            snap = Snapshot(id=ckpt_id)
            if taken is not None:
                taken(snap)
            resp = await asyncio.to_thread(
                self._client._post,
                f"/edge/v1/sandboxes/{vm_id}/checkpoint",
                {"ckpt_id": ckpt_id},
            )
            if not resp.get("ok"):
                self.stray_snapshots.append(snap)
                raise SandboxError(f"ChronoVM checkpoint failed: {resp}")
            return snap

        async def wait_snapshot(self, snapshot: Any) -> int | None:
            return None

        @classmethod
        async def wait_restorable(cls, snapshot: Any) -> None:
            return None

        @classmethod
        def restore_config(cls, config: Any, snapshot: Any) -> Any:
            return config.model_copy(update={"snapshot_id": snapshot.id})

        async def run(
            self,
            runtime: Any,
            argv: list[str],
            env: dict[str, str],
            *,
            program: Any | None = None,
        ) -> Any:
            vm_id = self._require_vm_id()
            merged_env = self._merged_env(runtime, env)
            wd = self._effective_workdir(runtime)
            user = getattr(runtime, "user", None)
            if not user:
                spec_b64 = base64.b64encode(
                    json.dumps(
                        {"argv": list(argv), "env": merged_env, "workdir": wd}
                    ).encode("utf-8")
                ).decode("ascii")
                wrapped = (
                    f"python3 -c {shlex.quote(_PY_RUN_HELPER)} {shlex.quote(spec_b64)}"
                )
            else:
                inner = format_argv_command(
                    argv, env=merged_env, workdir=wd, user=user
                )
                wrapped = (
                    "_o=$(mktemp); _e=$(mktemp); "
                    f"printf '' | sh -c {shlex.quote(inner)} >\"$_o\" 2>\"$_e\"; _rc=$?; "
                    "printf '__CVM_O__%s__CVM_E__%s__CVM_R__%d' "
                    "\"$(base64 < \"$_o\" | tr -d '\\n')\" "
                    "\"$(base64 < \"$_e\" | tr -d '\\n')\" "
                    "\"$_rc\"; "
                    "rm -f \"$_o\" \"$_e\""
                )
            resp = await asyncio.to_thread(
                self._client._post,
                f"/edge/v1/sandboxes/{vm_id}/exec",
                {"cmd": wrapped},
            )
            code, out_b, err_b = _parse_split_io(resp)
            return ProgramResult(
                code,
                out_b.decode("utf-8", errors="replace"),
                err_b.decode("utf-8", errors="replace"),
            )

        async def exec(
            self, runtime: Any, argv: list[str], env: dict[str, str]
        ) -> Any:
            vm_id = self._require_vm_id()
            proc_dir = f"/tmp/vf-proc-{uuid.uuid4().hex[:12]}"
            merged_env = self._merged_env(runtime, env)
            wd = self._effective_workdir(runtime)
            spec_b64 = base64.b64encode(
                json.dumps(
                    {"argv": list(argv), "env": merged_env, "workdir": wd}
                ).encode("utf-8")
            ).decode("ascii")
            runner_b64 = base64.b64encode(
                _PY_EXEC_RUNNER.encode("utf-8")
            ).decode("ascii")
            launch = (
                f"python3 -c {shlex.quote(_PY_EXEC_LAUNCHER)} "
                f"{shlex.quote(proc_dir)} {shlex.quote(spec_b64)} {shlex.quote(runner_b64)}"
            )
            resp = await asyncio.to_thread(
                self._client._post,
                f"/edge/v1/sandboxes/{vm_id}/exec",
                {"cmd": launch},
            )
            code, out_s, err_s = _extract_exec_fields(resp)
            if code != 0:
                raise SandboxError(
                    f"ChronoVM exec launch failed (rc={code}): {err_s or out_s}"
                )
            return ChronoVMProcess(self._client, vm_id, proc_dir)

        async def run_background(
            self, runtime: Any, argv: list[str], env: dict[str, str], log: str
        ) -> None:
            vm_id = self._require_vm_id()
            wd = self._effective_workdir(runtime)
            q_wd = shlex.quote(wd)
            q_log = shlex.quote(log)
            inner = format_argv_command(
                argv,
                env=self._merged_env(runtime, env),
                workdir=None,
                user=getattr(runtime, "user", None),
            )
            cmd = (
                f"mkdir -p {q_wd} && cd {q_wd} && "
                f"mkdir -p \"$(dirname {q_log})\" && "
                f"setsid sh -c {shlex.quote(inner)} </dev/null > {q_log} 2>&1 &"
            )
            await asyncio.to_thread(
                self._client._post,
                f"/edge/v1/sandboxes/{vm_id}/exec",
                {"cmd": cmd},
            )

        async def write(self, runtime: Any, path: str, data: bytes) -> None:
            vm_id = self._require_vm_id()
            wd = self._effective_workdir(runtime)
            b64 = base64.b64encode(data).decode("ascii")
            q_wd = shlex.quote(wd)
            q_path = shlex.quote(path)
            q_b64 = shlex.quote(b64)
            cmd = (
                f"mkdir -p {q_wd} && cd {q_wd} && "
                f"mkdir -p \"$(dirname {q_path})\" && "
                f"printf %s {q_b64} | base64 -d > {q_path}"
            )
            resp = await asyncio.to_thread(
                self._client._post,
                f"/edge/v1/sandboxes/{vm_id}/exec",
                {"cmd": cmd},
            )
            code, _, stderr = _extract_exec_fields(resp)
            if code != 0:
                raise SandboxError(f"ChronoVM write {path!r} failed (rc={code}): {stderr}")

        def cleanup(self) -> None:
            vm_id = self._vm_id
            if not vm_id:
                return
            try:
                self._client._delete(f"/edge/v1/sandboxes/{vm_id}")
            except ChronoVMHTTPError as exc:
                if exc.status != 404:
                    raise
            except Exception:
                pass

        async def verify_stopped(self) -> None:
            vm_id = self._vm_id
            if not vm_id:
                return
            try:
                resp = await asyncio.to_thread(
                    self._client._get, f"/edge/v1/sandboxes/{vm_id}"
                )
            except ChronoVMHTTPError as exc:
                if exc.status == 404:
                    return
                raise SandboxError(f"verify_stopped failed: {exc}") from exc
            state = str(resp.get("state", resp.get("status", ""))).lower()
            if state not in ("stopped", "deleted", "terminated", ""):
                raise SandboxError(
                    f"ChronoVM sandbox {vm_id} is still active (state={state!r})"
                )

    return ChronoVMConfig, ChronoVMRuntimeInfo, ChronoVMProcess, ChronoVMBackend


ChronoVMConfig: Any = None
ChronoVMRuntimeInfo: Any = None
ChronoVMProcess: Any = None
ChronoVMBackend: Any = None

_vf_base: Any = None
_vf_custom: Any = None
_vf_config: Any = None
_vf_errors: Any = None

try:
    _vf_base = importlib.import_module("verifiers.v1.runtimes.base")
    _vf_custom = importlib.import_module("verifiers.v1.runtimes.backends.custom")
    _vf_config = importlib.import_module("verifiers.v1.configs.runtime")
    _vf_errors = importlib.import_module("verifiers.v1.errors")
except ImportError:
    _vf_base = None
    _vf_custom = None
    _vf_config = None
    _vf_errors = None

if _vf_base is not None:
    (
        ChronoVMConfig,
        ChronoVMRuntimeInfo,
        ChronoVMProcess,
        ChronoVMBackend,
    ) = build_verifiers_backend(_vf_base, _vf_custom, _vf_config, _vf_errors)
