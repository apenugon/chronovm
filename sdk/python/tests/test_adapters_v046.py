"""Offline unit tests for ChronoVM v0.4.6 adapters (OpenAI Agents SDK & Google ADK).

Zero third-party dependencies (stdlib ``unittest`` + ``unittest.mock``), ``mypy --strict`` clean.
"""

from __future__ import annotations

import asyncio
import base64
import io
import json
import unittest
import urllib.error
from typing import Any
from unittest.mock import patch

from chronovm.adapters.google_adk import ChronoVMEnvironment
from chronovm.adapters.inspect_ai_plugin import build_inspect_sandbox_class
from chronovm.adapters.openai_agents_sandbox import (
    ChronoVMSandboxClient,
    ChronoVMSandboxClientOptions,
    ChronoVMSandboxSessionState,
)


class _FakeHTTPResponse:
    def __init__(self, payload: dict[str, Any], status: int = 200) -> None:
        self._body = json.dumps(payload).encode("utf-8")
        self.status = status

    def read(self) -> bytes:
        return self._body

    def __enter__(self) -> _FakeHTTPResponse:
        return self

    def __exit__(self, *args: object) -> None:
        return None


class TestOpenAIAgentsSandboxAdapter(unittest.TestCase):
    def test_options_roundtrip_and_unknown_key_rejection(self) -> None:
        opts = ChronoVMSandboxClientOptions(vcpus=8, memory_mb=4096, working_dir="/workspace")
        d = opts.to_dict()
        self.assertEqual(d["vcpus"], 8)
        self.assertEqual(d["memory_mb"], 4096)
        restored = ChronoVMSandboxClientOptions.from_dict(d)
        self.assertEqual(restored, opts)
        with self.assertRaises(ValueError):
            ChronoVMSandboxClientOptions.from_dict({"vcpus": 4, "unexpected_key": True})

    def test_state_is_credential_free(self) -> None:
        state = ChronoVMSandboxSessionState(
            vm_id="sbx-1234",
            ckpt_id="ckpt-5678",
            working_dir="/workspace",
        )
        serialized = state.to_json()
        self.assertNotIn("api_key", serialized)
        self.assertNotIn("Authorization", serialized)
        restored = ChronoVMSandboxSessionState.from_json(serialized)
        self.assertEqual(restored.vm_id, "sbx-1234")
        self.assertEqual(restored.ckpt_id, "ckpt-5678")

    def test_create_write_read_traversal_guard_and_idempotent_404_delete(self) -> None:
        calls: list[tuple[str, str]] = []
        stored_b64 = base64.b64encode(b"hello-chronovm").decode("ascii")

        def fake_urlopen(req: Any, timeout: float = 30.0, context: Any = None) -> _FakeHTTPResponse:
            method = str(req.get_method())
            url = str(req.full_url)
            calls.append((method, url))
            if method == "POST" and url.endswith("/edge/v1/sandboxes"):
                return _FakeHTTPResponse({"vm_id": "sbx-test1"})
            if method == "POST" and url.endswith("/edge/v1/sandboxes/sbx-test1/exec"):
                body = json.loads(req.data.decode("utf-8"))
                cmd = str(body.get("cmd", ""))
                if "base64 -d" in cmd:
                    return _FakeHTTPResponse({"daemon": {"exit_code": 0, "clean_stdout": "", "stderr": ""}})
                return _FakeHTTPResponse({"daemon": {"exit_code": 0, "clean_stdout": stored_b64, "stderr": ""}})
            if method == "DELETE" and url.endswith("/edge/v1/sandboxes/sbx-test1"):
                raise urllib.error.HTTPError(
                    url=url,
                    code=404,
                    msg="Not Found",
                    hdrs=None,  # type: ignore[arg-type]
                    fp=io.BytesIO(b'{"error":"not_found"}'),
                )
            raise AssertionError(f"Unexpected request: {method} {url}")

        with patch("urllib.request.urlopen", side_effect=fake_urlopen):
            client = ChronoVMSandboxClient(base_url="https://chronovm.com", api_key="cvm_test_key")
            session = client.create(ChronoVMSandboxClientOptions(vcpus=4, memory_mb=2048))
            session.write("nested/probe.txt", "hello-chronovm")
            self.assertEqual(session.read("nested/probe.txt"), "hello-chronovm")

            # Strict path traversal guards (including sibling prefix /workspace_evil)
            with self.assertRaises(ValueError):
                session.read("../etc/passwd")
            with self.assertRaises(ValueError):
                session.write("/workspace_evil/pwn.txt", "nope")
            with self.assertRaises(ValueError):
                session.read("/etc/shadow")

            # Idempotent delete on HTTP 404 must not raise
            client.delete(session)

        self.assertTrue(any(m == "DELETE" for m, _ in calls))


class TestGoogleADKEnvironmentAdapter(unittest.TestCase):
    def test_async_lifecycle_io_checkpoint_fork_and_traversal_guard(self) -> None:
        stored_b64 = base64.b64encode(b"adk-payload-12345").decode("ascii")
        fork_count = 0

        def fake_urlopen(req: Any, timeout: float = 30.0, context: Any = None) -> _FakeHTTPResponse:
            nonlocal fork_count
            method = str(req.get_method())
            url = str(req.full_url)
            if method == "POST" and url.endswith("/edge/v1/sandboxes"):
                body = json.loads(req.data.decode("utf-8"))
                if "template" in body:
                    fork_count += 1
                    return _FakeHTTPResponse({"vm_id": f"sbx-fork-{fork_count}"})
                return _FakeHTTPResponse({"vm_id": "sbx-root"})
            if method == "POST" and url.endswith("/checkpoint"):
                return _FakeHTTPResponse({"ckpt_id": "ckpt-root-1"})
            if method == "POST" and url.endswith("/exec"):
                body = json.loads(req.data.decode("utf-8"))
                cmd = str(body.get("cmd", ""))
                if "base64 -d" in cmd:
                    return _FakeHTTPResponse({"daemon": {"exit_code": 0, "clean_stdout": "", "stderr": ""}})
                if "base64" in cmd:
                    return _FakeHTTPResponse({"daemon": {"exit_code": 0, "clean_stdout": stored_b64, "stderr": ""}})
                return _FakeHTTPResponse({"daemon": {"exit_code": 0, "clean_stdout": "ADK_OK\n", "stderr": ""}})
            if method == "DELETE" or url.endswith("/stop"):
                return _FakeHTTPResponse({"ok": True})
            raise AssertionError(f"Unexpected request: {method} {url}")

        async def run_flow() -> None:
            with patch("urllib.request.urlopen", side_effect=fake_urlopen):
                async with ChronoVMEnvironment(
                    base_url="https://chronovm.com",
                    api_key="cvm_test_key",
                    vcpus=4,
                    memory_mb=2048,
                ) as env:
                    self.assertEqual(env.vm_id, "sbx-root")
                    res = await env.execute("echo ADK_OK")
                    self.assertTrue(res.success)
                    self.assertEqual(res.stdout.strip(), "ADK_OK")

                    await env.write_file("out.txt", "adk-payload-12345")
                    self.assertEqual(await env.read_file("out.txt"), b"adk-payload-12345")
                    chunks = [c async for c in env.read_file_stream("out.txt", chunk_size=5)]
                    self.assertEqual(b"".join(chunks), b"adk-payload-12345")

                    with self.assertRaises(ValueError):
                        await env.read_file("/workspace_evil/secret")
                    with self.assertRaises(ValueError):
                        await env.write_file("../../etc/passwd", "x")

                    ckpt_id = await env.checkpoint()
                    self.assertTrue(ckpt_id.startswith("adk-sbx-root-"))
                    child = await env.fork(ckpt_id)
                    self.assertEqual(child.vm_id, "sbx-fork-1")
                    await child.close()

        asyncio.run(run_flow())


class TestInspectAIEntryPointPlugin(unittest.TestCase):
    def test_entry_point_registration_and_async_lifecycle(self) -> None:
        registered: dict[str, Any] = {}

        class _FakeBase:
            pass

        class _FakeExecResult:
            def __init__(self, success: bool, returncode: int, stdout: str, stderr: str) -> None:
                self.success = success
                self.returncode = returncode
                self.stdout = stdout
                self.stderr = stderr

        def _fake_sandboxenv(*, name: str) -> Any:
            def decorator(cls: Any) -> Any:
                registered[name] = cls
                return cls

            return decorator

        class _FakeInspectUtil:
            SandboxEnvironment = _FakeBase
            ExecResult = _FakeExecResult
            sandboxenv = staticmethod(_fake_sandboxenv)

        sandbox_cls = build_inspect_sandbox_class(_FakeInspectUtil)
        self.assertIs(registered.get("chronovm"), sandbox_cls)

        stored_b64 = base64.b64encode(b"inspect-eval-bytes").decode("ascii")

        def fake_urlopen(req: Any, timeout: float = 30.0, context: Any = None) -> _FakeHTTPResponse:
            method = str(req.get_method())
            url = str(req.full_url)
            if method == "POST" and url.endswith("/edge/v1/sandboxes"):
                return _FakeHTTPResponse({"vm_id": "sbx-inspect-1"})
            if method == "POST" and url.endswith("/exec"):
                body = json.loads(req.data.decode("utf-8"))
                cmd = str(body.get("cmd", ""))
                if "base64 <" in cmd:
                    return _FakeHTTPResponse({"daemon": {"exit_code": 0, "clean_stdout": stored_b64, "stderr": ""}})
                return _FakeHTTPResponse({"daemon": {"exit_code": 0, "clean_stdout": "EVAL_OK\n", "stderr": ""}})
            if method == "DELETE" or url.endswith("/stop"):
                return _FakeHTTPResponse({"ok": True})
            raise AssertionError(f"Unexpected request: {method} {url}")

        async def run_eval() -> None:
            with patch.dict("os.environ", {"CHRONOVM_API_KEY": "cvm_test_key"}), patch(
                "urllib.request.urlopen", side_effect=fake_urlopen
            ):
                envs = await sandbox_cls.sample_init("bench-task", None, {"chronovm_cpus": "4"})
                sb = envs["default"]
                self.assertEqual(sb.vm_id, "sbx-inspect-1")
                res = await sb.exec(["echo", "EVAL_OK"], cwd="/workspace", env={"FOO": "bar"}, input="hi")
                self.assertTrue(res.success)
                self.assertEqual(res.stdout.strip(), "EVAL_OK")
                await sb.write_file("/workspace/test.bin", b"inspect-eval-bytes")
                self.assertEqual(await sb.read_file("/workspace/test.bin", text=True), "inspect-eval-bytes")
                self.assertEqual(await sb.read_file("/workspace/test.bin", text=False), b"inspect-eval-bytes")
                await sandbox_cls.sample_cleanup("bench-task", None, envs, False)

        asyncio.run(run_eval())


class TestPrimeVerifiersBackend(unittest.TestCase):
    """Tests Prime Intellect verifiers v1 CustomRuntimeConfig + CoW Snapshot lifecycle."""

    def test_verifiers_backend_lifecycle_and_cow_snapshot_fork(self) -> None:
        from dataclasses import dataclass
        from types import SimpleNamespace
        from chronovm.adapters.prime_verifiers import build_verifiers_backend

        class _FakeCustomConfig:
            def __init__(self, **kwargs: Any) -> None:
                for k, v in kwargs.items():
                    setattr(self, k, v)
                for cls_attr in dir(type(self)):
                    if not cls_attr.startswith("_") and not hasattr(self, cls_attr):
                        val = getattr(type(self), cls_attr)
                        if not callable(val):
                            setattr(self, cls_attr, val)

            def model_copy(self, *, update: dict[str, Any]) -> Any:
                merged = dict(self.__dict__)
                merged.update(update)
                return type(self)(**merged)

        class _FakeCustomInfo:
            def __init__(self, **kwargs: Any) -> None:
                for k, v in kwargs.items():
                    setattr(self, k, v)

        @dataclass
        class _FakeProgramResult:
            exit_code: int
            stdout: str
            stderr: str

        @dataclass
        class _FakeSnapshot:
            id: str

        class _FakeRuntimeProcess:
            pass

        class _FakeRuntimeBackend:
            def __init__(self, name: str | None = None) -> None:
                self.name = name or "vf-test"
                self.stray_snapshots: list[Any] = []
                self._background: list[Any] = []

        class _FakeSandboxError(RuntimeError):
            pass

        base_mod = SimpleNamespace(
            RuntimeBackend=_FakeRuntimeBackend,
            RuntimeProcess=_FakeRuntimeProcess,
            ProgramResult=_FakeProgramResult,
            Snapshot=_FakeSnapshot,
        )
        custom_mod = SimpleNamespace(CustomRuntimeInfo=_FakeCustomInfo)
        config_mod = SimpleNamespace(CustomRuntimeConfig=_FakeCustomConfig)
        errors_mod = SimpleNamespace(SandboxError=_FakeSandboxError)

        ConfigCls, _InfoCls, _ProcCls, BackendCls = build_verifiers_backend(
            base_mod, custom_mod, config_mod, errors_mod
        )
        self.assertTrue(BackendCls.SUPPORTS_MEMORY_SNAPSHOTS)
        self.assertTrue(BackendCls.SUPPORTS_TASK_IMAGES)
        self.assertTrue(BackendCls.SUPPORTS_STOP_CONFIRMATION)

        calls: list[tuple[str, str, dict[str, Any]]] = []
        created_seq = ["vm-parent-1", "vm-fork-2"]

        def fake_urlopen(req: Any, timeout: int = 30, context: Any = None) -> _FakeHTTPResponse:
            method = req.get_method()
            url = req.full_url
            body = json.loads(req.data.decode("utf-8")) if req.data else {}
            calls.append((method, url, body))
            if method == "POST" and url.endswith("/edge/v1/sandboxes"):
                return _FakeHTTPResponse({"vm_id": created_seq.pop(0)})
            if method == "POST" and url.endswith("/checkpoint"):
                return _FakeHTTPResponse({"ok": True, "ckpt_id": body["ckpt_id"]})
            if method == "POST" and url.endswith("/exec"):
                return _FakeHTTPResponse({"daemon": {"exit_code": 0, "clean_stdout": "VERIFIERS_OK\n", "stderr": ""}})
            if method == "DELETE":
                return _FakeHTTPResponse({"ok": True})
            if method == "GET" and "/edge/v1/sandboxes/" in url:
                return _FakeHTTPResponse({"state": "stopped"})
            raise AssertionError(f"Unexpected request: {method} {url}")

        async def run_flow() -> None:
            rt = SimpleNamespace(env={"ROLE": "rlvr"}, workdir="/workspace", user=None)
            with patch.dict("os.environ", {"CHRONOVM_API_KEY": "cvm_test_key"}), patch(
                "urllib.request.urlopen", side_effect=fake_urlopen
            ):
                cfg = ConfigCls(region="us-east-1", vcpus=4, memory_mb=4096)
                parent = BackendCls(cfg)
                await parent.start()
                self.assertEqual(parent.vm_id, "vm-parent-1")
                res = await parent.run(rt, ["echo", "VERIFIERS_OK"], {"STEP": "1"})
                self.assertEqual(res.exit_code, 0)
                self.assertEqual(res.stdout.strip(), "VERIFIERS_OK")

                await parent.write(rt, "/workspace/rollout.txt", b"seed-state")
                taken_ids: list[str] = []
                snap = await parent.snapshot(taken=lambda s: taken_ids.append(s.id))
                self.assertEqual(taken_ids, [snap.id])
                await parent.wait_snapshot(snap)
                await BackendCls.wait_restorable(snap)

                fork_cfg = BackendCls.restore_config(cfg, snap)
                self.assertEqual(fork_cfg.snapshot_id, snap.id)
                child = BackendCls(fork_cfg)
                await child.start()
                self.assertEqual(child.vm_id, "vm-fork-2")
                fork_create = [b for m, u, b in calls if m == "POST" and u.endswith("/edge/v1/sandboxes")][1]
                self.assertEqual(fork_create["template"], snap.id)

                proc = await child.exec(rt, ["echo", "VERIFIERS_OK"], {})
                chunks = [c async for c in proc.stdout]
                self.assertEqual(b"".join(chunks).strip(), b"VERIFIERS_OK")
                self.assertEqual(await proc.wait(), 0)

                child.cleanup()
                await child.verify_stopped()
                parent.cleanup()

        asyncio.run(run_flow())


if __name__ == "__main__":
    unittest.main()
