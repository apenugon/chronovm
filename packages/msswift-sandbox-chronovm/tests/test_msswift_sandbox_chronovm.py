"""Unit tests for msswift-sandbox-chronovm (offline HTTP mock, zero network required)."""

from __future__ import annotations

import base64
import json
from http.server import BaseHTTPRequestHandler, HTTPServer
import threading
from typing import Any, Dict, List, Tuple

import pytest

from msswift_sandbox_chronovm import (
    ChronoVMError,
    ChronoVMSandboxToolPlugin,
    ChronoVMSwiftConfig,
    ChronoVMSwiftEnv,
)


class _MockEdge:
    def __init__(self) -> None:
        self.calls: List[Tuple[str, str, Dict[str, Any]]] = []
        self.files: Dict[str, bytes] = {}
        self.counter = 0

    def make_handler(self) -> type[BaseHTTPRequestHandler]:
        mock = self

        class Handler(BaseHTTPRequestHandler):
            def log_message(self, format: str, *args: Any) -> None:
                return

            def _send(self, code: int, body: Dict[str, Any]) -> None:
                raw = json.dumps(body).encode("utf-8")
                self.send_response(code)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(raw)))
                self.end_headers()
                self.wfile.write(raw)

            def do_POST(self) -> None:
                length = int(self.headers.get("Content-Length", "0"))
                raw = self.rfile.read(length).decode("utf-8") if length else "{}"
                data: Dict[str, Any] = json.loads(raw) if raw else {}
                mock.calls.append(("POST", self.path, data))
                if self.path == "/edge/v1/sandboxes":
                    mock.counter += 1
                    prefix = "sbx-fork" if data.get("template") == "ck-mock-1" else "sbx-mock"
                    self._send(200, {"vm_id": f"{prefix}-{mock.counter}"})
                elif self.path.endswith("/checkpoint"):
                    self._send(200, {"daemon": {"ckpt_id": "ck-mock-1"}})
                elif self.path.endswith("/sleep") or self.path.endswith("/wake"):
                    self._send(200, {"ok": True})
                elif self.path.endswith("/exec"):
                    cmd = str(data.get("command", ""))
                    if "base64 -d" in cmd:
                        self._send(200, {"daemon": {"exit_code": 0, "clean_stdout": "", "stderr": ""}})
                    elif "base64 <" in cmd:
                        b64 = base64.b64encode(b"grpo-ok\n").decode("ascii")
                        self._send(200, {"daemon": {"exit_code": 0, "clean_stdout": b64 + "\n", "stderr": ""}})
                    else:
                        self._send(200, {"daemon": {"exit_code": 0, "clean_stdout": "OK:32\n", "stderr": ""}})
                else:
                    self._send(404, {"error": "not found"})

            def do_DELETE(self) -> None:
                mock.calls.append(("DELETE", self.path, {}))
                self._send(200, {"ok": True})

        return Handler


def test_full_rollout_lifecycle_and_tool_plugin() -> None:
    mock = _MockEdge()
    server = HTTPServer(("127.0.0.1", 0), mock.make_handler())
    port = server.server_address[1]
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    try:
        env = ChronoVMSwiftEnv(
            ChronoVMSwiftConfig(
                api_key="cvm_test_key",
                api_url=f"http://127.0.0.1:{port}",
                max_sessions=4,
            )
        )
        base = env.create_session()
        assert base == "sbx-mock-1"
        env.write_file(base, "/workspace/prompt.txt", "hello")
        assert env.read_file(base, "/workspace/prompt.txt") == "grpo-ok\n"

        ckpt = env.checkpoint(base)
        assert ckpt == "ck-mock-1"
        fork_id = env.fork_session(ckpt)
        assert fork_id == "sbx-fork-2"

        plugin = ChronoVMSandboxToolPlugin(env=env)
        assert list(plugin.build()) == []
        tools = plugin.build_session_tools(fork_id)
        out = tools["run_command"]("echo OK:32")
        assert out["exit_code"] == 0
        assert out["stdout"].strip() == "OK:32"

        env.sleep(fork_id)
        env.wake(fork_id)
        env.close_all()
        assert env.active_sessions == []
    finally:
        server.shutdown()


def test_session_cap_enforced() -> None:
    mock = _MockEdge()
    server = HTTPServer(("127.0.0.1", 0), mock.make_handler())
    port = server.server_address[1]
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    try:
        env = ChronoVMSwiftEnv(
            ChronoVMSwiftConfig(api_key="cvm_test_key", api_url=f"http://127.0.0.1:{port}", max_sessions=1)
        )
        s1 = env.create_session()
        with pytest.raises(ChronoVMError, match="Session cap reached"):
            env.create_session()
        env.close_session(s1)
    finally:
        server.shutdown()
