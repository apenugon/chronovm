"""Unit tests for ChronoVM Dify Plugin with mocked HTTP."""

from __future__ import annotations

import json
import sys
import unittest
from collections.abc import Generator
from pathlib import Path
from typing import Any
from unittest.mock import MagicMock, Mock, patch
from urllib.error import HTTPError, URLError
from urllib.request import Request

# Add parent to path so we can import our plugin modules
sys.path.insert(0, str(Path(__file__).parent.parent))
sys.path.insert(0, str(Path(__file__).parent))

# Load dify_plugin stubs by importing it directly (it self-injects into sys.modules)
import dify_plugin_stubs

# Now we can import our modules (they will find dify_plugin in sys.modules)
import chronovm_client
import provider.chronovm
import tools.run_code
import tools.create_sandbox
import tools.exec_command
import tools.manage_sandbox


class TestChronoVMClient(unittest.TestCase):
    """Test the ChronoVM API client."""

    def setUp(self) -> None:
        """Set up test fixtures."""
        from chronovm_client import ChronoVMError, _request, create_sandbox, exec_command

        self.base_url = "https://chronovm.com"
        self.api_key = "test-key-12345"
        self._request = _request
        self.create_sandbox = create_sandbox
        self.exec_command = exec_command
        self.ChronoVMError = ChronoVMError

    @patch("chronovm_client.urlopen")
    def test_request_success(self, mock_urlopen: Mock) -> None:
        """Test successful API request."""
        mock_response = MagicMock()
        mock_response.read.return_value = json.dumps({"ok": True, "data": "test"}).encode()
        mock_response.__enter__.return_value = mock_response
        mock_urlopen.return_value = mock_response

        result = chronovm_client._request("GET", "https://chronovm.com/edge/v1/sandboxes", self.api_key)

        self.assertEqual(result, {"ok": True, "data": "test"})
        mock_urlopen.assert_called_once()
        call_args = mock_urlopen.call_args[0]
        req = call_args[0]
        self.assertIsInstance(req, Request)
        self.assertEqual(req.get_method(), "GET")
        self.assertEqual(req.get_header("Authorization"), f"Bearer {self.api_key}")

    @patch("chronovm_client.urlopen")
    def test_request_401(self, mock_urlopen: Mock) -> None:
        """Test 401 error handling."""
        mock_urlopen.side_effect = HTTPError(
            "https://chronovm.com/test", 401, "Unauthorized", {}, None
        )

        with self.assertRaises(self.ChronoVMError) as ctx:
            chronovm_client._request("GET", "https://chronovm.com/test", self.api_key)

        self.assertIn("API key rejected", str(ctx.exception))

    @patch("chronovm_client.urlopen")
    def test_request_429(self, mock_urlopen: Mock) -> None:
        """Test 429 rate limit error handling."""
        mock_urlopen.side_effect = HTTPError(
            "https://chronovm.com/test", 429, "Rate limit", {}, None
        )

        with self.assertRaises(self.ChronoVMError) as ctx:
            chronovm_client._request("GET", "https://chronovm.com/test", self.api_key)

        self.assertIn("Rate limit", str(ctx.exception))

    @patch("chronovm_client.urlopen")
    def test_request_url_error(self, mock_urlopen: Mock) -> None:
        """Test network error handling."""
        mock_urlopen.side_effect = URLError("Connection refused")

        with self.assertRaises(self.ChronoVMError) as ctx:
            chronovm_client._request("GET", "https://chronovm.com/test", self.api_key)

        self.assertIn("Could not reach ChronoVM", str(ctx.exception))

    @patch("chronovm_client.urlopen")
    def test_create_sandbox(self, mock_urlopen: Mock) -> None:
        """Test sandbox creation."""
        mock_response = MagicMock()
        mock_response.read.return_value = json.dumps(
            {"vm_id": "vm-test-123", "status": "running"}
        ).encode()
        mock_response.__enter__.return_value = mock_response
        mock_urlopen.return_value = mock_response

        result = chronovm_client.create_sandbox(self.base_url, self.api_key, vcpus=4, memory_mb=4096)

        self.assertEqual(result["vm_id"], "vm-test-123")
        call_args = mock_urlopen.call_args[0]
        req = call_args[0]
        self.assertEqual(req.get_method(), "POST")
        body = json.loads(req.data.decode())
        self.assertEqual(body["vcpus"], 4)
        self.assertEqual(body["mem_mib"], 4096)

    @patch("chronovm_client.urlopen")
    def test_exec_command(self, mock_urlopen: Mock) -> None:
        """Test command execution."""
        mock_response = MagicMock()
        mock_response.read.return_value = json.dumps(
            {
                "daemon": {
                    "clean_stdout": "__CMD_DONE__:0\nHello World",
                    "stderr": "",
                    "exit_code": 0,
                }
            }
        ).encode()
        mock_response.__enter__.return_value = mock_response
        mock_urlopen.return_value = mock_response

        result = chronovm_client.exec_command(self.base_url, self.api_key, "vm-test-123", "echo 'Hello'")

        self.assertEqual(result["daemon"]["exit_code"], 0)
        call_args = mock_urlopen.call_args[0]
        req = call_args[0]
        body = json.loads(req.data.decode())
        self.assertEqual(body["command"], "echo 'Hello'")


class MockToolContext:
    """Mock Dify plugin Tool runtime context."""

    def __init__(self, credentials: dict[str, Any] | None = None) -> None:
        self.credentials = credentials or {}


class MockTool:
    """Mock Dify plugin Tool base class for testing."""

    def __init__(self) -> None:
        self.runtime = MockToolContext()

    def create_text_message(self, text: str) -> MagicMock:
        """Mock text message creation."""
        msg = MagicMock()
        msg.type = "text"
        msg.text = text
        return msg

    def create_json_message(self, data: dict[str, Any]) -> MagicMock:
        """Mock JSON message creation."""
        msg = MagicMock()
        msg.type = "json"
        msg.data = data
        return msg


class TestTools(unittest.TestCase):
    """Test the tool implementations."""

    def setUp(self) -> None:
        """Set up test fixtures."""
        self.base_url = "https://chronovm.com"
        self.api_key = "test-key-12345"

    @patch("tools.run_code.create_sandbox")
    @patch("tools.run_code.exec_command")
    @patch("tools.run_code.delete_sandbox")
    def test_run_code_tool(
        self,
        mock_delete: Mock,
        mock_exec: Mock,
        mock_create: Mock,
    ) -> None:
        """Test the run_code tool."""
        from tools.run_code import RunCodeTool

        mock_create.return_value = {"vm_id": "vm-123"}
        mock_exec.return_value = {
            "daemon": {
                "clean_stdout": "__CMD_DONE__:0\nHello World",
                "stderr": "",
                "exit_code": 0,
            }
        }
        mock_delete.return_value = {"deleted": True}

        tool = RunCodeTool()
        tool.runtime = MockToolContext(
            {"chronovm_api_key": self.api_key, "chronovm_base_url": self.base_url}
        )

        params = {"command": "echo 'Hello World'", "vcpus": 2, "memory_mb": 2048}
        results = list(tool._invoke(params))

        self.assertTrue(len(results) >= 2)
        text_msg = results[0]
        self.assertIn("Exit code: 0", text_msg.text)
        self.assertIn("Hello World", text_msg.text)

        json_msg = results[1]
        self.assertEqual(json_msg.data["exit_code"], 0)
        self.assertEqual(json_msg.data["vm_id"], "vm-123")

        mock_create.assert_called_once()
        mock_exec.assert_called_once()
        mock_delete.assert_called_once()

    @patch("tools.run_code.create_sandbox")
    @patch("tools.run_code.exec_command")
    @patch("tools.run_code.delete_sandbox")
    def test_run_code_cleanup_on_error(
        self,
        mock_delete: Mock,
        mock_exec: Mock,
        mock_create: Mock,
    ) -> None:
        """Test that run_code cleans up even if exec fails."""
        from tools.run_code import RunCodeTool

        mock_create.return_value = {"vm_id": "vm-123"}
        mock_exec.side_effect = chronovm_client.ChronoVMError("Network error")
        mock_delete.return_value = {"deleted": True}

        tool = RunCodeTool()
        tool.runtime = MockToolContext(
            {"chronovm_api_key": self.api_key, "chronovm_base_url": self.base_url}
        )

        params = {"command": "echo test"}
        results = list(tool._invoke(params))

        # Should still have attempted deletion
        mock_delete.assert_called_once_with(self.base_url, self.api_key, "vm-123")
        
        # Should have an error message
        self.assertTrue(len(results) >= 1)
        self.assertIn("Error:", results[0].text)

    @patch("tools.create_sandbox.create_sandbox")
    def test_create_sandbox_tool(self, mock_create: Mock) -> None:
        """Test the create_sandbox tool."""
        from tools.create_sandbox import CreateSandboxTool

        mock_create.return_value = {"vm_id": "vm-456", "status": "running"}

        tool = CreateSandboxTool()
        tool.runtime = MockToolContext(
            {"chronovm_api_key": self.api_key, "chronovm_base_url": self.base_url}
        )

        params = {"vcpus": 4, "memory_mb": 4096}
        results = list(tool._invoke(params))

        self.assertTrue(len(results) >= 2)
        text_msg = results[0]
        self.assertIn("vm-456", text_msg.text)

        json_msg = results[1]
        self.assertEqual(json_msg.data["vm_id"], "vm-456")

    @patch("tools.exec_command.exec_command")
    def test_exec_command_tool(self, mock_exec: Mock) -> None:
        """Test the exec_command tool."""
        from tools.exec_command import ExecCommandTool

        mock_exec.return_value = {
            "daemon": {
                "clean_stdout": "__CMD_DONE__:0\nls output",
                "stderr": "",
                "exit_code": 0,
            }
        }

        tool = ExecCommandTool()
        tool.runtime = MockToolContext(
            {"chronovm_api_key": self.api_key, "chronovm_base_url": self.base_url}
        )

        params = {"vm_id": "vm-789", "command": "ls"}
        results = list(tool._invoke(params))

        self.assertTrue(len(results) >= 2)
        text_msg = results[0]
        self.assertIn("Exit code: 0", text_msg.text)

        json_msg = results[1]
        self.assertEqual(json_msg.data["exit_code"], 0)
        self.assertEqual(json_msg.data["vm_id"], "vm-789")

    @patch("tools.manage_sandbox.checkpoint_sandbox")
    def test_manage_sandbox_checkpoint(self, mock_checkpoint: Mock) -> None:
        """Test checkpoint action."""
        from tools.manage_sandbox import ManageSandboxTool

        mock_checkpoint.return_value = {"checkpoint_id": "ckpt-123"}

        tool = ManageSandboxTool()
        tool.runtime = MockToolContext(
            {"chronovm_api_key": self.api_key, "chronovm_base_url": self.base_url}
        )

        params = {"vm_id": "vm-test", "action": "checkpoint", "checkpoint_name": "my-snapshot"}
        results = list(tool._invoke(params))

        text_msg = results[0]
        self.assertIn("Checkpoint created", text_msg.text)

        mock_checkpoint.assert_called_once()

    @patch("tools.manage_sandbox.sleep_sandbox")
    def test_manage_sandbox_sleep(self, mock_sleep: Mock) -> None:
        """Test sleep action."""
        from tools.manage_sandbox import ManageSandboxTool

        mock_sleep.return_value = {"status": "sleeping"}

        tool = ManageSandboxTool()
        tool.runtime = MockToolContext(
            {"chronovm_api_key": self.api_key, "chronovm_base_url": self.base_url}
        )

        params = {"vm_id": "vm-test", "action": "sleep"}
        results = list(tool._invoke(params))

        text_msg = results[0]
        self.assertIn("sleeping", text_msg.text)

    @patch("tools.manage_sandbox.delete_sandbox")
    def test_manage_sandbox_delete(self, mock_delete: Mock) -> None:
        """Test delete action."""
        from tools.manage_sandbox import ManageSandboxTool

        mock_delete.return_value = {"deleted": True}

        tool = ManageSandboxTool()
        tool.runtime = MockToolContext(
            {"chronovm_api_key": self.api_key, "chronovm_base_url": self.base_url}
        )

        params = {"vm_id": "vm-test", "action": "delete"}
        results = list(tool._invoke(params))

        text_msg = results[0]
        self.assertIn("deleted", text_msg.text)

        json_msg = results[1]
        self.assertTrue(json_msg.data["deleted"])


class TestProvider(unittest.TestCase):
    """Test the provider credential validation."""

    @patch("provider.chronovm._request")
    def test_validate_credentials_success(self, mock_request: Mock) -> None:
        """Test successful credential validation."""
        from dify_plugin.errors.tool import ToolProviderCredentialValidationError

        from provider.chronovm import ChronoVMProvider

        mock_request.return_value = {"sandboxes": []}

        provider = ChronoVMProvider()
        provider._validate_credentials(
            {"chronovm_api_key": "test-key", "chronovm_base_url": "https://chronovm.com"}
        )

        mock_request.assert_called_once()

    @patch("provider.chronovm._request")
    def test_validate_credentials_failure(self, mock_request: Mock) -> None:
        """Test failed credential validation."""
        from dify_plugin.errors.tool import ToolProviderCredentialValidationError

        from chronovm_client import ChronoVMError
        from provider.chronovm import ChronoVMProvider

        mock_request.side_effect = ChronoVMError("API key rejected")

        provider = ChronoVMProvider()

        with self.assertRaises(ToolProviderCredentialValidationError):
            provider._validate_credentials({"chronovm_api_key": "bad-key"})


if __name__ == "__main__":
    unittest.main()