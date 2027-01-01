# Copyright 2026 ChronoVM Contributors
#
# Licensed under the Apache License, Version 2.0 (the "License");
# you may not use this file except in compliance with the License.
# You may obtain a copy of the License at
#
#     http://www.apache.org/licenses/LICENSE-2.0
#
# Unless required by applicable law or agreed to in writing, software
# distributed under the License is distributed on an "AS IS" BASIS,
# WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
# See the License for the specific language governing permissions and
# limitations under the License.

"""
Unit tests for OpenSandbox ChronoVM backend adapter.

Tests all lifecycle operations with mocked HTTP transport.
"""

from __future__ import annotations

import json
import unittest
from typing import Any, Dict, Optional, Tuple
from unittest.mock import Mock, patch, MagicMock
from urllib.request import Request

from opensandbox_chronovm import (
    ChronoVMBackend,
    ChronoVMError,
    SandboxInfo,
    SandboxNotFoundError,
    ExecResult,
)


class MockResponse:
    """Mock HTTP response for testing."""
    
    def __init__(
        self,
        status: int,
        body: Optional[Dict[str, Any]] = None,
    ) -> None:
        self.status = status
        self._body = body or {}
    
    def read(self) -> bytes:
        return json.dumps(self._body).encode("utf-8")
    
    def __enter__(self) -> MockResponse:
        return self
    
    def __exit__(self, *args: Any) -> None:
        pass


class TestChronoVMBackend(unittest.TestCase):
    """Test suite for ChronoVMBackend."""
    
    def setUp(self) -> None:
        self.backend = ChronoVMBackend(
            api_base="https://api.chronovm.test",
            api_key="test-key-12345",
        )
    
    def test_init_strips_trailing_slash(self) -> None:
        backend = ChronoVMBackend(
            api_base="https://api.chronovm.test/",
            api_key="key",
        )
        self.assertEqual(backend.api_base, "https://api.chronovm.test")
    
    @patch("urllib.request.urlopen")
    def test_create_sandbox_with_template(self, mock_urlopen: Mock) -> None:
        expected_response = {
            "id": "sbx-123",
            "status": "running",
            "template": "coding-agent",
            "vcpus": 2,
            "memory_mb": 1024,
            "env": {},
            "created_at": "2025-01-01T00:00:00Z",
            "timeout_secs": 3600,
        }
        mock_urlopen.return_value = MockResponse(201, expected_response)
        
        result = self.backend.create_sandbox(
            template="coding-agent",
            vcpus=2,
            memory_mb=1024,
        )
        
        self.assertIsInstance(result, SandboxInfo)
        self.assertEqual(result.id, "sbx-123")
        self.assertEqual(result.template, "coding-agent")
        self.assertEqual(result.vcpus, 2)
        self.assertEqual(result.memory_mb, 1024)
    
    @patch("urllib.request.urlopen")
    def test_create_sandbox_with_oci_image(self, mock_urlopen: Mock) -> None:
        expected_response = {
            "id": "sbx-456",
            "status": "running",
            "template": None,
            "vcpus": 1,
            "memory_mb": 512,
            "env": {"FOO": "bar"},
            "created_at": "2025-01-01T00:00:00Z",
            "timeout_secs": 3600,
        }
        mock_urlopen.return_value = MockResponse(200, expected_response)
        
        result = self.backend.create_sandbox(
            oci_image="python:3.11",
            env={"FOO": "bar"},
        )
        
        self.assertIsInstance(result, SandboxInfo)
        self.assertEqual(result.id, "sbx-456")
        self.assertEqual(result.env, {"FOO": "bar"})
    
    def test_create_sandbox_requires_template_or_image(self) -> None:
        with self.assertRaises(ValueError) as ctx:
            self.backend.create_sandbox()
        
        self.assertIn("template or oci_image", str(ctx.exception))
    
    def test_create_sandbox_validates_vcpus_range(self) -> None:
        with self.assertRaises(ValueError) as ctx:
            self.backend.create_sandbox(template="foo", vcpus=33)
        
        self.assertIn("vcpus must be 1-32", str(ctx.exception))
    
    def test_create_sandbox_validates_memory_range(self) -> None:
        with self.assertRaises(ValueError) as ctx:
            self.backend.create_sandbox(template="foo", memory_mb=64)
        
        self.assertIn("memory_mb must be >= 128", str(ctx.exception))
    
    @patch("urllib.request.urlopen")
    def test_create_sandbox_api_error(self, mock_urlopen: Mock) -> None:
        mock_urlopen.side_effect = Exception("API Error")
        
        # Re-raise the exception since it's not an HTTPError
        with self.assertRaises(Exception):
            self.backend.create_sandbox(template="foo")
    
    @patch("urllib.request.urlopen")
    def test_get_sandbox_found(self, mock_urlopen: Mock) -> None:
        expected_response = {
            "id": "sbx-789",
            "status": "running",
            "template": "test-template",
            "vcpus": 1,
            "memory_mb": 512,
            "env": {},
            "created_at": "2025-01-01T00:00:00Z",
            "timeout_secs": 3600,
        }
        mock_urlopen.return_value = MockResponse(200, expected_response)
        
        result = self.backend.get_sandbox("sbx-789")
        
        self.assertEqual(result.id, "sbx-789")
        self.assertEqual(result.template, "test-template")
    
    @patch("urllib.request.urlopen")
    def test_get_sandbox_not_found(self, mock_urlopen: Mock) -> None:
        mock_urlopen.return_value = MockResponse(404, {"error": "not found"})
        
        with self.assertRaises(SandboxNotFoundError) as ctx:
            self.backend.get_sandbox("missing-sbx")
        
        self.assertIn("missing-sbx", str(ctx.exception))
    
    @patch("urllib.request.urlopen")
    def test_list_sandboxes(self, mock_urlopen: Mock) -> None:
        expected_response = {
            "sandboxes": [
                {
                    "id": "sbx-1",
                    "status": "running",
                    "template": "t1",
                    "vcpus": 1,
                    "memory_mb": 512,
                    "env": {},
                    "created_at": "2025-01-01T00:00:00Z",
                    "timeout_secs": 3600,
                },
                {
                    "id": "sbx-2",
                    "status": "paused",
                    "template": "t2",
                    "vcpus": 2,
                    "memory_mb": 1024,
                    "env": {},
                    "created_at": "2025-01-01T00:00:00Z",
                    "timeout_secs": 3600,
                },
            ]
        }
        mock_urlopen.return_value = MockResponse(200, expected_response)
        
        result = self.backend.list_sandboxes()
        
        self.assertEqual(len(result), 2)
        self.assertEqual(result[0].id, "sbx-1")
        self.assertEqual(result[1].id, "sbx-2")
    
    @patch("urllib.request.urlopen")
    def test_list_sandboxes_with_state_filter(self, mock_urlopen: Mock) -> None:
        expected_response: Dict[str, Any] = {"sandboxes": []}
        mock_urlopen.return_value = MockResponse(200, expected_response)
        
        result = self.backend.list_sandboxes(state="running")
        
        self.assertEqual(len(result), 0)
        # Verify the URL included the state filter
        call_args = mock_urlopen.call_args
        request_obj = call_args[0][0]
        self.assertIn("state=running", request_obj.full_url)
    
    @patch("urllib.request.urlopen")
    def test_exec_command(self, mock_urlopen: Mock) -> None:
        expected_response = {
            "exit_code": 0,
            "stdout": "hello\n",
            "stderr": "",
        }
        mock_urlopen.return_value = MockResponse(200, expected_response)
        
        result = self.backend.exec_command(
            sandbox_id="sbx-123",
            command="echo",
            args=["hello"],
        )
        
        self.assertIsInstance(result, ExecResult)
        self.assertEqual(result.exit_code, 0)
        self.assertEqual(result.stdout, "hello\n")
        self.assertEqual(result.stderr, "")
    
    @patch("urllib.request.urlopen")
    def test_exec_command_with_env(self, mock_urlopen: Mock) -> None:
        expected_response = {
            "exit_code": 0,
            "stdout": "bar\n",
            "stderr": "",
        }
        mock_urlopen.return_value = MockResponse(200, expected_response)
        
        result = self.backend.exec_command(
            sandbox_id="sbx-123",
            command="echo",
            args=["$FOO"],
            env={"FOO": "bar"},
        )
        
        self.assertEqual(result.stdout, "bar\n")
        # Verify env was sent in payload, not in command string
        call_args = mock_urlopen.call_args
        request_obj = call_args[0][0]
        body = json.loads(request_obj.data.decode("utf-8"))
        self.assertIn("env", body)
        self.assertEqual(body["env"], {"FOO": "bar"})
    
    @patch("urllib.request.urlopen")
    def test_exec_command_sandbox_not_found(self, mock_urlopen: Mock) -> None:
        mock_urlopen.return_value = MockResponse(404, {"error": "not found"})
        
        with self.assertRaises(SandboxNotFoundError):
            self.backend.exec_command(sandbox_id="missing", command="echo")
    
    @patch("urllib.request.urlopen")
    def test_pause_sandbox(self, mock_urlopen: Mock) -> None:
        mock_urlopen.return_value = MockResponse(200, {})
        
        self.backend.pause_sandbox("sbx-123")
        
        call_args = mock_urlopen.call_args
        request_obj = call_args[0][0]
        self.assertIn("/sleep", request_obj.full_url)
        self.assertEqual(request_obj.get_method(), "POST")
    
    @patch("urllib.request.urlopen")
    def test_pause_sandbox_not_found(self, mock_urlopen: Mock) -> None:
        mock_urlopen.return_value = MockResponse(404, {})
        
        with self.assertRaises(SandboxNotFoundError):
            self.backend.pause_sandbox("missing")
    
    @patch("urllib.request.urlopen")
    def test_resume_sandbox(self, mock_urlopen: Mock) -> None:
        mock_urlopen.return_value = MockResponse(200, {})
        
        self.backend.resume_sandbox("sbx-123")
        
        call_args = mock_urlopen.call_args
        request_obj = call_args[0][0]
        self.assertIn("/wake", request_obj.full_url)
        self.assertEqual(request_obj.get_method(), "POST")
    
    @patch("urllib.request.urlopen")
    def test_resume_sandbox_not_found(self, mock_urlopen: Mock) -> None:
        mock_urlopen.return_value = MockResponse(404, {})
        
        with self.assertRaises(SandboxNotFoundError):
            self.backend.resume_sandbox("missing")
    
    @patch("urllib.request.urlopen")
    def test_snapshot_sandbox(self, mock_urlopen: Mock) -> None:
        expected_response = {"checkpoint_id": "ckpt-abc123"}
        mock_urlopen.return_value = MockResponse(201, expected_response)
        
        checkpoint_id = self.backend.snapshot_sandbox("sbx-123")
        
        self.assertEqual(checkpoint_id, "ckpt-abc123")
        
        call_args = mock_urlopen.call_args
        request_obj = call_args[0][0]
        self.assertIn("/checkpoint", request_obj.full_url)
    
    @patch("urllib.request.urlopen")
    def test_snapshot_sandbox_not_found(self, mock_urlopen: Mock) -> None:
        mock_urlopen.return_value = MockResponse(404, {})
        
        with self.assertRaises(SandboxNotFoundError):
            self.backend.snapshot_sandbox("missing")
    
    @patch("urllib.request.urlopen")
    def test_snapshot_sandbox_missing_checkpoint_id(self, mock_urlopen: Mock) -> None:
        mock_urlopen.return_value = MockResponse(200, {})
        
        with self.assertRaises(ChronoVMError) as ctx:
            self.backend.snapshot_sandbox("sbx-123")
        
        self.assertIn("checkpoint_id", str(ctx.exception))
    
    @patch("urllib.request.urlopen")
    def test_fork_sandbox(self, mock_urlopen: Mock) -> None:
        expected_response = {
            "id": "sbx-forked",
            "status": "running",
            "template": "ckpt-abc123",
            "vcpus": 2,
            "memory_mb": 1024,
            "env": {},
            "created_at": "2025-01-01T00:00:00Z",
            "timeout_secs": 3600,
        }
        mock_urlopen.return_value = MockResponse(201, expected_response)
        
        result = self.backend.fork_sandbox(
            checkpoint_id="ckpt-abc123",
            vcpus=2,
            memory_mb=1024,
        )
        
        self.assertIsInstance(result, SandboxInfo)
        self.assertEqual(result.id, "sbx-forked")
        self.assertEqual(result.template, "ckpt-abc123")
        
        # Verify template was set to checkpoint_id
        call_args = mock_urlopen.call_args
        request_obj = call_args[0][0]
        body = json.loads(request_obj.data.decode("utf-8"))
        self.assertEqual(body["template"], "ckpt-abc123")
    
    def test_fork_sandbox_validates_vcpus(self) -> None:
        with self.assertRaises(ValueError):
            self.backend.fork_sandbox(checkpoint_id="ckpt", vcpus=0)
    
    def test_fork_sandbox_validates_memory(self) -> None:
        with self.assertRaises(ValueError):
            self.backend.fork_sandbox(checkpoint_id="ckpt", memory_mb=64)
    
    @patch("urllib.request.urlopen")
    def test_delete_sandbox_success(self, mock_urlopen: Mock) -> None:
        mock_urlopen.return_value = MockResponse(200, {})
        
        self.backend.delete_sandbox("sbx-123")
        
        call_args = mock_urlopen.call_args
        request_obj = call_args[0][0]
        self.assertEqual(request_obj.get_method(), "DELETE")
    
    @patch("urllib.request.urlopen")
    def test_delete_sandbox_idempotent_404(self, mock_urlopen: Mock) -> None:
        mock_urlopen.return_value = MockResponse(404, {})
        
        # Should not raise
        self.backend.delete_sandbox("missing")
    
    @patch("urllib.request.urlopen")
    def test_delete_sandbox_other_error(self, mock_urlopen: Mock) -> None:
        mock_urlopen.return_value = MockResponse(500, {"error": "server error"})
        
        with self.assertRaises(ChronoVMError):
            self.backend.delete_sandbox("sbx-123")
    
    @patch("urllib.request.urlopen")
    def test_http_request_format(self, mock_urlopen: Mock) -> None:
        """Verify request includes proper headers and method."""
        expected_response = {
            "id": "sbx-1",
            "status": "running",
            "template": "t1",
            "vcpus": 1,
            "memory_mb": 512,
            "env": {},
            "created_at": "2025-01-01T00:00:00Z",
            "timeout_secs": 3600,
        }
        mock_urlopen.return_value = MockResponse(200, expected_response)
        
        self.backend.get_sandbox("sbx-1")
        
        call_args = mock_urlopen.call_args
        request_obj = call_args[0][0]
        
        self.assertEqual(
            request_obj.get_header("Authorization"),
            "Bearer test-key-12345",
        )
        self.assertEqual(
            request_obj.get_header("Content-type"),
            "application/json",
        )


if __name__ == "__main__":
    unittest.main()