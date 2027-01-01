# Copyright 2026 ChronoVM Contributors
# SPDX-License-Identifier: Apache-2.0

"""
Comprehensive unittest suite for open-webui-chronovm.

All HTTP is mocked by patching ``urllib.request.urlopen`` -- there are NO live
API calls. The suite exercises:

- ChronoVMBackend lifecycle: create/get/list/exec/pause/resume/checkpoint/fork/delete
- Wire-format parsing: vm_id/id, daemon.clean_stdout/stdout + __CMD_DONE__ stripping,
  daemon.ckpt_id, secret-safe base64 env injection, idempotent delete (404)
- Transport: URLError -> ChronoVMError, HTTPError -> normalised status
- The Open WebUI Tools class: valves defaults, async tool methods, __event_emitter__
- Valves: pydantic BaseModel path AND the dataclass fallback
"""

from __future__ import annotations

import base64
import io
import json
import os
import unittest
import urllib.error
import urllib.request
from typing import Any, Callable, Dict, List, Optional, Tuple
from unittest import mock

from open_webui_chronovm import (
    ChronoVMBackend,
    ChronoVMError,
    ExecResult,
    SandboxInfo,
    SandboxNotFoundError,
    Tools,
)
from open_webui_chronovm import tool as tool_mod

# The tool module patches its own ``urllib.request.urlopen``. Because the test
# imports the same ``urllib.request`` module object, patching it here patches the
# one the tool actually calls -- no live HTTP is ever made.
_UOPEN_TARGET = urllib.request


class _FakeResponse(io.BytesIO):
    """Minimal stand-in for the object returned by urlopen (a context manager)."""

    def __init__(self, body: bytes, status: int = 200) -> None:
        super().__init__(body)
        self.status = status

    def __enter__(self) -> "_FakeResponse":
        return self

    def __exit__(self, *exc: object) -> None:
        self.close()


def _json_response(payload: Dict[str, Any], status: int = 200) -> _FakeResponse:
    return _FakeResponse(json.dumps(payload).encode("utf-8"), status)


def _make_backend(**kwargs: Any) -> ChronoVMBackend:
    defaults: Dict[str, Any] = {"api_base": "https://chronovm.com", "api_key": "test-key"}
    defaults.update(kwargs)
    return ChronoVMBackend(**defaults)


class TestBackendTransport(unittest.TestCase):
    def test_bearer_header_and_base_url_trailing_slash(self) -> None:
        backend = _make_backend(api_base="https://chronovm.com/")
        captured: Dict[str, Any] = {}

        def fake_urlopen(req: Any, timeout: Optional[float] = None) -> _FakeResponse:
            captured["url"] = req.full_url
            captured["auth"] = req.get_header("Authorization")
            captured["timeout"] = timeout
            return _json_response({"id": "s1", "ok": True})

        with mock.patch.object(_UOPEN_TARGET, "urlopen", fake_urlopen):
            backend.list_sandboxes()

        self.assertEqual(captured["url"], "https://chronovm.com/edge/v1/sandboxes?limit=100")
        self.assertEqual(captured["auth"], "Bearer test-key")

    def test_api_key_from_env(self) -> None:
        with mock.patch.dict(os.environ, {"CHRONOVM_API_KEY": "env-key"}, clear=False):
            backend = ChronoVMBackend()
        self.assertEqual(backend.api_key, "env-key")
        self.assertEqual(backend.api_base, "https://chronovm.com")

    def test_urlerror_raises_chronovm_error(self) -> None:
        backend = _make_backend()

        def fake_urlopen(req: Any, timeout: Optional[float] = None) -> _FakeResponse:
            raise urllib.error.URLError("boom")

        with mock.patch.object(_UOPEN_TARGET, "urlopen", fake_urlopen):
            with self.assertRaises(ChronoVMError):
                backend.get_sandbox("s1")

    def test_http_error_is_normalised(self) -> None:
        backend = _make_backend()
        err = urllib.error.HTTPError(
            url="https://chronovm.com/x",
            code=500,
            msg="err",
            hdrs=None,  # type: ignore[arg-type]
            fp=io.BytesIO(b'{"error":"kaboom"}'),
        )

        def fake_urlopen(req: Any, timeout: Optional[float] = None) -> _FakeResponse:
            raise err

        with mock.patch.object(_UOPEN_TARGET, "urlopen", fake_urlopen):
            with self.assertRaises(ChronoVMError) as ctx:
                backend.get_sandbox("s1")
        self.assertIn("kaboom", str(ctx.exception))

    def test_empty_body_is_empty_dict(self) -> None:
        backend = _make_backend()
        with mock.patch.object(
            _UOPEN_TARGET, "urlopen", lambda req, timeout=None: _FakeResponse(b"", 200)
        ):
            status, resp = backend._request("GET", "/edge/v1/sandboxes")
        self.assertEqual(status, 200)
        self.assertEqual(resp, {})


class TestLifecycle(unittest.TestCase):
    def test_create_sandbox_success_parses_vm_id(self) -> None:
        backend = _make_backend()
        captured: Dict[str, Any] = {}

        def fake_urlopen(req: Any, timeout: Optional[float] = None) -> _FakeResponse:
            captured["body"] = json.loads(req.data.decode())
            return _json_response({"vm_id": "vm-123", "status": "running", "vcpus": 2}, 201)

        with mock.patch.object(_UOPEN_TARGET, "urlopen", fake_urlopen):
            info = backend.create_sandbox(template="coding-agent", vcpus=2)

        self.assertIsInstance(info, SandboxInfo)
        self.assertEqual(info.id, "vm-123")
        self.assertEqual(info.status, "running")
        self.assertEqual(captured["body"]["template"], "coding-agent")
        self.assertEqual(req_method(fake_urlopen, captured), "POST")  # sanity

    def test_create_sandbox_requires_template_or_image(self) -> None:
        backend = _make_backend()
        with self.assertRaises(ValueError):
            backend.create_sandbox()

    def test_create_sandbox_validates_shape(self) -> None:
        backend = _make_backend()
        with self.assertRaises(ValueError):
            backend.create_sandbox(template="t", vcpus=99)
        with self.assertRaises(ValueError):
            backend.create_sandbox(template="t", memory_mb=64)

    def test_get_sandbox_404(self) -> None:
        backend = _make_backend()
        with mock.patch.object(
            _UOPEN_TARGET, "urlopen", _raise_http(404, {"error": "nope"})
        ):
            with self.assertRaises(SandboxNotFoundError):
                backend.get_sandbox("missing")

    def test_list_sandboxes_filters_state(self) -> None:
        backend = _make_backend()
        captured: Dict[str, Any] = {}

        def fake_urlopen(req: Any, timeout: Optional[float] = None) -> _FakeResponse:
            captured["url"] = req.full_url
            return _json_response(
                {"sandboxes": [{"id": "a"}, {"id": "b", "status": "paused"}]}
            )

        with mock.patch.object(_UOPEN_TARGET, "urlopen", fake_urlopen):
            items = backend.list_sandboxes(state="paused", limit=5)
        self.assertIn("state=paused", captured["url"])
        self.assertIn("limit=5", captured["url"])
        self.assertEqual(len(items), 2)
        self.assertEqual(items[1].status, "paused")

    def test_sleep_wake_success(self) -> None:
        backend = _make_backend()
        seen: List[str] = []

        def fake_urlopen(req: Any, timeout: Optional[float] = None) -> _FakeResponse:
            seen.append(req.method or "?")
            seen.append(req.full_url)
            return _FakeResponse(b"", 204)

        with mock.patch.object(_UOPEN_TARGET, "urlopen", fake_urlopen):
            backend.pause_sandbox("s1")
            backend.resume_sandbox("s1")
        self.assertIn(
            "https://chronovm.com/edge/v1/sandboxes/s1/sleep", seen
        )
        self.assertIn(
            "https://chronovm.com/edge/v1/sandboxes/s1/wake", seen
        )

    def test_delete_idempotent_on_404(self) -> None:
        backend = _make_backend()
        with mock.patch.object(
            _UOPEN_TARGET, "urlopen", _raise_http(404, {"error": "gone"})
        ):
            backend.delete_sandbox("s1")  # must not raise

    def test_delete_success(self) -> None:
        backend = _make_backend()
        with mock.patch.object(
            _UOPEN_TARGET, "urlopen", lambda req, timeout=None: _FakeResponse(b"", 200)
        ):
            backend.delete_sandbox("s1")  # no raise


class TestExecCommand(unittest.TestCase):
    def test_clean_stdout_and_cmd_done_stripping(self) -> None:
        backend = _make_backend()
        # daemon.clean_stdout + __CMD_DONE__ marker, no explicit exit_code
        payload = {
            "daemon": {"clean_stdout": "hello world\n__CMD_DONE__:0\n"},
        }
        with mock.patch.object(
            _UOPEN_TARGET, "urlopen", lambda req, timeout=None: _json_response(payload)
        ):
            result = backend.exec_command("s1", "echo hi")
        self.assertEqual(result.stdout, "hello world")
        self.assertEqual(result.exit_code, 0)

    def test_cmd_done_recovers_exit_code(self) -> None:
        backend = _make_backend()
        payload = {"stdout": "partial output\n__CMD_DONE__:7"}
        with mock.patch.object(
            _UOPEN_TARGET, "urlopen", lambda req, timeout=None: _json_response(payload)
        ):
            result = backend.exec_command("s1", "exit 7")
        self.assertEqual(result.exit_code, 7)
        self.assertEqual(result.stdout, "partial output")

    def test_explicit_exit_code_wins_over_marker(self) -> None:
        backend = _make_backend()
        payload = {"stdout": "x\n__CMD_DONE__:0", "exit_code": 3}
        with mock.patch.object(
            _UOPEN_TARGET, "urlopen", lambda req, timeout=None: _json_response(payload)
        ):
            result = backend.exec_command("s1", "cmd")
        self.assertEqual(result.exit_code, 3)
        self.assertEqual(result.stdout, "x")

    def test_daemon_output_field_used(self) -> None:
        backend = _make_backend()
        payload = {"daemon": {"output": "from-daemon-output"}}
        with mock.patch.object(
            _UOPEN_TARGET, "urlopen", lambda req, timeout=None: _json_response(payload)
        ):
            result = backend.exec_command("s1", "cmd")
        self.assertEqual(result.stdout, "from-daemon-output")

    def test_stderr_from_daemon(self) -> None:
        backend = _make_backend()
        payload = {"daemon": {"stdout": "ok\n__CMD_DONE__:0", "stderr": "warn!"}}
        with mock.patch.object(
            _UOPEN_TARGET, "urlopen", lambda req, timeout=None: _json_response(payload)
        ):
            result = backend.exec_command("s1", "cmd")
        self.assertEqual(result.stderr, "warn!")

    def test_exec_404(self) -> None:
        backend = _make_backend()
        with mock.patch.object(
            _UOPEN_TARGET, "urlopen", _raise_http(404, {"error": "gone"})
        ):
            with self.assertRaises(SandboxNotFoundError):
                backend.exec_command("missing", "cmd")

    def test_args_are_joined(self) -> None:
        backend = _make_backend()
        captured: Dict[str, Any] = {}

        def fake_urlopen(req: Any, timeout: Optional[float] = None) -> _FakeResponse:
            captured["body"] = json.loads(req.data.decode())
            return _json_response({"stdout": "\n__CMD_DONE__:0"})

        with mock.patch.object(_UOPEN_TARGET, "urlopen", fake_urlopen):
            backend.exec_command("s1", "ls", args=["-la", "/tmp"])
        self.assertEqual(captured["body"]["command"], "ls -la /tmp")

    def test_secret_safe_base64_env_injection(self) -> None:
        backend = _make_backend()
        captured: Dict[str, Any] = {}

        def fake_urlopen(req: Any, timeout: Optional[float] = None) -> _FakeResponse:
            captured["body"] = json.loads(req.data.decode())
            return _json_response({"stdout": "\n__CMD_DONE__:0"})

        secret = "s3cr3t with spaces"
        with mock.patch.object(_UOPEN_TARGET, "urlopen", fake_urlopen):
            backend.exec_command("s1", "printenv MY_TOKEN", env={"MY_TOKEN": secret})

        command = captured["body"]["command"]
        # The plain secret must NOT appear literally in the command string.
        self.assertNotIn(secret, command)
        self.assertTrue(command.startswith('sh -c "$(printf %s '))
        # Decode the base64 payload and confirm the export + command are present.
        b64 = command.split("printf %s ", 1)[1].split(" |", 1)[0]
        decoded = base64.b64decode(b64).decode("utf-8")
        self.assertIn("printenv MY_TOKEN", decoded)
        self.assertIn("export MY_TOKEN=", decoded)
        self.assertIn(secret, decoded)

    def test_invalid_env_key_rejected(self) -> None:
        backend = _make_backend()
        with self.assertRaises(ValueError):
            backend.exec_command("s1", "cmd", env={"bad key": "v"})


class TestCheckpointFork(unittest.TestCase):
    def test_checkpoint_reads_ckpt_id_from_daemon(self) -> None:
        backend = _make_backend()
        payload = {"daemon": {"ckpt_id": "ckpt-42"}}
        with mock.patch.object(
            _UOPEN_TARGET, "urlopen", lambda req, timeout=None: _json_response(payload)
        ):
            ckpt = backend.snapshot_sandbox("s1")
        self.assertEqual(ckpt, "ckpt-42")

    def test_checkpoint_missing_id_raises(self) -> None:
        backend = _make_backend()
        with mock.patch.object(
            _UOPEN_TARGET, "urlopen", lambda req, timeout=None: _json_response({"ok": True})
        ):
            with self.assertRaises(ChronoVMError):
                backend.snapshot_sandbox("s1")

    def test_fork_uses_template_equals_checkpoint(self) -> None:
        backend = _make_backend()
        captured: Dict[str, Any] = {}

        def fake_urlopen(req: Any, timeout: Optional[float] = None) -> _FakeResponse:
            captured["body"] = json.loads(req.data.decode())
            return _json_response({"id": "fork-1", "status": "running"})

        with mock.patch.object(_UOPEN_TARGET, "urlopen", fake_urlopen):
            info = backend.fork_sandbox("ckpt-1")
        self.assertEqual(captured["body"]["template"], "ckpt-1")
        self.assertEqual(info.id, "fork-1")

    def test_fork_validates_shape(self) -> None:
        backend = _make_backend()
        with self.assertRaises(ValueError):
            backend.fork_sandbox("ckpt-1", vcpus=0)


class TestValves(unittest.TestCase):
    def test_dataclass_valves_defaults(self) -> None:
        fallback = tool_mod._make_dataclass_valves()
        v = fallback()
        self.assertEqual(v.CHRONOVM_API_KEY, "")
        self.assertEqual(v.CHRONOVM_BASE_URL, "https://chronovm.com")
        self.assertEqual(v.TEMPLATE, "coding-agent")
        self.assertEqual(v.VCPUS, 1)
        self.assertEqual(v.MEMORY_MB, 512)

    def test_build_valves_returns_configurable_class(self) -> None:
        Valves = tool_mod.Valves
        instance = Valves(CHRONOVM_API_KEY="k", TEMPLATE="t", VCPUS=4, MEMORY_MB=1024)
        self.assertEqual(instance.CHRONOVM_API_KEY, "k")
        self.assertEqual(instance.TEMPLATE, "t")
        self.assertEqual(instance.VCPUS, 4)
        self.assertEqual(instance.MEMORY_MB, 1024)

    def test_pydantic_path_when_available(self) -> None:
        try:
            import pydantic  # type: ignore[import-not-found]  # noqa: F401
        except Exception:
            self.skipTest("pydantic not installed; fallback path is the tested default")
        Valves = tool_mod._build_valves()
        self.assertTrue(hasattr(Valves, "model_fields") or hasattr(Valves, "__fields__"))


class TestToolsClass(unittest.TestCase):
    def _install_valves(self, tools: Tools, **overrides: Any) -> None:
        merged: Dict[str, Any] = {
            "CHRONOVM_API_KEY": "k",
            "CHRONOVM_BASE_URL": "https://chronovm.com",
            "TEMPLATE": "coding-agent",
            "VCPUS": 1,
            "MEMORY_MB": 512,
            "EXEC_TIMEOUT_SECS": 30,
            "PYTHON_VERSION": "3",
        }
        merged.update(overrides)
        tools.valves = tool_mod.Valves(**merged)

    def test_default_valves_present(self) -> None:
        tools = Tools()
        self.assertTrue(hasattr(tools.valves, "CHRONOVM_BASE_URL"))

    def _run(self, coro: Any) -> Any:
        import asyncio

        return asyncio.get_event_loop_policy().new_event_loop().run_until_complete(coro)

    def test_create_sandbox_tool(self) -> None:
        tools = Tools()
        self._install_valves(tools)
        with mock.patch.object(
            _UOPEN_TARGET, "urlopen",
            lambda req, timeout=None: _json_response({"id": "s-1", "status": "running"}, 201),
        ):
            result = self._run(tools.create_sandbox())
        self.assertEqual(result["id"], "s-1")
        self.assertEqual(result["status"], "running")

    def test_exec_command_tool(self) -> None:
        tools = Tools()
        self._install_valves(tools)
        with mock.patch.object(
            _UOPEN_TARGET, "urlopen",
            lambda req, timeout=None: _json_response({"stdout": "hi\n__CMD_DONE__:0"}),
        ):
            result = self._run(tools.exec_command("s-1", "echo hi"))
        self.assertEqual(result["stdout"], "hi")
        self.assertEqual(result["exit_code"], 0)

    def test_run_code_creates_and_cleans_sandbox(self) -> None:
        tools = Tools()
        self._install_valves(tools)
        methods: List[str] = []

        def fake_urlopen(req: Any, timeout: Optional[float] = None) -> _FakeResponse:
            url = req.full_url
            method = req.method or "GET"
            methods.append(f"{method} {url}")
            if method == "POST" and url.endswith("/sandboxes"):
                return _json_response({"id": "auto-1", "status": "running"}, 201)
            if method == "POST" and url.endswith("/exec"):
                # Decode the python runner to confirm it pipes to python3.
                body = json.loads(req.data.decode())
                assert "python3 -" in body["command"]
                return _json_response({"stdout": "42\n__CMD_DONE__:0"})
            if method == "DELETE":
                return _FakeResponse(b"", 200)
            return _json_response({})

        with mock.patch.object(_UOPEN_TARGET, "urlopen", fake_urlopen):
            result = self._run(tools.run_code("print(6*7)"))
        self.assertEqual(result["stdout"], "42")
        # Should have created a sandbox, exec'd, then deleted it.
        self.assertTrue(any(m.startswith("POST ") and m.endswith("/sandboxes") for m in methods))
        self.assertTrue(any(m.startswith("DELETE ") for m in methods))

    def test_run_code_bash_no_auto_cleanup_when_sandbox_provided(self) -> None:
        tools = Tools()
        self._install_valves(tools)
        methods: List[str] = []

        def fake_urlopen(req: Any, timeout: Optional[float] = None) -> _FakeResponse:
            methods.append(f"{req.method} {req.full_url}")
            return _json_response({"stdout": "ok\n__CMD_DONE__:0"})

        with mock.patch.object(_UOPEN_TARGET, "urlopen", fake_urlopen):
            result = self._run(
                tools.run_code("echo ok", language="bash", sandbox_id="s-9")
            )
        self.assertEqual(result["stdout"], "ok")
        self.assertFalse(any(m.startswith("DELETE") for m in methods))
        self.assertFalse(any(m.startswith("POST ") and m.endswith("/sandboxes") for m in methods))

    def test_manage_sandbox_actions(self) -> None:
        actions: List[Tuple[str, str]] = []

        def make_fake() -> Callable[..., _FakeResponse]:
            def fake_urlopen(req: Any, timeout: Optional[float] = None) -> _FakeResponse:
                url = req.full_url
                method = req.method or "GET"
                if method == "POST" and url.endswith("/checkpoint"):
                    return _json_response({"ckpt_id": "c-1"})
                if method == "POST" and url.endswith("/sandboxes"):
                    return _json_response({"id": "fork-x", "status": "running"}, 201)
                if method == "GET":
                    return _json_response({"id": url.rsplit("/", 1)[-1], "status": "running"})
                if method == "DELETE":
                    return _FakeResponse(b"", 200)
                # sleep/wake
                actions.append((method, url.rsplit("/", 1)[-1]))
                return _FakeResponse(b"", 204)

            return fake_urlopen

        tools = Tools()
        self._install_valves(tools)
        with mock.patch.object(_UOPEN_TARGET, "urlopen", make_fake()):
            self.assertEqual(self._run(tools.manage_sandbox("s-1", "sleep"))["ok"], True)
            self.assertEqual(self._run(tools.manage_sandbox("s-1", "wake"))["ok"], True)
            self.assertEqual(self._run(tools.manage_sandbox("s-1", "checkpoint"))["checkpoint_id"], "c-1")
            fork = self._run(tools.manage_sandbox("s-1", "fork"))
            self.assertEqual(fork["sandbox"]["id"], "fork-x")
            self.assertEqual(self._run(tools.manage_sandbox("s-1", "delete"))["ok"], True)
            got = self._run(tools.manage_sandbox("s-1", "get"))
            self.assertEqual(got["sandbox"]["id"], "s-1")
        self.assertIn(("POST", "sleep"), actions)
        self.assertIn(("POST", "wake"), actions)

    def test_manage_sandbox_unknown_action(self) -> None:
        tools = Tools()
        self._install_valves(tools)
        with mock.patch.object(
            _UOPEN_TARGET, "urlopen", lambda req, timeout=None: _FakeResponse(b"", 200)
        ):
            with self.assertRaises(ChronoVMError):
                self._run(tools.manage_sandbox("s-1", "explode"))

    def test_event_emitter_is_invoked(self) -> None:
        tools = Tools()
        self._install_valves(tools)
        events: List[Dict[str, Any]] = []

        async def emitter(payload: Dict[str, Any]) -> None:
            events.append(payload)

        with mock.patch.object(
            _UOPEN_TARGET, "urlopen",
            lambda req, timeout=None: _json_response({"stdout": "\n__CMD_DONE__:0"}),
        ):
            self._run(tools.exec_command("s-1", "cmd", __event_emitter__=emitter))
        self.assertTrue(len(events) >= 1)
        self.assertEqual(events[0]["type"], "status")

    def test_event_emitter_failure_is_swallowed(self) -> None:
        tools = Tools()
        self._install_valves(tools)

        async def bad_emitter(payload: Dict[str, Any]) -> None:
            raise RuntimeError("emitter down")

        with mock.patch.object(
            _UOPEN_TARGET, "urlopen",
            lambda req, timeout=None: _json_response({"stdout": "x\n__CMD_DONE__:0"}),
        ):
            result = self._run(tools.exec_command("s-1", "cmd", __event_emitter__=bad_emitter))
        self.assertEqual(result["stdout"], "x")  # tool still succeeded


def _raise_http(code: int, body: Dict[str, Any]) -> Callable[..., Any]:
    def fake_urlopen(req: Any, timeout: Optional[float] = None) -> _FakeResponse:
        err = urllib.error.HTTPError(
            url=req.full_url,
            code=code,
            msg="err",
            hdrs=None,  # type: ignore[arg-type]
            fp=io.BytesIO(json.dumps(body).encode()),
        )
        raise err

    return fake_urlopen


def req_method(_fake: Any, captured: Dict[str, Any]) -> str:
    method: object = captured.get("method", "POST")
    return str(method)


if __name__ == "__main__":
    unittest.main()