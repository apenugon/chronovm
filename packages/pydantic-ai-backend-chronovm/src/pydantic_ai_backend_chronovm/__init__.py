# Copyright 2026 ChronoVM Contributors
# SPDX-License-Identifier: Apache-2.0

"""ChronoVMSandbox: a `pydantic-ai-backend` backend over ChronoVM bare-metal KVM microVMs.

Implements the same lifecycle + command surface as
``vstorm-co/pydantic-ai-backend``'s sandbox backends (`CommandRunner` from
``protocol.py`, and the `execute`/`read`/`write`/`edit`/`glob_info`/`grep_raw`/
`ls_info`/`start`/`stop` surface its `DockerSandbox` and `KubernetesPodSandbox`
expose), plus ChronoVM-native ``checkpoint``/``fork``/``sleep``/``wake``.

Backed by the ChronoVM Edge REST API (``https://chronovm.com/edge/v1/sandboxes``)
using only the standard library, matching
``packages/opensandbox-chronovm/src/opensandbox_chronovm/backend.py``.

Zero runtime dependencies; see issue vstorm-co/pydantic-ai-backend#201.
"""

from pydantic_ai_backend_chronovm.sandbox import (
    ChronoVMError,
    ChronoVMSandbox,
    EditResult,
    ExecuteResponse,
    FileInfo,
    GrepMatch,
    WriteResult,
)

__all__ = [
    "ChronoVMError",
    "ChronoVMSandbox",
    "EditResult",
    "ExecuteResponse",
    "FileInfo",
    "GrepMatch",
    "WriteResult",
]

__version__ = "0.1.0"