"""ChronoVM next-generation Agent SDK — zero-dependency, stdlib-only.

Public API::

    from chronovm.client import ChronoVMClient, TracksSandbox, Sandbox, ExecResult
    from chronovm.client import Simulations, RLRollout, GpuBridge, WebSocketPty
    from chronovm.adapters import (
        ADKExecResult, ChronoVMEnvironment, ChronoVMSandboxClient,
        ChronoVMSandboxClientOptions, ChronoVMSandboxSession,
        ChronoVMSandboxSessionState, ClaudeAgentToolkit,
        InspectAISandboxAdapter, OpenAIAgentsToolkit,
        LangGraphSandboxNode, MerkleCheckpoint, TemporalIdempotentActivity,
    )
    from chronovm.compat.e2b import Sandbox as E2BSandbox
    from chronovm.compat.modal import Sandbox as ModalSandbox
    from chronovm.compat.daytona import DaytonaSandbox
"""

from __future__ import annotations

from typing import Final

__version__: Final[str] = "0.4.10"

__all__: list[str] = [
    "__version__",
    "ChronoVMClient",
    "ChronoVM",
    "TracksSandbox",
    "ExecResult",
    "SwarmTask",
    "Sandbox",
    "Simulations",
    "RLRollout",
    "GpuBridge",
    "EdgeClient",
    "WebSocketPty",
    "ChronoVMError",
    "ChronoVMHTTPError",
    "ClaudeAgentToolkit",
    "OpenAIAgentsToolkit",
    "ChronoVMSandboxClient",
    "ChronoVMSandboxClientOptions",
    "ChronoVMSandboxSession",
    "ChronoVMSandboxSessionState",
    "ChronoVMEnvironment",
    "ADKExecResult",
    "LangGraphSandboxNode",
    "MerkleCheckpoint",
    "TemporalIdempotentActivity",
    "InspectAISandboxAdapter",
]

_CLIENT_NAMES: Final[tuple[str, ...]] = (
    "ChronoVMClient", "ChronoVM", "TracksSandbox", "ExecResult", "SwarmTask",
    "Sandbox", "Simulations", "RLRollout", "GpuBridge", "EdgeClient",
    "WebSocketPty", "ChronoVMError", "ChronoVMHTTPError",
)
_ADAPTER_NAMES: Final[tuple[str, ...]] = (
    "ADKExecResult", "ChronoVMEnvironment", "ChronoVMSandboxClient",
    "ChronoVMSandboxClientOptions", "ChronoVMSandboxSession",
    "ChronoVMSandboxSessionState", "ClaudeAgentToolkit", "OpenAIAgentsToolkit",
    "LangGraphSandboxNode", "MerkleCheckpoint", "TemporalIdempotentActivity",
    "InspectAISandboxAdapter",
)


def __getattr__(name: str) -> object:
    if name in _CLIENT_NAMES:
        from chronovm.client import (
            ChronoVMClient, TracksSandbox, ExecResult, SwarmTask,
            Sandbox, Simulations, RLRollout, GpuBridge, EdgeClient,
            WebSocketPty, ChronoVMError, ChronoVMHTTPError,
        )
        return {
            "ChronoVMClient": ChronoVMClient,
            "ChronoVM": ChronoVMClient,
            "TracksSandbox": TracksSandbox,
            "ExecResult": ExecResult,
            "SwarmTask": SwarmTask,
            "Sandbox": Sandbox,
            "Simulations": Simulations,
            "RLRollout": RLRollout,
            "GpuBridge": GpuBridge,
            "EdgeClient": EdgeClient,
            "WebSocketPty": WebSocketPty,
            "ChronoVMError": ChronoVMError,
            "ChronoVMHTTPError": ChronoVMHTTPError,
        }[name]
    if name in _ADAPTER_NAMES:
        from chronovm.adapters import (
            ADKExecResult, ChronoVMEnvironment, ChronoVMSandboxClient,
            ChronoVMSandboxClientOptions, ChronoVMSandboxSession,
            ChronoVMSandboxSessionState, ClaudeAgentToolkit, OpenAIAgentsToolkit,
            LangGraphSandboxNode, MerkleCheckpoint, TemporalIdempotentActivity,
            InspectAISandboxAdapter,
        )
        return {
            "ADKExecResult": ADKExecResult,
            "ChronoVMEnvironment": ChronoVMEnvironment,
            "ChronoVMSandboxClient": ChronoVMSandboxClient,
            "ChronoVMSandboxClientOptions": ChronoVMSandboxClientOptions,
            "ChronoVMSandboxSession": ChronoVMSandboxSession,
            "ChronoVMSandboxSessionState": ChronoVMSandboxSessionState,
            "ClaudeAgentToolkit": ClaudeAgentToolkit,
            "OpenAIAgentsToolkit": OpenAIAgentsToolkit,
            "LangGraphSandboxNode": LangGraphSandboxNode,
            "MerkleCheckpoint": MerkleCheckpoint,
            "TemporalIdempotentActivity": TemporalIdempotentActivity,
            "InspectAISandboxAdapter": InspectAISandboxAdapter,
        }[name]
    raise AttributeError(f"module 'chronovm' has no attribute {name!r}")