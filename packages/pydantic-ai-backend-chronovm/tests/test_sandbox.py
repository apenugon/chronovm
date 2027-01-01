# Copyright 2026 ChronoVM Contributors
# SPDX-License-Identifier: Apache-2.0

"""Comprehensive unittest suite for ChronoVMSandbox.

Mocks ``urllib.request.urlopen`` so no test hits the live ChronoVM API.
"""

from __future__ import annotations

import io
import json
import os
import unittest
import urllib.error
import urllib.request
from typing import Any
from unittest.mock import MagicMock, patch

from pydantic_ai_backend_chronovm.sandbox import (
    DEFAULT_BASE_URL,
    DEFAULT_TEMPLATE,
    ChronoVMError,
    ChronoVMSandbox,
    EditResult,
    ExecuteResponse,
    FileInfo,
    GrepMatch,
    SandboxNotFoundError,
    WriteResult,
)


class FakeResponse:
    """Minimal stand-in for the object ``urllib.request.urlopen`` yields."""

    def __init__(self, status: int, body: dict[str, Any]) -> None:
        self.status = status
        self._body = json.dumps(body).encode("utf-8")

    def read(self) -> bytes:
        return self._body

    def __enter__(self) -> "FakeResponse":
        return self

    def __exit__(self, exc_type: object, exc: object, tb: object) -> None:
        return None


def read_request_body(req: urllib.request.Request) -> dict[str, Any]:
    """Decode the JSON body of a captured ``Request`` object, for assertions."""
    data = req.data
    assert data is not None, "expected a request body"
    assert isinstance(data, bytes), f"expected bytes body, got {type(data)!r}"
    decoded: object = json.loads(data.decode("utf-8"))
    assert isinstance(decoded, dict), f"expected JSON object body, got {type(decoded)!r}"
    return dict(decoded)


def make_sandbox(**kwargs: Any) -> ChronoVMSandbox:
    """Build a ChronoVMSandbox with a fixed api_key and no env leakage."""
    kwargs.setdefault("api_base", "https://chronovm.test")
    kwargs.setdefault("api_key", "test-key")
    return ChronoVMSandbox(**kwargs)


class TestConstruction(unittest.TestCase):
    def test_defaults_use_public_base_url_and_template(self) -> None:
        sandbox = ChronoVMSandbox(api_key="k")
        self.assertEqual(sandbox.api_base, DEFAULT_BASE_URL)
        self.assertEqual(sandbox.template, DEFAULT_TEMPLATE)
        self.assertEqual(sandbox.template, "coding-agent")
        self.assertIsNone(sandbox.id)
        self.assertFalse(sandbox.is_alive)

    def test_trailing_slash_is_stripped(self) -> None:
        sandbox = make_sandbox(api_base="https://chronovm.test/")
        self.assertEqual(sandbox.api_base, "https://chronovm.test")

    def test_api_key_falls_back_to_env(self) -> None:
        with patch.dict(os.environ, {"CHRONOVM_API_KEY": "env-key"}, clear=False):
            sandbox = ChronoVMSandbox(api_base="https://chronovm.test")
        self.assertEqual(sandbox.api_key, "env-key")

    def test_explicit_api_key_wins_over_env(self) -> None:
        with patch.dict(os.environ, {"CHRONOVM_API_KEY": "env-key"}, clear=False):
            sandbox = ChronoVMSandbox(api_base="https://chronovm.test", api_key="explicit-key")
        self.assertEqual(sandbox.api_key, "explicit-key")


class TestRequestTransport(unittest.TestCase):
    def test_request_success_parses_json(self) -> None:
        sandbox = make_sandbox()
        fake = FakeResponse(200, {"id": "sb-1", "status": "running"})
        with patch("urllib.request.urlopen", return_value=fake) as mocked_urlopen:
            status, body = sandbox._request("GET", "/edge/v1/sandboxes/sb-1")
        self.assertEqual(status, 200)
        self.assertEqual(body["id"], "sb-1")

        args, kwargs = mocked_urlopen.call_args
        req: urllib.request.Request = args[0]
        self.assertEqual(req.full_url, "https://chronovm.test/edge/v1/sandboxes/sb-1")
        self.assertEqual(req.get_method(), "GET")
        self.assertEqual(req.headers["Authorization"], "Bearer test-key")

    def test_request_empty_body_returns_empty_dict(self) -> None:
        sandbox = make_sandbox()
        fake = FakeResponse(204, {})
        with patch("urllib.request.urlopen", return_value=fake):
            status, body = sandbox._request("DELETE", "/edge/v1/sandboxes/sb-1")
        self.assertEqual(status, 204)
        self.assertEqual(body, {})

    def test_request_invalid_json_raises(self) -> None:
        sandbox = make_sandbox()

        class BadBodyResponse:
            status = 200

            def read(self) -> bytes:
                return b"not json at all"

            def __enter__(self) -> "BadBodyResponse":
                return self

            def __exit__(self, exc_type: object, exc: object, tb: object) -> None:
                return None

        with patch("urllib.request.urlopen", return_value=BadBodyResponse()):
            with self.assertRaises(ChronoVMError):
                sandbox._request("GET", "/edge/v1/sandboxes")

    def test_request_url_error_raises_chronovm_error(self) -> None:
        sandbox = make_sandbox()
        url_error = urllib.error.URLError("dns failure")
        url_error.reason = "dns failure"
        with patch("urllib.request.urlopen", side_effect=url_error):
            with self.assertRaises(ChronoVMError):
                sandbox._request("GET", "/edge/v1/sandboxes")

    def test_request_http_error_parses_json_body(self) -> None:
        sandbox = make_sandbox()
        err = urllib.error.HTTPError(
            url="https://chronovm.test/edge/v1/sandboxes",
            code=500,
            msg="Internal Server Error",
            hdrs=None,  # type: ignore[arg-type]
            fp=io.BytesIO(json.dumps({"error": "boom"}).encode("utf-8")),
        )
        with patch("urllib.request.urlopen", side_effect=err):
            status, body = sandbox._request("GET", "/edge/v1/sandboxes")
        self.assertEqual(status, 500)
        self.assertEqual(body["error"], "boom")

    def test_request_http_error_non_json_body(self) -> None:
        sandbox = make_sandbox()
        err = urllib.error.HTTPError(
            url="https://chronovm.test/edge/v1/sandboxes",
            code=502,
            msg="Bad Gateway",
            hdrs=None,  # type: ignore[arg-type]
            fp=io.BytesIO(b"<html>gateway down</html>"),
        )
        with patch("urllib.request.urlopen", side_effect=err):
            status, body = sandbox._request("GET", "/edge/v1/sandboxes")
        self.assertEqual(status, 502)
        self.assertEqual(body["error"], "<html>gateway down</html>")


class TestStartStopLifecycle(unittest.TestCase):
    def test_start_creates_sandbox_and_sets_id(self) -> None:
        sandbox = make_sandbox()
        fake = FakeResponse(201, {"id": "vm-1", "status": "running", "vcpus": 2, "memory_mb": 1024})
        with patch("urllib.request.urlopen", return_value=fake) as mocked_urlopen:
            result = sandbox.start()

        self.assertIs(result, sandbox)
        self.assertEqual(sandbox.id, "vm-1")
        self.assertTrue(sandbox.is_alive)

        args, _ = mocked_urlopen.call_args
        req: urllib.request.Request = args[0]
        payload = read_request_body(req) if req.data else {}
        self.assertEqual(req.get_method(), "POST")
        self.assertEqual(req.full_url, "https://chronovm.test/edge/v1/sandboxes")
        self.assertEqual(payload["template"], "coding-agent")
        self.assertEqual(payload["vcpus"], 1)
        self.assertEqual(payload["memory_mb"], 512)

    def test_start_is_idempotent_when_already_running(self) -> None:
        sandbox = make_sandbox()
        with patch("urllib.request.urlopen", return_value=FakeResponse(201, {"id": "vm-1"})):
            sandbox.start()

        with patch("urllib.request.urlopen", return_value=FakeResponse(200, {})) as mocked_urlopen:
            sandbox.start()
        mocked_urlopen.assert_not_called()
        self.assertEqual(sandbox.id, "vm-1")

    def test_start_failure_raises(self) -> None:
        sandbox = make_sandbox()
        with patch(
            "urllib.request.urlopen",
            side_effect=urllib.error.HTTPError(
                url="x",
                code=400,
                msg="Bad Request",
                hdrs=None,  # type: ignore[arg-type]
                fp=io.BytesIO(json.dumps({"error": "bad template"}).encode("utf-8")),
            ),
        ):
            with self.assertRaises(ChronoVMError):
                sandbox.start()

    def test_stop_deletes_sandbox(self) -> None:
        sandbox = make_sandbox()
        with patch("urllib.request.urlopen", return_value=FakeResponse(201, {"id": "vm-1"})):
            sandbox.start()

        with patch("urllib.request.urlopen", return_value=FakeResponse(204, {})) as mocked_urlopen:
            sandbox.stop()

        self.assertIsNone(sandbox.id)
        self.assertFalse(sandbox.is_alive)

        args, _ = mocked_urlopen.call_args
        req: urllib.request.Request = args[0]
        self.assertEqual(req.get_method(), "DELETE")
        self.assertEqual(req.full_url, "https://chronovm.test/edge/v1/sandboxes/vm-1")

    def test_stop_is_idempotent_on_404(self) -> None:
        sandbox = make_sandbox()
        with patch("urllib.request.urlopen", return_value=FakeResponse(201, {"id": "vm-1"})):
            sandbox.start()

        err = urllib.error.HTTPError(
            url="x",
            code=404,
            msg="Not Found",
            hdrs=None,  # type: ignore[arg-type]
            fp=io.BytesIO(b""),
        )
        with patch("urllib.request.urlopen", side_effect=err):
            sandbox.stop()
        self.assertIsNone(sandbox.id)

    def test_stop_without_start_is_noop(self) -> None:
        sandbox = make_sandbox()
        with patch("urllib.request.urlopen") as mocked_urlopen:
            sandbox.stop()
        mocked_urlopen.assert_not_called()

    def test_context_manager_starts_and_stops(self) -> None:
        sandbox = make_sandbox()
        responses = [FakeResponse(201, {"id": "vm-ctx"}), FakeResponse(204, {})]

        def fake_urlopen(*args: Any, **kwargs: Any) -> Any:
            return responses.pop(0)

        with patch("urllib.request.urlopen", side_effect=fake_urlopen):
            with sandbox as started:
                self.assertEqual(started.id, "vm-ctx")
                self.assertTrue(started.is_alive)

        self.assertIsNone(sandbox.id)

    def test_context_manager_stops_on_exception(self) -> None:
        sandbox = make_sandbox()
        started_fake = FakeResponse(201, {"id": "vm-exc"})
        stopped_fake = FakeResponse(204, {})
        responses = [started_fake, stopped_fake]

        def fake_urlopen(*args: Any, **kwargs: Any) -> Any:
            return responses.pop(0)

        with patch("urllib.request.urlopen", side_effect=fake_urlopen):
            with self.assertRaises(RuntimeError):
                with sandbox:
                    raise RuntimeError("boom")
        self.assertIsNone(sandbox.id)


class TestExecuteCommand(unittest.TestCase):
    def _started(self, **kwargs: Any) -> ChronoVMSandbox:
        sandbox = make_sandbox(**kwargs)
        with patch("urllib.request.urlopen", return_value=FakeResponse(201, {"id": "vm-1"})):
            sandbox.start()
        return sandbox

    def test_execute_wraps_in_work_dir_cd(self) -> None:
        sandbox = self._started()
        fake = FakeResponse(
            200,
            {"stdout": "hello\n__CMD_DONE__:0", "stderr": "", "exit_code": 0},
        )
        with patch("urllib.request.urlopen", return_value=fake) as mocked_urlopen:
            result = sandbox.execute("echo hello")

        self.assertIsInstance(result, ExecuteResponse)
        self.assertEqual(result.output, "hello")
        self.assertEqual(result.exit_code, 0)

        args, _ = mocked_urlopen.call_args
        req: urllib.request.Request = args[0]
        payload = read_request_body(req)
        self.assertIn("/workspace", payload["command"])

    def test_execute_custom_work_dir(self) -> None:
        sandbox = self._started(work_dir="/custom")
        fake = FakeResponse(200, {"stdout": "ok__CMD_DONE__:0", "exit_code": 0})
        with patch("urllib.request.urlopen", return_value=fake):
            result = sandbox.execute("true", work_dir="/other")
        self.assertEqual(result.output, "ok")

    def test_execute_strips_cmd_done_sentinel_and_uses_its_exit_code(self) -> None:
        sandbox = self._started()
        fake = FakeResponse(200, {"stdout": "output text\n__CMD_DONE__:3"})
        with patch("urllib.request.urlopen", return_value=fake):
            result = sandbox.execute("false")
        self.assertEqual(result.exit_code, 3)
        self.assertEqual(result.output, "output text")

    def test_execute_reads_daemon_fallback_stdout(self) -> None:
        sandbox = self._started()
        fake = FakeResponse(200, {"daemon": {"output": "daemon-only output\n__CMD_DONE__:0"}})
        with patch("urllib.request.urlopen", return_value=fake):
            result = sandbox.execute("cmd")
        self.assertEqual(result.output, "daemon-only output")

    def test_execute_not_started_raises(self) -> None:
        sandbox = make_sandbox()
        with self.assertRaises(ChronoVMError):
            sandbox.execute("echo hi")

    def test_execute_404_raises_not_found(self) -> None:
        sandbox = self._started()
        err = urllib.error.HTTPError(
            url="x", code=404, msg="Not Found", hdrs=None,  # type: ignore[arg-type]
            fp=io.BytesIO(b""),
        )
        with patch("urllib.request.urlopen", side_effect=err):
            with self.assertRaises(SandboxNotFoundError):
                sandbox.execute("echo hi")

    def test_execute_env_is_secret_safe_base64_wrapped(self) -> None:
        sandbox = self._started()
        fake = FakeResponse(200, {"stdout": "done__CMD_DONE__:0"})
        with patch("urllib.request.urlopen", return_value=fake) as mocked_urlopen:
            sandbox.execute("printenv SECRET", env={"SECRET": "top secret value"})

        args, _ = mocked_urlopen.call_args
        req: urllib.request.Request = args[0]
        payload = read_request_body(req)
        self.assertIn("base64", payload["command"])
        self.assertNotIn("top secret value", payload["command"])

    def test_execute_invalid_env_key_raises(self) -> None:
        sandbox = self._started()
        with self.assertRaises(ChronoVMError):
            sandbox.execute("true", env={"BAD KEY!": "value"})


class TestReadWrite(unittest.TestCase):
    def _started(self, **kwargs: Any) -> ChronoVMSandbox:
        sandbox = make_sandbox(**kwargs)
        with patch("urllib.request.urlopen", return_value=FakeResponse(201, {"id": "vm-1"})):
            sandbox.start()
        return sandbox

    def test_read_decodes_base64(self) -> None:
        sandbox = self._started()
        import base64 as _b64

        encoded = _b64.b64encode(b"file contents\n").decode("ascii")
        fake = FakeResponse(200, {"stdout": encoded + "\n__CMD_DONE__:0", "exit_code": 0})
        with patch("urllib.request.urlopen", return_value=fake):
            text = sandbox.read("/workspace/file.txt")
        self.assertEqual(text, "file contents\n")

    def test_read_failure_raises(self) -> None:
        sandbox = self._started()
        fake = FakeResponse(200, {"stdout": "", "stderr": "no such file", "exit_code": 1})
        with patch("urllib.request.urlopen", return_value=fake):
            with self.assertRaises(ChronoVMError):
                sandbox.read("/workspace/missing.txt")

    def test_write_success(self) -> None:
        sandbox = self._started()
        fake = FakeResponse(200, {"stdout": "", "exit_code": 0})
        with patch("urllib.request.urlopen", return_value=fake) as mocked_urlopen:
            result = sandbox.write("/workspace/f.txt", "hello world")
        self.assertIsInstance(result, WriteResult)
        self.assertEqual(result.path, "/workspace/f.txt")
        self.assertIsNone(result.error)

        args, _ = mocked_urlopen.call_args
        req: urllib.request.Request = args[0]
        payload = read_request_body(req)
        self.assertIn("base64 -d >", payload["command"])

    def test_write_append_mode_uses_append_redirect(self) -> None:
        sandbox = self._started()
        fake = FakeResponse(200, {"stdout": "", "exit_code": 0})
        with patch("urllib.request.urlopen", return_value=fake) as mocked_urlopen:
            sandbox.write("/workspace/f.txt", "more", mode="append")
        args, _ = mocked_urlopen.call_args
        req: urllib.request.Request = args[0]
        payload = read_request_body(req)
        self.assertIn(">>", payload["command"])

    def test_write_failure_returns_error(self) -> None:
        sandbox = self._started()
        fake = FakeResponse(200, {"stdout": "", "stderr": "permission denied", "exit_code": 1})
        with patch("urllib.request.urlopen", return_value=fake):
            result = sandbox.write("/workspace/f.txt", "data")
        self.assertEqual(result.path, "/workspace/f.txt")
        self.assertIsNotNone(result.error)


class TestEdit(unittest.TestCase):
    def _started(self, **kwargs: Any) -> ChronoVMSandbox:
        sandbox = make_sandbox(**kwargs)
        with patch("urllib.request.urlopen", return_value=FakeResponse(201, {"id": "vm-1"})):
            sandbox.start()
        return sandbox

    def test_edit_success_reports_occurrences(self) -> None:
        sandbox = self._started()
        fake = FakeResponse(200, {"stdout": "__EDIT_DONE__:2\n", "exit_code": 0})
        with patch("urllib.request.urlopen", return_value=fake):
            result = sandbox.edit("/workspace/f.txt", "a", "b")
        self.assertIsInstance(result, EditResult)
        self.assertEqual(result.occurrences, 2)
        self.assertIsNone(result.error)

    def test_edit_no_match(self) -> None:
        sandbox = self._started()
        fake = FakeResponse(200, {"stdout": "__EDIT_NO_MATCH__\n", "exit_code": 0})
        with patch("urllib.request.urlopen", return_value=fake):
            result = sandbox.edit("/workspace/f.txt", "missing", "b")
        self.assertEqual(result.error, "text not found")
        self.assertIsNone(result.occurrences)

    def test_edit_command_failure(self) -> None:
        sandbox = self._started()
        fake = FakeResponse(200, {"stdout": "", "stderr": "traceback", "exit_code": 1})
        with patch("urllib.request.urlopen", return_value=fake):
            result = sandbox.edit("/workspace/f.txt", "a", "b")
        self.assertIsNotNone(result.error)


class TestGlobInfo(unittest.TestCase):
    def _started(self, **kwargs: Any) -> ChronoVMSandbox:
        sandbox = make_sandbox(**kwargs)
        with patch("urllib.request.urlopen", return_value=FakeResponse(201, {"id": "vm-1"})):
            sandbox.start()
        return sandbox

    def test_glob_info_parses_find_output(self) -> None:
        sandbox = self._started()
        stdout = "./a.py\tf\t100\t1700000000\n./pkg\td\t4096\t1700000000\n"
        fake = FakeResponse(200, {"stdout": stdout, "exit_code": 0})
        with patch("urllib.request.urlopen", return_value=fake):
            results = sandbox.glob_info("*.py")
        self.assertEqual(len(results), 2)
        first: FileInfo = results[0]
        self.assertEqual(first["name"], "a.py")
        self.assertEqual(first["is_dir"], False)
        self.assertEqual(first["size"], 100)
        second: FileInfo = results[1]
        self.assertTrue(second["is_dir"])

    def test_glob_info_command_failure_raises(self) -> None:
        sandbox = self._started()
        fake = FakeResponse(200, {"stdout": "", "stderr": "boom", "exit_code": 2})
        with patch("urllib.request.urlopen", return_value=fake):
            with self.assertRaises(ChronoVMError):
                sandbox.glob_info("*.py")


class TestGrepRaw(unittest.TestCase):
    def _started(self, **kwargs: Any) -> ChronoVMSandbox:
        sandbox = make_sandbox(**kwargs)
        with patch("urllib.request.urlopen", return_value=FakeResponse(201, {"id": "vm-1"})):
            sandbox.start()
        return sandbox

    def test_grep_raw_parses_matches(self) -> None:
        sandbox = self._started()
        stdout = "./src/a.py:3:    foo = 1\n./src/b.py:9:    bar = 2\n"
        fake = FakeResponse(200, {"stdout": stdout, "exit_code": 0})
        with patch("urllib.request.urlopen", return_value=fake):
            results = sandbox.grep_raw("foo|bar")
        self.assertEqual(len(results), 2)
        first: GrepMatch = results[0]
        self.assertEqual(first["path"], "./src/a.py")
        self.assertEqual(first["line_number"], 3)
        self.assertEqual(first["line"], "    foo = 1")

    def test_grep_raw_no_matches_exit_1_is_not_error(self) -> None:
        sandbox = self._started()
        fake = FakeResponse(200, {"stdout": "", "exit_code": 1})
        with patch("urllib.request.urlopen", return_value=fake):
            results = sandbox.grep_raw("nothing_here")
        self.assertEqual(results, [])

    def test_grep_raw_with_glob_include(self) -> None:
        sandbox = self._started()
        fake = FakeResponse(200, {"stdout": "", "exit_code": 1})
        with patch("urllib.request.urlopen", return_value=fake) as mocked_urlopen:
            sandbox.grep_raw("foo", glob="*.py")
        args, _ = mocked_urlopen.call_args
        req: urllib.request.Request = args[0]
        payload = read_request_body(req)
        self.assertIn("--include", payload["command"])

    def test_grep_raw_command_failure_raises(self) -> None:
        sandbox = self._started()
        fake = FakeResponse(200, {"stdout": "", "exit_code": 2})
        with patch("urllib.request.urlopen", return_value=fake):
            with self.assertRaises(ChronoVMError):
                sandbox.grep_raw("[bad")


class TestLsInfo(unittest.TestCase):
    def _started(self, **kwargs: Any) -> ChronoVMSandbox:
        sandbox = make_sandbox(**kwargs)
        with patch("urllib.request.urlopen", return_value=FakeResponse(201, {"id": "vm-1"})):
            sandbox.start()
        return sandbox

    def test_ls_info_parses_entries(self) -> None:
        sandbox = self._started()
        stdout = "a.txt\t./a.txt\tf\t10\npkg\t./pkg\td\t4096\n"
        fake = FakeResponse(200, {"stdout": stdout, "exit_code": 0})
        with patch("urllib.request.urlopen", return_value=fake):
            results = sandbox.ls_info("/workspace")
        self.assertEqual(len(results), 2)
        self.assertEqual(results[0]["name"], "a.txt")
        self.assertFalse(results[0]["is_dir"])
        self.assertTrue(results[1]["is_dir"])

    def test_ls_info_failure_raises(self) -> None:
        sandbox = self._started()
        fake = FakeResponse(200, {"stdout": "", "stderr": "no such dir", "exit_code": 1})
        with patch("urllib.request.urlopen", return_value=fake):
            with self.assertRaises(ChronoVMError):
                sandbox.ls_info("/nope")


class TestCheckpointForkSleepWake(unittest.TestCase):
    def _started(self, **kwargs: Any) -> ChronoVMSandbox:
        sandbox = make_sandbox(**kwargs)
        with patch("urllib.request.urlopen", return_value=FakeResponse(201, {"id": "vm-1"})):
            sandbox.start()
        return sandbox

    def test_checkpoint_returns_id_and_remembers_it(self) -> None:
        sandbox = self._started()
        fake = FakeResponse(200, {"daemon": {"ckpt_id": "ckpt-1"}})
        with patch("urllib.request.urlopen", return_value=fake) as mocked_urlopen:
            ckpt = sandbox.checkpoint()
        self.assertEqual(ckpt, "ckpt-1")
        self.assertEqual(sandbox.last_checkpoint_id, "ckpt-1")

        args, _ = mocked_urlopen.call_args
        req: urllib.request.Request = args[0]
        self.assertEqual(req.get_method(), "POST")
        self.assertEqual(req.full_url, "https://chronovm.test/edge/v1/sandboxes/vm-1/checkpoint")

    def test_checkpoint_missing_id_raises(self) -> None:
        sandbox = self._started()
        fake = FakeResponse(200, {"ok": True})
        with patch("urllib.request.urlopen", return_value=fake):
            with self.assertRaises(ChronoVMError):
                sandbox.checkpoint()

    def test_checkpoint_not_started_raises(self) -> None:
        sandbox = make_sandbox()
        with self.assertRaises(ChronoVMError):
            sandbox.checkpoint()

    def test_fork_uses_last_checkpoint_id_as_template(self) -> None:
        sandbox = self._started()
        with patch("urllib.request.urlopen", return_value=FakeResponse(200, {"daemon": {"ckpt_id": "ckpt-9"}})):
            sandbox.checkpoint()

        fork_fake = FakeResponse(201, {"id": "vm-fork", "status": "running"})
        with patch("urllib.request.urlopen", return_value=fork_fake) as mocked_urlopen:
            forked = sandbox.fork()

        self.assertEqual(forked.id, "vm-fork")
        self.assertEqual(forked.template, "ckpt-9")

        args, _ = mocked_urlopen.call_args
        req: urllib.request.Request = args[0]
        payload = read_request_body(req)
        self.assertEqual(payload["template"], "ckpt-9")

    def test_fork_explicit_checkpoint_id(self) -> None:
        sandbox = self._started()
        fork_fake = FakeResponse(201, {"id": "vm-fork2", "status": "running"})
        with patch("urllib.request.urlopen", return_value=fork_fake) as mocked_urlopen:
            forked = sandbox.fork(checkpoint_id="ckpt-explicit")
        self.assertEqual(forked.template, "ckpt-explicit")
        args, _ = mocked_urlopen.call_args
        req: urllib.request.Request = args[0]
        payload = read_request_body(req)
        self.assertEqual(payload["template"], "ckpt-explicit")

    def test_fork_without_checkpoint_or_history_falls_back_to_template(self) -> None:
        sandbox = self._started(template="my-template")
        fork_fake = FakeResponse(201, {"id": "vm-fork3", "status": "running"})
        with patch("urllib.request.urlopen", return_value=fork_fake):
            forked = sandbox.fork()
        self.assertEqual(forked.template, "my-template")

    def test_sleep_sets_status(self) -> None:
        sandbox = self._started()
        with patch("urllib.request.urlopen", return_value=FakeResponse(200, {})):
            sandbox.sleep()
        self.assertEqual(sandbox.status, "slept")
        self.assertTrue(sandbox.is_alive)

    def test_sleep_not_started_raises(self) -> None:
        sandbox = make_sandbox()
        with self.assertRaises(ChronoVMError):
            sandbox.sleep()

    def test_wake_restores_running_status(self) -> None:
        sandbox = self._started()
        with patch("urllib.request.urlopen", return_value=FakeResponse(200, {})):
            sandbox.sleep()
        with patch("urllib.request.urlopen", return_value=FakeResponse(200, {})):
            sandbox.wake()
        self.assertEqual(sandbox.status, "running")

    def test_sleep_404_raises_not_found(self) -> None:
        sandbox = self._started()
        err = urllib.error.HTTPError(
            url="x", code=404, msg="Not Found", hdrs=None,  # type: ignore[arg-type]
            fp=io.BytesIO(b""),
        )
        with patch("urllib.request.urlopen", side_effect=err):
            with self.assertRaises(SandboxNotFoundError):
                sandbox.sleep()


if __name__ == "__main__":
    unittest.main()