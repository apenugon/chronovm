# Copyright 2027 ChronoVM Contributors
# SPDX-License-Identifier: Apache-2.0

"""ChronoVM-backed CodeAct provider and ``execute_code`` tool.

This package aligns its public surface with Microsoft Agent Framework's
CodeAct design (``docs/features/code_act/python-implementation.md``) while
executing generated Python inside ChronoVM bare-metal AMD Zen 5 Linux 6.12
KVM microVMs, reached over the ChronoVM Edge REST API.

Public names:

- :class:`ChronoVMConfig` — Edge REST connection settings.
- :class:`ChronoVMError` — API/transport failure.
- :class:`CodeExecutionResult` — normalized ``execute_code`` outcome.
- :class:`ChronoVMExecuteCodeTool` — standalone ``execute_code`` tool.
- :class:`ChronoVMCodeActProvider` — ``ContextProvider``-shaped provider.
"""

from __future__ import annotations

from .provider import (
    ApprovalMode,
    ChronoVMCodeActProvider,
    ChronoVMConfig,
    ChronoVMError,
    ChronoVMExecuteCodeTool,
    CodeExecutionResult,
    ExecuteCodeTool,
    RunTool,
    Tool,
)

__version__ = "0.1.0"

__all__ = [
    "ApprovalMode",
    "ChronoVMCodeActProvider",
    "ChronoVMConfig",
    "ChronoVMError",
    "ChronoVMExecuteCodeTool",
    "CodeExecutionResult",
    "ExecuteCodeTool",
    "RunTool",
    "Tool",
    "__version__",
]