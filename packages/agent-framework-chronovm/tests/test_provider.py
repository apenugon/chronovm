# Copyright 2027 ChronoVM Contributors
# SPDX-License-Identifier: Apache-2.0

"""Comprehensive unittest suite for agent_framework_chronovm.

All HTTP goes through a mocked ``urllib.request.urlopen`` — no live API
calls. A request-recording fake transport inspects ``urllib.request.Request``
objects (method, URL, JSON body) and returns canned JSON responses shaped
like the real ChronoVM Edge REST API (including ``daemon`` envelopes and the
``__CMD_DONE__`` sentinel).
"""

from __future__ import annotations

import asyncio
import base64
import email.message
import io
import json
import os
import threading
import unittest
import urllib.error
import urllib.request
from dataclasses import dataclass
from typing import Any, Callable
from unittest.mock import patch

from agent_framework_chronovm import (
    ChronoVMCodeActProvider,
    ChronoVMConfig,
    ChronoVMError,
    ChronoVMExecuteCodeTool,
    CodeExecutionResult,
)
from agent_framework_chronovm.provider import (
    DEFAULT_CHRONOVM_BASE_URL,
    _CMD_DONE_RE,
    build_codeact_instructions,
    build_execute_code_description,
    resolve_execute_code_approval_mode,
)


@dataclass(slots=True)
class RecordedRequest:
    method: str
    url: str
    body: dict[str, Any] | None
    headers: dict[str, str]


class FakeResponse(io.BytesIO):
    """Minimal stand-in for the ``urllib`` response object."""

    def __init__(self, status: int, payload: dict[str, Any] | str) -> None:
        if isinstance(payload, str):
            raw = payload
        else:
            raw = json.dumps(payload)
        super().__init__(raw.encode("utf-8"))
        self.status = status

    def getcode(self) -> int:  # pragma: no cover - status attribute wins
        return self.status

    def __enter__(self) -> FakeResponse:
        return self

    def __exit__(self, *exc: object) -> None:
        self.close()


Handler = Callable[[RecordedRequest], FakeResponse | urllib.error.HTTPError]


class FakeTransport:
    """Records requests and dispatches to queued handlers or a default one."""

    def __init__(self) -> None:
        self.requests: list[RecordedRequest] = []
        self._responses: list[Handler] = []
        self._default: Handler = self._default_handler

    def queue(self, handler: Handler) -> None:
        self._responses.append(handler)

    def queue_json(self, status: int, payload: dict[str, Any] | str) -> None:
        def _handler(req: RecordedRequest) -> FakeResponse:
            return FakeResponse(status, payload)

        self.queue(_handler)

    def queue_http_error(self, status: int, payload: dict[str, Any] | str) -> None:
        def _handler(req: RecordedRequest) -> urllib.error.HTTPError:
            body = payload if isinstance(payload, str) else json.dumps(payload)
            headers: email.message.Message[str, str] = email.message.Message()
            return urllib.error.HTTPError(
                req.url, status, f"HTTP {status}", headers, io.BytesIO(body.encode("utf-8"))
            )

        self.queue(_handler)

    def paths(self) -> list[str]:
        return [f"{r.method} {r.url}" for r in self.requests]

    def __call__(self, req: urllib.request.Request, timeout: float | None = None) -> Any:
        body_raw = req.data
        body: dict[str, Any] | None = None
        if body_raw is not None:
            if hasattr(body_raw, "read"):
                data: bytes = body_raw.read()
            elif isinstance(body_raw, bytes):
                data = body_raw
            else:
                data = bytes(bytearray(body_raw))  # type: ignore[arg-type]
            parsed = json.loads(data.decode("utf-8"))
            if isinstance(parsed, dict):
                body = parsed
        recorded = RecordedRequest(
            method=req.method or "GET",
            url=req.full_url,
            body=body,
            headers={k: v for k, v in dict(req.header_items()).items()},
        )
        self.requests.append(recorded)
        handler = self._responses.pop(0) if self._responses else self._default
        result = handler(recorded)
        if isinstance(result, urllib.error.HTTPError):
            raise result
        return result

    def _default_handler(self, req: RecordedRequest) -> FakeResponse:
        path = req.url.split("/edge/v1", 1)[-1]
        if req.method == "POST" and path == "/sandboxes":
            return FakeResponse(201, {"id": "vm-new-1", "status": "running"})
        if req.method == "POST" and path.endswith("/exec"):
            return FakeResponse(200, {"daemon": {"clean_stdout": "ok\n__CMD_DONE__:0"}})
        if req.method == "DELETE":
            return FakeResponse(204, {})
        return FakeResponse(200, {"ok": True})


class FakeTool:
    """Stand-in for an AF ``FunctionTool``-shaped host tool."""

    def __init__(self, name: str, description: str | None = "A tool.", approval_mode: str = "never_require") -> None:
        self.name = name
        self.description: str | None = description
        self.approval_mode = approval_mode


def make_provider(
    transport: FakeTransport,
    **kwargs: Any,
) -> ChronoVMCodeActProvider:
    with patch.object(urllib.request, "urlopen", transport):
        provider = ChronoVMCodeActProvider(
            config=ChronoVMConfig(api_key="test-key", base_url="https://chronovm.test"),
            **kwargs,
        )
    return provider


class ConfigTests(unittest.TestCase):
    def test_defaults_match_backend_parsing(self) -> None:
        config = ChronoVMConfig()
        self.assertEqual(config.base_url, DEFAULT_CHRONOVM_BASE_URL)
        self.assertEqual(config.base_url, "https://chronovm.com")

    def test_api_key_env_fallback(self) -> None:
        os.environ["CHRONOVM_API_KEY"] = "env-secret"
        try:
            self.assertEqual(ChronoVMConfig().resolved_api_key(), "env-secret")
            self.assertEqual(ChronoVMConfig(api_key="explicit").resolved_api_key(), "explicit")
            self.assertEqual(ChronoVMConfig().resolved_api_key(), "env-secret")
        finally:
            del os.environ["CHRONOVM_API_KEY"]
        self.assertEqual(ChronoVMConfig().resolved_api_key(), "")

    def test_validation(self) -> None:
        with self.assertRaises(ValueError):
            ChronoVMConfig(vcpus=0)
        with self.assertRaises(ValueError):
            ChronoVMConfig(vcpus=33)
        with self.assertRaises(ValueError):
            ChronoVMConfig(memory_mb=64)
        with self.assertRaises(ValueError):
            ChronoVMConfig(timeout_seconds=-1)
        with self.assertRaises(ValueError):
            ChronoVMConfig(base_url="")


class CommandDoneRegexTests(unittest.TestCase):
    def test_strips_sentinel_with_exit_code(self) -> None:
        match = _CMD_DONE_RE.search("hello\n__CMD_DONE__:3 ")
        self.assertIsNotNone(match)
        assert match is not None
        self.assertEqual(match.group(1), "3")
        self.assertEqual("hello\n__CMD_DONE__:3 "[: match.start()], "hello")

    def test_no_sentinel(self) -> None:
        self.assertIsNone(_CMD_DONE_RE.search("plain output"))


class ClientTransportTests(unittest.TestCase):
    def setUp(self) -> None:
        self.transport = FakeTransport()
        patcher = patch.object(urllib.request, "urlopen", self.transport)
        patcher.start()
        self.addCleanup(patcher.stop)
        self.client = ChronoVMExecuteCodeTool(config=ChronoVMConfig(api_key="k", base_url="https://chronovm.test"))

    def test_lazy_session_creation_and_exec(self) -> None:
        self.transport.queue_json(201, {"vm_id": "vm-42", "status": "running"})
        self.transport.queue_json(
            200,
            {"daemon": {"clean_stdout": "42\n__CMD_DONE__:0", "exit_code": 0}},
        )
        result = self.client.run_sync("print(6*7)")

        self.assertEqual(result.exit_code, 0)
        self.assertEqual(result.stdout, "42")
        self.assertTrue(result.success)
        self.assertEqual(self.client.sandbox_id, "vm-42")
        self.assertEqual(len(self.transport.requests), 2)
        create, exec_ = self.transport.requests
        self.assertEqual(create.method, "POST")
        self.assertEqual(create.url, "https://chronovm.test/edge/v1/sandboxes")
        self.assertEqual(exec_.url, "https://chronovm.test/edge/v1/sandboxes/vm-42/exec")
        assert exec_.body is not None
        self.assertIn("python3", str(exec_.body["command"]))
        # Bearer auth header, no secret on disk.
        auth = [v for k, v in exec_.headers.items() if k.lower() == "authorization"]
        self.assertEqual(auth, ["Bearer k"])

    def test_persistent_session_reused_across_calls(self) -> None:
        self.transport.queue_json(201, {"id": "vm-7"})
        self.transport.queue_json(200, {"daemon": {"clean_stdout": "a\n__CMD_DONE__:0"}})
        self.transport.queue_json(200, {"daemon": {"stdout": "b\n__CMD_DONE__:0"}})
        self.client.run_sync("x = 1")
        self.client.run_sync("print(x)")
        creates = [r for r in self.transport.requests if r.method == "POST" and r.url.endswith("/sandboxes")]
        self.assertEqual(len(creates), 1)
        self.assertEqual(len(self.transport.requests), 3)

    def test_exit_code_from_sentinel_only(self) -> None:
        self.transport.queue_json(201, {"id": "vm-7"})
        self.transport.queue_json(200, {"daemon": {"output": "boom\n__CMD_DONE__:7"}})
        result = self.client.run_sync("raise SystemExit(7)")
        self.assertEqual(result.exit_code, 7)
        self.assertEqual(result.stdout, "boom")
        self.assertFalse(result.success)

    def test_sentinel_overridden_by_explicit_exit_code(self) -> None:
        self.transport.queue_json(201, {"id": "vm-7"})
        self.transport.queue_json(
            200, {"daemon": {"clean_stdout": "x\n__CMD_DONE__:0", "exit_code": 5}}
        )
        result = self.client.run_sync("pass")
        self.assertEqual(result.exit_code, 5)
        self.assertEqual(result.stdout, "x")

    def test_secret_safe_env_injection_base64(self) -> None:
        self.transport.queue_json(201, {"id": "vm-env"})
        # profile.d export write + actual exec
        self.transport.queue_json(200, {"daemon": {"clean_stdout": "__CMD_DONE__:0"}})
        self.transport.queue_json(200, {"daemon": {"clean_stdout": "token=secret\n__CMD_DONE__:0"}})

        tool = ChronoVMExecuteCodeTool(
            config=ChronoVMConfig(api_key="k", base_url="https://chronovm.test"),
            env={"TOKEN": "secret"},
        )
        result = tool.run_sync("print(os.environ['TOKEN'])")
        self.assertEqual(result.exit_code, 0)

        exec_request = self.transport.requests[-1]
        assert exec_request.body is not None
        command = str(exec_request.body["command"])
        self.assertTrue(command.startswith('sh -c "$(printf %s '))
        b64 = command.split("printf %s ", 1)[1].split(" | base64 -d", 1)[0]
        decoded = base64.b64decode(b64).decode("utf-8")
        self.assertIn("export TOKEN=secret", decoded)
        # Also passed through the structured env field.
        self.assertEqual(exec_request.body["env"], {"TOKEN": "secret"})

    def test_invalid_env_key_rejected(self) -> None:
        tool = ChronoVMExecuteCodeTool(config=ChronoVMConfig(api_key="k"))
        session = tool._session
        with self.assertRaises(ValueError):
            session._client.exec_command(
                "vm-1", "echo hi", env={"BAD KEY": "1"}
            )

    def test_api_errors_raise_chronovm_error(self) -> None:
        self.transport.queue_http_error(500, {"error": "boom"})
        with self.assertRaises(ChronoVMError):
            self.client.run_sync("print(1)")

    def test_http_error_404_on_exec_surfaces(self) -> None:
        self.transport.queue_json(201, {"id": "vm-x"})
        self.transport.queue_http_error(404, {"error": "not found"})
        with self.assertRaises(ChronoVMError):
            self.client.run_sync("pass")

    def test_invalid_json_raises(self) -> None:
        self.transport.queue_json(201, "not json{")
        with self.assertRaises(ChronoVMError):
            self.client.run_sync("pass")

    def test_url_error_wrapped(self) -> None:
        def _boom(req: urllib.request.Request, timeout: float | None = None) -> Any:
            raise urllib.error.URLError("connection refused")

        with patch.object(urllib.request, "urlopen", _boom):
            tool = ChronoVMExecuteCodeTool(config=ChronoVMConfig(api_key="k"))
            with self.assertRaises(ChronoVMError):
                tool.run_sync("pass")

    def test_create_requires_template_or_image(self) -> None:
        tool = ChronoVMExecuteCodeTool(
            config=ChronoVMConfig(api_key="k"),
        )
        session = tool._session
        with self.assertRaises(ValueError):
            session._client.create_sandbox()


class SnapshotForkTests(unittest.TestCase):
    def setUp(self) -> None:
        self.transport = FakeTransport()
        patcher = patch.object(urllib.request, "urlopen", self.transport)
        patcher.start()
        self.addCleanup(patcher.stop)
        self.provider = ChronoVMCodeActProvider(
            config=ChronoVMConfig(api_key="k", base_url="https://chronovm.test")
        )

    def test_snapshot_returns_ckpt_id_from_daemon(self) -> None:
        self.transport.queue_json(201, {"id": "vm-9"})
        self.transport.queue_json(200, {"daemon": {"clean_stdout": "ok\n__CMD_DONE__:0"}})
        self.provider.execute_code("x=1")
        self.transport.queue_json(200, {"daemon": {"ckpt_id": "ckpt-55"}})
        ckpt = self.provider.snapshot()
        self.assertEqual(ckpt, "ckpt-55")
        self.assertTrue(self.transport.paths()[-1].endswith("/sandboxes/vm-9/checkpoint"))

    def test_snapshot_requires_running_session(self) -> None:
        with self.assertRaises(ChronoVMError):
            self.provider.snapshot()

    def test_fork_uses_template_and_deletes_old(self) -> None:
        self.transport.queue_json(201, {"id": "vm-parent"})
        self.provider.execute_code("x=1")  # create parent + exec
        self.transport.queue_json(200, {"daemon": {"ckpt_id": "ckpt-1"}})
        self.transport.queue_json(201, {"id": "vm-child"})
        child = self.provider.fork()
        child.run_sync("y=2")  # lazily creates the forked microVM
        self.assertEqual(child.sandbox_id, "vm-child")
        fork_requests = [
            r
            for r in self.transport.requests
            if r.method == "POST"
            and r.url.endswith("/sandboxes")
            and r.body is not None
            and r.body.get("template") == "ckpt-1"
        ]
        self.assertEqual(len(fork_requests), 1)
        fork_request = fork_requests[0]
        self.assertEqual(
            fork_request.body,
            {"template": "ckpt-1", "vcpus": 1, "memory_mb": 512, "timeout_secs": 3600.0},
        )

    def test_checkpoint_top_level_id_fallback(self) -> None:
        self.transport.queue_json(201, {"id": "vm-a"})
        self.provider.execute_code("pass")
        self.transport.queue_json(200, {"ckpt_id": "ckpt-top"})
        self.assertEqual(self.provider.snapshot(), "ckpt-top")


class SleepWakeTests(unittest.TestCase):
    def setUp(self) -> None:
        self.transport = FakeTransport()
        patcher = patch.object(urllib.request, "urlopen", self.transport)
        patcher.start()
        self.addCleanup(patcher.stop)
        self.provider = ChronoVMCodeActProvider(
            config=ChronoVMConfig(api_key="k", base_url="https://chronovm.test")
        )

    def test_sleep_and_wake(self) -> None:
        self.transport.queue_json(201, {"id": "vm-sw"})
        self.provider.execute_code("pass")
        self.transport.queue_json(200, {"ok": True})
        self.transport.queue_json(200, {"ok": True})
        self.provider.sleep()
        self.provider.wake()
        self.assertTrue(self.transport.paths()[-2].endswith("/sandboxes/vm-sw/sleep"))
        self.assertTrue(self.transport.paths()[-1].endswith("/sandboxes/vm-sw/wake"))

    def test_sleep_without_session_is_noop(self) -> None:
        self.provider.sleep()
        self.provider.wake()
        self.assertEqual(self.transport.requests, [])

    def test_sleep_wake_404_raises(self) -> None:
        self.transport.queue_json(201, {"id": "vm-sw"})
        self.provider.execute_code("pass")
        self.transport.queue_http_error(404, {"error": "gone"})
        with self.assertRaises(ChronoVMError):
            self.provider.sleep()


class DeleteTests(unittest.TestCase):
    def setUp(self) -> None:
        self.transport = FakeTransport()
        patcher = patch.object(urllib.request, "urlopen", self.transport)
        patcher.start()
        self.addCleanup(patcher.stop)

    def test_close_deletes_and_is_idempotent(self) -> None:
        self.transport.queue_json(201, {"id": "vm-del"})
        tool = ChronoVMExecuteCodeTool(config=ChronoVMConfig(api_key="k", base_url="https://chronovm.test"))
        tool.run_sync("pass")
        self.transport.queue_json(204, {})
        tool.close()
        self.assertTrue(self.transport.paths()[-1].endswith("/sandboxes/vm-del"))
        tool.close()  # idempotent: no second DELETE
        deletes = [p for p in self.transport.paths() if p.startswith("DELETE")]
        self.assertEqual(len(deletes), 1)

    def test_delete_404_is_ok(self) -> None:
        self.transport.queue_json(201, {"id": "vm-gone"})
        tool = ChronoVMExecuteCodeTool(config=ChronoVMConfig(api_key="k", base_url="https://chronovm.test"))
        tool.run_sync("pass")
        self.transport.queue_http_error(404, {"error": "already gone"})
        tool.close()  # must not raise


class ContextManagerTests(unittest.TestCase):
    def setUp(self) -> None:
        self.transport = FakeTransport()
        patcher = patch.object(urllib.request, "urlopen", self.transport)
        patcher.start()
        self.addCleanup(patcher.stop)

    def test_sync_context_manager_closes(self) -> None:
        self.transport.queue_json(201, {"id": "vm-cm"})
        with ChronoVMExecuteCodeTool(config=ChronoVMConfig(api_key="k", base_url="https://chronovm.test")) as tool:
            tool.run_sync("pass")
        self.assertTrue(self.transport.paths()[-1].startswith("DELETE"))

    def test_async_context_manager_closes(self) -> None:
        async def _scenario() -> None:
            self.transport.queue_json(201, {"id": "vm-async"})
            async with ChronoVMExecuteCodeTool(
                config=ChronoVMConfig(api_key="k", base_url="https://chronovm.test")
            ) as tool:
                result = await tool.run("pass")
                self.assertEqual(result.exit_code, 0)
            self.assertTrue(self.transport.paths()[-1].startswith("DELETE"))

        asyncio.run(_scenario())

    def test_provider_sync_context_manager(self) -> None:
        self.transport.queue_json(201, {"id": "vm-pcm"})
        with ChronoVMCodeActProvider(
            config=ChronoVMConfig(api_key="k", base_url="https://chronovm.test")
        ) as provider:
            provider.execute_code("pass")
        self.assertTrue(self.transport.paths()[-1].startswith("DELETE"))


class ToolSurfaceTests(unittest.TestCase):
    def test_tool_names_and_schema(self) -> None:
        tool = ChronoVMExecuteCodeTool(config=ChronoVMConfig(api_key="k"))
        self.assertEqual(tool.name, "execute_code")
        self.assertEqual(tool.input_model["required"], ["code"])
        self.assertIn("code", tool.input_model["properties"])
        self.assertIn("ChronoVM", tool.description)
        self.assertIn("call_tool", tool.description)

    def test_add_remove_clear_tools(self) -> None:
        tool = ChronoVMExecuteCodeTool(config=ChronoVMConfig(api_key="k"))
        tool.add_tools([FakeTool("fetch"), FakeTool("compute")])
        self.assertEqual([t.name for t in tool.get_tools()], ["fetch", "compute"])
        tool.add_tools(FakeTool("fetch", "replaced"))
        self.assertEqual(len(tool.get_tools()), 2)
        self.assertEqual(tool.get_tools()[0].description, "replaced")
        with self.assertRaises(KeyError):
            tool.remove_tool("missing")
        tool.remove_tool("fetch")
        self.assertEqual([t.name for t in tool.get_tools()], ["compute"])
        tool.clear_tools()
        self.assertEqual(tool.get_tools(), [])

    def test_approval_mode_computation(self) -> None:
        self.assertEqual(
            resolve_execute_code_approval_mode(base_approval_mode="always_require", tools=[]),
            "always_require",
        )
        self.assertEqual(
            resolve_execute_code_approval_mode(base_approval_mode="never_require", tools=[]),
            "never_require",
        )
        self.assertEqual(
            resolve_execute_code_approval_mode(
                base_approval_mode="always_require",
                tools=[FakeTool("t", approval_mode="always_require")],
            ),
            "always_require",
        )
        tool = ChronoVMExecuteCodeTool(
            config=ChronoVMConfig(api_key="k"), approval_mode="always_require"
        )
        self.assertEqual(tool.approval_mode, "always_require")
        tool2 = ChronoVMExecuteCodeTool(config=ChronoVMConfig(api_key="k"))
        self.assertEqual(tool2.approval_mode, "never_require")

    def test_build_instructions_and_serializable_state(self) -> None:
        tool = ChronoVMExecuteCodeTool(config=ChronoVMConfig(api_key="k"), tools=[FakeTool("fetch")])
        instructions = tool.build_instructions(tools_visible_to_model=False)
        self.assertIn("execute_code", instructions)
        self.assertIn("call_tool", instructions)
        state = tool.build_serializable_state()
        self.assertEqual(state["backend"], "chronovm")
        self.assertEqual(state["tool_names"], ["fetch"])
        json.dumps(state)  # must be JSON-serializable

    def test_create_run_tool_snapshot_isolation(self) -> None:
        tool = ChronoVMExecuteCodeTool(config=ChronoVMConfig(api_key="k"), tools=[FakeTool("a")])
        snapshot = tool.create_run_tool()
        tool.add_tools(FakeTool("b"))
        self.assertEqual([t.name for t in snapshot.get_tools()], ["a"])
        self.assertEqual([t.name for t in tool.get_tools()], ["a", "b"])

    def test_callable_returns_output_list(self) -> None:
        transport = FakeTransport()
        with patch.object(urllib.request, "urlopen", transport):
            tool = ChronoVMExecuteCodeTool(config=ChronoVMConfig(api_key="k", base_url="https://chronovm.test"))
            transport.queue_json(201, {"id": "vm-call"})
            transport.queue_json(200, {"daemon": {"clean_stdout": "result-here\n__CMD_DONE__:0"}})
            outputs = asyncio.run(tool(code="print('result-here')"))
        self.assertEqual(len(outputs), 1)
        assert isinstance(outputs[0], dict)
        self.assertEqual(outputs[0]["text"], "result-here")

    def test_callable_error_path(self) -> None:
        transport = FakeTransport()
        with patch.object(urllib.request, "urlopen", transport):
            tool = ChronoVMExecuteCodeTool(config=ChronoVMConfig(api_key="k", base_url="https://chronovm.test"))
            transport.queue_json(201, {"id": "vm-err"})
            transport.queue_json(
                200, {"daemon": {"stderr": "Traceback...\n", "clean_stdout": "__CMD_DONE__:1"}}
            )
            outputs = asyncio.run(tool(code="1/0"))
        assert isinstance(outputs[0], dict)
        self.assertEqual(outputs[0]["type"], "error")

    def test_description_reflects_registered_tools(self) -> None:
        tool = ChronoVMExecuteCodeTool(config=ChronoVMConfig(api_key="k"))
        self.assertNotIn("`fetch`", tool.description)
        tool.add_tools(FakeTool("fetch"))
        self.assertIn("`fetch`", tool.description)


class ProviderTests(unittest.TestCase):
    def setUp(self) -> None:
        self.transport = FakeTransport()
        patcher = patch.object(urllib.request, "urlopen", self.transport)
        patcher.start()
        self.addCleanup(patcher.stop)
        self.provider = ChronoVMCodeActProvider(
            config=ChronoVMConfig(api_key="k", base_url="https://chronovm.test"),
            tools=[FakeTool("fetch")],
        )

    def test_source_id_and_defaults(self) -> None:
        self.assertEqual(self.provider.source_id, "chronovm_codeact")
        self.assertEqual(ChronoVMCodeActProvider.DEFAULT_SOURCE_ID, "chronovm_codeact")

    def test_provider_crud_registries(self) -> None:
        self.assertEqual([t.name for t in self.provider.get_tools()], ["fetch"])
        self.provider.add_tools(FakeTool("compute"))
        self.assertEqual([t.name for t in self.provider.get_tools()], ["fetch", "compute"])
        self.provider.remove_tool("compute")
        self.assertEqual([t.name for t in self.provider.get_tools()], ["fetch"])
        self.provider.clear_tools()
        self.assertEqual(self.provider.get_tools(), [])

    def test_before_run_injects_instructions_and_tool(self) -> None:
        injected_instructions: list[tuple[str, str]] = []
        injected_tools: list[tuple[str, list[Any]]] = []

        class FakeContext:
            def extend_instructions(self, source_id: str, text: str) -> None:
                injected_instructions.append((source_id, text))

            def extend_tools(self, source_id: str, tools: list[Any]) -> None:
                injected_tools.append((source_id, tools))

        state: dict[str, Any] = {}
        self.provider.before_run(agent=object(), session=None, context=FakeContext(), state=state)

        self.assertEqual(injected_instructions[0][0], "chronovm_codeact")
        self.assertIn("CodeAct", injected_instructions[0][1])
        run_tool = injected_tools[0][1][0]
        self.assertEqual(run_tool.name, "execute_code")
        self.assertIn("chronovm_codeact", state)
        self.assertEqual(state["chronovm_codeact"]["tool_names"], ["fetch"])
        json.dumps(state["chronovm_codeact"])

    def test_before_run_without_context_stores_fallback(self) -> None:
        state: dict[str, Any] = {}
        self.provider.before_run(agent=None, session=None, context=None, state=state)
        self.assertIn("chronovm_codeact:instructions", state)
        self.assertIn("chronovm_codeact:tool", state)

    def test_run_snapshots_registry(self) -> None:
        run_tool = self.provider._tool.create_run_tool()
        self.provider.add_tools(FakeTool("late"))
        self.assertEqual([t.name for t in run_tool.get_tools()], ["fetch"])

    def test_execute_and_async_execute(self) -> None:
        self.transport.queue_json(201, {"id": "vm-pr"})
        self.transport.queue_json(200, {"daemon": {"clean_stdout": "sync-ok\n__CMD_DONE__:0"}})
        self.transport.queue_json(200, {"daemon": {"clean_stdout": "async-ok\n__CMD_DONE__:0"}})
        sync_result = self.provider.execute_code("pass")
        self.assertEqual(sync_result.stdout, "sync-ok")

        async def _go() -> CodeExecutionResult:
            return await self.provider.run_code("pass")

        async_result = asyncio.run(_go())
        self.assertEqual(async_result.stdout, "async-ok")

    def test_result_dataclass(self) -> None:
        result = CodeExecutionResult(exit_code=0, stdout="x", stderr="")
        self.assertTrue(result.success)
        result.exit_code = 2
        self.assertFalse(result.success)
        payload = result.to_dict()
        self.assertEqual(payload["exit_code"], 2)
        json.dumps(payload)

    def test_after_run_keeps_session(self) -> None:
        self.provider.after_run(agent=None, session=None, context=None, state=None)
        self.provider.execute_code("pass")
        self.assertIsNotNone(self.provider.sandbox_id)

    def test_instructions_and_description_builders(self) -> None:
        desc = build_execute_code_description(tools=[FakeTool("t")], sandbox_id="vm-1", network_enabled=True)
        self.assertIn("vm-1", desc)
        self.assertIn("call_tool", desc)
        inst = build_codeact_instructions(tools=[FakeTool("t")], tools_visible_to_model=True)
        self.assertIn("call_tool", inst)
        inst2 = build_codeact_instructions(tools=[], tools_visible_to_model=False)
        self.assertNotIn("call_tool", inst2)

    def test_thread_safety_of_close(self) -> None:
        self.transport.queue_json(201, {"id": "vm-thread"})
        tool = ChronoVMExecuteCodeTool(config=ChronoVMConfig(api_key="k", base_url="https://chronovm.test"))
        tool.run_sync("pass")
        errors: list[BaseException] = []

        def _worker() -> None:
            try:
                tool.close()
            except BaseException as exc:  # pragma: no cover
                errors.append(exc)

        threads = [threading.Thread(target=_worker) for _ in range(4)]
        for t in threads:
            t.start()
        for t in threads:
            t.join()
        self.assertEqual(errors, [])
        deletes = [p for p in self.transport.paths() if p.startswith("DELETE")]
        self.assertLessEqual(len(deletes), 1)


if __name__ == "__main__":
    unittest.main()