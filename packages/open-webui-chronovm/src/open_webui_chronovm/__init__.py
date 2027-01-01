# Copyright 2026 ChronoVM Contributors
# SPDX-License-Identifier: Apache-2.0

"""
open-webui-chronovm
===================

An Open WebUI Tool & Code Execution integration backed by ChronoVM bare-metal
AMD Zen 5 / Linux 6.12 KVM microVMs. Stdlib-only at runtime; strictly typed.

Typical import::

    from open_webui_chronovm import Tools, ChronoVMBackend

``Tools`` is the Open WebUI community-tool class (nested ``Valves`` + async
tool methods); ``ChronoVMBackend`` is the typed ChronoVM Edge REST client.
"""

from __future__ import annotations

from .tool import (
    ChronoVMBackend,
    ChronoVMError,
    EventEmitter,
    ExecResult,
    SandboxInfo,
    SandboxNotFoundError,
    Tools,
    Valves,
    __version__,
)

__all__ = [
    "ChronoVMBackend",
    "ChronoVMError",
    "EventEmitter",
    "ExecResult",
    "SandboxInfo",
    "SandboxNotFoundError",
    "Tools",
    "Valves",
    "__version__",
]