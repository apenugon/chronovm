"""Offline unit tests for ChronoVM DSPy interpreter adapter (zero third-party deps).

Tests TestDSPyInterpreter covering:
- start() idempotency, lazy start, tools property
- execute() stateful persistence, variables injection, SUBMIT(), SyntaxError, CodeExecutionError
- post-shutdown() CodeInterpreterError
- shutdown() idempotent 404 delete & checkpoint()/fork() helpers
"""

from __future__ import annotations

import base64
import io
import json
import unittest
import urllib.error
from typing import Any
from unittest.mock import patch

from chronovm.adapters.dspy_interpreter import (
    CodeExecutionError,
    CodeInterpreterError,
    ChronoVMDSPyInterpreter,
    FinalOutput,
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


class TestDSPyInterpreter(unittest.TestCase):
    """Tests ChronoVMDSPyInterpreter lifecycle and protocol compliance."""

    def test_tools_property_and_init(self) -> None:
        """Test tools property returns registered callable tools."""
        def my_tool(x: int) -> int:
            return x * 2

        interp = ChronoVMDSPyInterpreter(
            base_url="https://chronovm.com",
            api_key="cvm_test",
            tools={"double": my_tool},
        )
        self.assertIn("double", interp.tools)
        self.assertEqual(interp.tools["double"](5), 10)

        # Default empty tools
        interp2 = ChronoVMDSPyInterpreter(base_url="https://chronovm.com")
        self.assertEqual(interp2.tools, {})

    def test_start_idempotency(self) -> None:
        """Test start() is idempotent (no-op when already started)."""
        create_count = 0

        def fake_urlopen(req: Any, timeout: float = 30.0, context: Any = None) -> _FakeHTTPResponse:
            nonlocal create_count
            method = str(req.get_method())
            url = str(req.full_url)
            if method == "POST" and url.endswith("/edge/v1/sandboxes"):
                create_count += 1
                return _FakeHTTPResponse({"vm_id": "sbx-test-123"})
            raise AssertionError(f"Unexpected request: {method} {url}")

        with patch("urllib.request.urlopen", side_effect=fake_urlopen):
            interp = ChronoVMDSPyInterpreter(base_url="https://chronovm.com")
            interp.start()
            interp.start()  # Should be no-op
            interp.start()  # Should be no-op
            self.assertEqual(create_count, 1)

    def test_lazy_start_on_execute(self) -> None:
        """Test execute() lazily calls start() if not already started."""
        create_count = 0
        exec_count = 0

        def fake_urlopen(req: Any, timeout: float = 30.0, context: Any = None) -> _FakeHTTPResponse:
            nonlocal create_count, exec_count
            method = str(req.get_method())
            url = str(req.full_url)
            if method == "POST" and url.endswith("/edge/v1/sandboxes"):
                create_count += 1
                return _FakeHTTPResponse({"vm_id": "sbx-lazy"})
            if method == "POST" and "/exec" in url:
                exec_count += 1
                # Return a simple ok result
                result = {"kind": "ok", "stdout": "lazy_test_output\n"}
                b64 = base64.b64encode(json.dumps(result).encode()).decode()
                return _FakeHTTPResponse({
                    "daemon": {"exit_code": 0, "clean_stdout": f"__CVM_DSPY__{b64}__END__", "stderr": ""}
                })
            raise AssertionError(f"Unexpected request: {method} {url}")

        with patch("urllib.request.urlopen", side_effect=fake_urlopen):
            interp = ChronoVMDSPyInterpreter(base_url="https://chronovm.com")
            self.assertEqual(create_count, 0)  # Not started yet
            result = interp.execute("print('lazy_test_output')")
            self.assertEqual(create_count, 1)  # Lazy start happened
            self.assertEqual(exec_count, 1)
            self.assertEqual(result, "lazy_test_output\n")

    def test_execute_stateful_persistence(self) -> None:
        """Test variables persist across multiple execute() calls."""
        create_count = 0
        exec_calls: list[str] = []

        def fake_urlopen(req: Any, timeout: float = 30.0, context: Any = None) -> _FakeHTTPResponse:
            nonlocal create_count
            method = str(req.get_method())
            url = str(req.full_url)
            if method == "POST" and url.endswith("/edge/v1/sandboxes"):
                create_count += 1
                return _FakeHTTPResponse({"vm_id": "sbx-state"})
            if method == "POST" and "/exec" in url:
                body = json.loads(req.data.decode("utf-8"))
                cmd = str(body.get("cmd", ""))
                exec_calls.append(cmd)

                # Simulate state persistence: first call sets x=42, second call reads it
                if len(exec_calls) == 1:
                    result = {"kind": "ok", "stdout": ""}
                else:
                    # Second call: x should be 42 from pickle state
                    result = {"kind": "ok", "stdout": "42\n"}

                b64 = base64.b64encode(json.dumps(result).encode()).decode()
                return _FakeHTTPResponse({
                    "daemon": {"exit_code": 0, "clean_stdout": f"__CVM_DSPY__{b64}__END__", "stderr": ""}
                })
            raise AssertionError(f"Unexpected request: {method} {url}")

        with patch("urllib.request.urlopen", side_effect=fake_urlopen):
            interp = ChronoVMDSPyInterpreter(base_url="https://chronovm.com")
            interp.start()

            # First execute: set x=42
            interp.execute("x = 42")
            self.assertEqual(len(exec_calls), 1)

            # Second execute: read x (should be 42 from persisted state)
            result = interp.execute("print(x)")
            self.assertEqual(len(exec_calls), 2)
            self.assertEqual(result, "42\n")

    def test_execute_variables_injection(self) -> None:
        """Test variables dict injected into guest namespace."""
        def fake_urlopen(req: Any, timeout: float = 30.0, context: Any = None) -> _FakeHTTPResponse:
            method = str(req.get_method())
            url = str(req.full_url)
            if method == "POST" and url.endswith("/edge/v1/sandboxes"):
                return _FakeHTTPResponse({"vm_id": "sbx-vars"})
            if method == "POST" and "/exec" in url:
                result = {"kind": "ok", "stdout": "injected_value\n"}
                b64 = base64.b64encode(json.dumps(result).encode()).decode()
                return _FakeHTTPResponse({
                    "daemon": {"exit_code": 0, "clean_stdout": f"__CVM_DSPY__{b64}__END__", "stderr": ""}
                })
            raise AssertionError(f"Unexpected request: {method} {url}")

        with patch("urllib.request.urlopen", side_effect=fake_urlopen):
            interp = ChronoVMDSPyInterpreter(base_url="https://chronovm.com")
            interp.start()
            result = interp.execute(
                "print(injected_value)",
                variables={"injected_value": "injected_value"},
            )
            self.assertEqual(result, "injected_value\n")

    def test_execute_submit_returns_final_output(self) -> None:
        """Test SUBMIT() in code returns FinalOutput."""
        def fake_urlopen(req: Any, timeout: float = 30.0, context: Any = None) -> _FakeHTTPResponse:
            method = str(req.get_method())
            url = str(req.full_url)
            if method == "POST" and url.endswith("/edge/v1/sandboxes"):
                return _FakeHTTPResponse({"vm_id": "sbx-submit"})
            if method == "POST" and "/exec" in url:
                result = {"kind": "submit", "stdout": "", "value": {"answer": 42}}
                b64 = base64.b64encode(json.dumps(result).encode()).decode()
                return _FakeHTTPResponse({
                    "daemon": {"exit_code": 0, "clean_stdout": f"__CVM_DSPY__{b64}__END__", "stderr": ""}
                })
            raise AssertionError(f"Unexpected request: {method} {url}")

        with patch("urllib.request.urlopen", side_effect=fake_urlopen):
            interp = ChronoVMDSPyInterpreter(base_url="https://chronovm.com")
            interp.start()
            result = interp.execute("SUBMIT({'answer': 42})")
            self.assertIsInstance(result, FinalOutput)
            self.assertEqual(result.output, {"answer": 42})

    def test_execute_syntax_error(self) -> None:
        """Test syntax error in code raises SyntaxError."""
        def fake_urlopen(req: Any, timeout: float = 30.0, context: Any = None) -> _FakeHTTPResponse:
            method = str(req.get_method())
            url = str(req.full_url)
            if method == "POST" and url.endswith("/edge/v1/sandboxes"):
                return _FakeHTTPResponse({"vm_id": "sbx-syntax"})
            if method == "POST" and "/exec" in url:
                result = {"kind": "syntax_error", "stdout": "", "msg": "invalid syntax"}
                b64 = base64.b64encode(json.dumps(result).encode()).decode()
                return _FakeHTTPResponse({
                    "daemon": {"exit_code": 0, "clean_stdout": f"__CVM_DSPY__{b64}__END__", "stderr": ""}
                })
            raise AssertionError(f"Unexpected request: {method} {url}")

        with patch("urllib.request.urlopen", side_effect=fake_urlopen):
            interp = ChronoVMDSPyInterpreter(base_url="https://chronovm.com")
            interp.start()
            with self.assertRaises(SyntaxError):
                interp.execute("def broken(")

    def test_execute_runtime_error(self) -> None:
        """Test runtime error in code raises CodeExecutionError."""
        def fake_urlopen(req: Any, timeout: float = 30.0, context: Any = None) -> _FakeHTTPResponse:
            method = str(req.get_method())
            url = str(req.full_url)
            if method == "POST" and url.endswith("/edge/v1/sandboxes"):
                return _FakeHTTPResponse({"vm_id": "sbx-runtime"})
            if method == "POST" and "/exec" in url:
                result = {"kind": "runtime_error", "stdout": "", "msg": "ZeroDivisionError: division by zero"}
                b64 = base64.b64encode(json.dumps(result).encode()).decode()
                return _FakeHTTPResponse({
                    "daemon": {"exit_code": 0, "clean_stdout": f"__CVM_DSPY__{b64}__END__", "stderr": ""}
                })
            raise AssertionError(f"Unexpected request: {method} {url}")

        with patch("urllib.request.urlopen", side_effect=fake_urlopen):
            interp = ChronoVMDSPyInterpreter(base_url="https://chronovm.com")
            interp.start()
            with self.assertRaises(CodeExecutionError):
                interp.execute("x = 1 / 0")

    def test_shutdown_idempotent_and_post_shutdown_error(self) -> None:
        """Test shutdown() is idempotent (404-safe) and post-shutdown raises."""
        delete_count = 0

        def fake_urlopen(req: Any, timeout: float = 30.0, context: Any = None) -> _FakeHTTPResponse:
            nonlocal delete_count
            method = str(req.get_method())
            url = str(req.full_url)
            if method == "POST" and url.endswith("/edge/v1/sandboxes"):
                return _FakeHTTPResponse({"vm_id": "sbx-shutdown"})
            if method == "DELETE" and "/edge/v1/sandboxes/sbx-shutdown" in url:
                delete_count += 1
                # First call succeeds, second returns 404
                if delete_count == 2:
                    raise urllib.error.HTTPError(
                        url=url,
                        code=404,
                        msg="Not Found",
                        hdrs=None,  # type: ignore[arg-type]
                        fp=io.BytesIO(b'{"error":"not_found"}'),
                    )
                return _FakeHTTPResponse({"ok": True})
            raise AssertionError(f"Unexpected request: {method} {url}")

        with patch("urllib.request.urlopen", side_effect=fake_urlopen):
            interp = ChronoVMDSPyInterpreter(base_url="https://chronovm.com")
            interp.start()
            interp.shutdown()  # First shutdown
            interp.shutdown()  # Second shutdown (should be no-op, 404-safe)

            self.assertEqual(delete_count, 1)  # Only called once (second shutdown is no-op)

            # Post-shutdown execute should raise
            with self.assertRaises(CodeInterpreterError):
                interp.execute("print('should not run')")

    def test_checkpoint_and_fork(self) -> None:
        """Test checkpoint() and fork() for parallel DSPy rollouts."""
        create_count = 0
        checkpoint_count = 0
        fork_count = 0

        def fake_urlopen(req: Any, timeout: float = 30.0, context: Any = None) -> _FakeHTTPResponse:
            nonlocal create_count, checkpoint_count, fork_count
            method = str(req.get_method())
            url = str(req.full_url)
            body = json.loads(req.data.decode("utf-8")) if req.data else {}

            if method == "POST" and url.endswith("/edge/v1/sandboxes"):
                if body.get("template") and body.get("template") != "base":
                    fork_count += 1
                    return _FakeHTTPResponse({"vm_id": f"sbx-fork-{fork_count}"})
                create_count += 1
                return _FakeHTTPResponse({"vm_id": "sbx-parent"})
            if method == "POST" and "/checkpoint" in url:
                checkpoint_count += 1
                return _FakeHTTPResponse({"ok": True, "ckpt_id": body["ckpt_id"]})
            raise AssertionError(f"Unexpected request: {method} {url}")

        with patch("urllib.request.urlopen", side_effect=fake_urlopen):
            interp = ChronoVMDSPyInterpreter(base_url="https://chronovm.com")
            interp.start()
            self.assertEqual(create_count, 1)

            # Checkpoint
            ckpt_id = interp.checkpoint("ckpt-manual")
            self.assertEqual(ckpt_id, "ckpt-manual")
            self.assertEqual(checkpoint_count, 1)

            # Fork from checkpoint
            child = interp.fork(ckpt_id)
            self.assertEqual(fork_count, 1)
            self.assertIsInstance(child, ChronoVMDSPyInterpreter)
            self.assertEqual(child._vm_id, "sbx-fork-1")

            # Auto-generate checkpoint ID
            ckpt_auto = interp.checkpoint()
            self.assertTrue(ckpt_auto.startswith("dspy-"))

    def test_context_manager(self) -> None:
        """Test __enter__ and __exit__ context manager protocol."""
        start_count = 0
        shutdown_count = 0

        def fake_urlopen(req: Any, timeout: float = 30.0, context: Any = None) -> _FakeHTTPResponse:
            nonlocal start_count, shutdown_count
            method = str(req.get_method())
            url = str(req.full_url)
            if method == "POST" and url.endswith("/edge/v1/sandboxes"):
                start_count += 1
                return _FakeHTTPResponse({"vm_id": "sbx-ctx"})
            if method == "DELETE" and "/edge/v1/sandboxes/sbx-ctx" in url:
                shutdown_count += 1
                return _FakeHTTPResponse({"ok": True})
            if method == "POST" and "/exec" in url:
                result = {"kind": "ok", "stdout": ""}
                b64 = base64.b64encode(json.dumps(result).encode()).decode()
                return _FakeHTTPResponse({
                    "daemon": {"exit_code": 0, "clean_stdout": f"__CVM_DSPY__{b64}__END__", "stderr": ""}
                })
            raise AssertionError(f"Unexpected request: {method} {url}")

        with patch("urllib.request.urlopen", side_effect=fake_urlopen):
            interp = ChronoVMDSPyInterpreter(base_url="https://chronovm.com")
            with interp:
                self.assertEqual(start_count, 1)
                interp.execute("x = 1")

            self.assertEqual(shutdown_count, 1)


if __name__ == "__main__":
    unittest.main()