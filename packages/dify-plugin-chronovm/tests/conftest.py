"""Dify plugin stubs for local testing.

This module provides minimal implementations of dify_plugin classes
so that tests can run standalone without the full dify_plugin package.
"""

from __future__ import annotations

import sys
from collections.abc import Generator
from typing import Any


class DifyPluginEnv:
    """Environment configuration."""

    def __init__(self, MAX_REQUEST_TIMEOUT: int = 60) -> None:
        self.MAX_REQUEST_TIMEOUT = MAX_REQUEST_TIMEOUT


class Plugin:
    """Main plugin class."""

    def __init__(self, env: DifyPluginEnv) -> None:
        self.env = env

    def run(self) -> None:
        """Run the plugin server."""
        pass


class Tool:
    """Base class for tools."""

    def __init__(self) -> None:
        self.runtime = MockRuntime()

    def _invoke(self, tool_parameters: dict[str, Any]) -> Generator[ToolInvokeMessage]:
        """Invoke the tool. Must be implemented by subclasses."""
        raise NotImplementedError

    def create_text_message(self, text: str) -> ToolInvokeMessage:
        """Create a text message."""
        return ToolInvokeMessage(type="text", text=text)

    def create_json_message(self, data: dict[str, Any]) -> ToolInvokeMessage:
        """Create a JSON message."""
        return ToolInvokeMessage(type="json", data=data)


class ToolProvider:
    """Base class for providers."""

    def _validate_credentials(self, credentials: dict[str, Any]) -> None:
        """Validate provider credentials."""
        pass


class MockRuntime:
    """Mock runtime with credentials."""

    def __init__(self) -> None:
        self.credentials: dict[str, Any] = {}


class ToolInvokeMessage:
    """Tool invocation message."""

    def __init__(self, type: str, text: str = "", data: dict[str, Any] | None = None) -> None:
        self.type = type
        self.text = text
        self.data = data


class ToolProviderCredentialValidationError(Exception):
    """Credential validation error."""

    pass


class ToolInvokeMessage:
    """Tool invocation message."""

    def __init__(self, type: str, text: str = "", data: dict[str, Any] | None = None) -> None:
        self.type = type
        self.text = text
        self.data = data


# Inject stubs into sys.modules if dify_plugin is not available
if "dify_plugin" not in sys.modules:
    sys.modules["dify_plugin"] = sys.modules[__name__]

    errors_module = type(sys)("dify_plugin.errors")
    tool_module = type(sys)("dify_plugin.errors.tool")
    tool_module.ToolProviderCredentialValidationError = ToolProviderCredentialValidationError
    errors_module.tool = tool_module
    sys.modules["dify_plugin.errors"] = errors_module
    sys.modules["dify_plugin.errors.tool"] = tool_module

    entities_module = type(sys)("dify_plugin.entities")
    tool_entities = type(sys)("dify_plugin.entities.tool")
    tool_entities.ToolInvokeMessage = ToolInvokeMessage
    entities_module.tool = tool_entities
    sys.modules["dify_plugin.entities"] = entities_module
    sys.modules["dify_plugin.entities.tool"] = tool_entities