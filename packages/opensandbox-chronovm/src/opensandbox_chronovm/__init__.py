# Copyright 2026 ChronoVM Contributors
# SPDX-License-Identifier: Apache-2.0

"""
OpenSandbox ChronoVM backend adapter.

Zero-dependency, strictly typed Python adapter for OpenSandbox backed
by ChronoVM bare-metal KVM microVMs.
"""

from __future__ import annotations

from .backend import (
    ChronoVMBackend,
    ChronoVMError,
    SandboxInfo,
    SandboxNotFoundError,
    ExecResult,
)

__version__ = "0.1.0"

__all__ = [
    "ChronoVMBackend",
    "ChronoVMError",
    "SandboxInfo",
    "SandboxNotFoundError",
    "ExecResult",
]