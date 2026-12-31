"""ChronoVM drop-in AI agent framework adapters (v0.4).

Each adapter is schema + dispatcher pairs: hand the schemas to the
framework's tool registry, route each tool use through ``handle_tool_use`` /
``dispatch``. Zero dependencies — the framework SDKs are never imported.

Adapters::

    ClaudeAgentToolkit    — Anthropic tool-use schemas (Tier 0 Wasm, Tier 1 KVM, ChronoGate)
    OpenAIAgentsToolkit   — OpenAI function tools (idempotent exec + auto-sleep)
    ChronoVMSandboxClient — OpenAI Agents SDK external sandbox provider (SandboxRunConfig)
    ChronoVMEnvironment   — Google ADK async BaseEnvironment adapter (EnvironmentToolset / ParallelAgent)
    LangGraphSandboxNode  — LangGraph tool wrappers + Merkle checkpoint/fork state
    TemporalIdempotentActivity — deterministic workflow/activity idempotency keys
    InspectAISandboxAdapter — Inspect AI SandboxEnvironment lifecycle + CoW fork
"""

from __future__ import annotations

from chronovm.adapters.claude import ClaudeAgentToolkit
from chronovm.adapters.dspy_interpreter import ChronoVMDSPyInterpreter
from chronovm.adapters.google_adk import ADKExecResult, ChronoVMEnvironment
from chronovm.adapters.inspect_ai import InspectAISandboxAdapter
from chronovm.adapters.langgraph import LangGraphSandboxNode, MerkleCheckpoint
from chronovm.adapters.openai_agents import OpenAIAgentsToolkit
from chronovm.adapters.openai_agents_sandbox import (
    ChronoVMSandboxClient,
    ChronoVMSandboxClientOptions,
    ChronoVMSandboxSession,
    ChronoVMSandboxSessionState,
)
from chronovm.adapters.temporal import TemporalIdempotentActivity

__all__: list[str] = [
    "ADKExecResult",
    "ChronoVMEnvironment",
    "ChronoVMDSPyInterpreter",
    "ChronoVMSandboxClient",
    "ChronoVMSandboxClientOptions",
    "ChronoVMSandboxSession",
    "ChronoVMSandboxSessionState",
    "ClaudeAgentToolkit",
    "InspectAISandboxAdapter",
    "OpenAIAgentsToolkit",
    "LangGraphSandboxNode",
    "MerkleCheckpoint",
    "TemporalIdempotentActivity",
]