# ChronoVM Framework Integration Guides (30 Ecosystems · 137 CI-Verified Adapters)

Connect any Python, TypeScript, or Rust agent framework to bare-metal AMD Zen 5 KVM microVMs via **`pip install chronovm`** (`v0.4.10`), **`npm install chronovm`** (`v0.4.11`), **Official Rust Edition 2024 SDK ([`sdk/rust`](../../sdk/rust/))**, **`nix run github:apenugon/chronovm`**, or zero-install Remote Streamable HTTP MCP (**`https://chronovm.com/mcp`**).

> **Public Third-Party Proof ([Jan 2 Run #53296736095](https://github.com/apenugon/chronovm/actions/runs/53296736095) · [#53283483023](https://github.com/apenugon/chronovm/actions/runs/53283483023) · [#53269095874](https://github.com/apenugon/chronovm/actions/runs/53269095874)):** `12.47 ms` median (`9.76 ms` min!) Single TTI (`5/5 PASS`) · `29.98 ms` `10×` Burst (`142.08 ms` wall) · `7.44 ms` Merkle CoW Checkpoint · `11.45 ms` Live CoW Fork · `0.064 ms` pre-warmed Live Desktop (`desktop-agent`) · `32-vCPU` SMP in `42.59 ms` · `7/7` Conformance & REST CRUD PASS · `17` MCP tools & `39` live resources (`io.github.apenugon/chronovm@0.4.22`) · **137 CI-verified adapters (86 pure-Rust + DSH bundle · 20 npm · 9 PyPI) + Official Rust Edition 2024 SDK**.

| Framework | Guide | Live Web Route | Runnable Cookbook |
|---|---|---|---|
| **Browser-Use, Playwright & Stagehand** | [browser-use.md](./browser-use.md) | [/docs/browser-use](https://chronovm.com/docs/browser-use) | [Cookbook #11](../../examples/browser-use-swarm/) |
| **Claude Agent SDK & OpenAI Codex** | [claude-agent-sdk.md](./claude-agent-sdk.md) | [/docs/claude-agent-sdk](https://chronovm.com/docs/claude-agent-sdk) | [Cookbook #1](../../examples/claude-code-agent-swarm/) |
| **OpenAI Codex CLI (Native MCP)** | [codex.md](./codex.md) | [/docs/codex](https://chronovm.com/docs/codex) | [MCP Quickstart](../mcp.md) |
| **Flowise (`Custom MCP` Streamable HTTP)** | [flowise.md](./flowise.md) | [/docs/flowise](https://chronovm.com/docs/flowise) | [MCP Quickstart](../mcp.md) |
| **Google Genkit (`@genkit-ai/mcp` + `genkitx-chronovm`)** | [genkit.md](./genkit.md) | [/docs/genkit](https://chronovm.com/docs/genkit) | [packages/genkit-chronovm](../../packages/genkit-chronovm/) |
| **Pi Coding Agent (`earendil-works/pi`)** | [pi.md](./pi.md) | [/docs/pi](https://chronovm.com/docs/pi) | [packages/pi-chronovm-sandbox](../../packages/pi-chronovm-sandbox/) |
| **Rig (`0xPlaygrounds/rig`, Pure Rust)** | [rig.md](./rig.md) | [/docs/rig](https://chronovm.com/docs/rig) | [packages/rig-remote-chronovm](../../packages/rig-remote-chronovm/) |
| **ZeroClaw (`zeroclaw-labs/zeroclaw`, Pure Rust)** | [zeroclaw.md](./zeroclaw.md) | [/docs/zeroclaw](https://chronovm.com/docs/zeroclaw) | [packages/zeroclaw-chronovm](../../packages/zeroclaw-chronovm/) |
| **Future AGI Omega (`future-agi/omega`)** | [omega.md](./omega.md) | [/docs/omega](https://chronovm.com/docs/omega) | [packages/omega-sandbox-chronovm](../../packages/omega-sandbox-chronovm/) |
| **OpenSandbox (`opensandbox-group/OpenSandbox`)** | [opensandbox.md](./opensandbox.md) | [/docs/opensandbox](https://chronovm.com/docs/opensandbox) | [RFC #4482](https://github.com/opensandbox-group/OpenSandbox/issues/4482) |
| **Sim Studio (`simstudioai/sim`)** | — | [/docs/sim-studio](https://chronovm.com/docs/sim-studio) | [packages/sim-sandbox-chronovm](../../packages/sim-sandbox-chronovm/) |
| **Microsoft Agent Framework (`agent-framework-chronovm`)** | — | [/docs/microsoft-agent-framework](https://chronovm.com/docs/microsoft-agent-framework) | [packages/agent-framework-chronovm](../../packages/agent-framework-chronovm/) |
| **DSPy (`ChronoVMDSPyInterpreter`)** | — | [/docs/dspy](https://chronovm.com/docs/dspy) | [Cookbook #15](../../examples/llamaindex-dspy-swarm/) |
| **PraisonAI (`praisonai-chronovm` — Official Plugin)** | — | [/docs/mcp](https://chronovm.com/docs/mcp) | [packages/praisonai-chronovm](../../packages/praisonai-chronovm/) |
| **OpenClaw (`registerSandboxBackend`)** | [openclaw.md](./openclaw.md) | [/docs/mcp](https://chronovm.com/docs/mcp) | [packages/openclaw-sandbox-chronovm](../../packages/openclaw-sandbox-chronovm/) |
| **Sandcastle (`@ai-hero/sandcastle`)** | [sandcastle.md](./sandcastle.md) | [/docs/sandcastle](https://chronovm.com/docs/sandcastle) | [packages/sandcastle-chronovm](../../packages/sandcastle-chronovm/) |
| **HuggingFace `smolagents`** | [smolagents.md](./smolagents.md) | [/docs/smolagents](https://chronovm.com/docs/smolagents) | [Cookbook #12](../../examples/huggingface-smolagents-swarm/) |
| **OpenHands & SWE-Agent** | [openhands.md](./openhands.md) | [/docs/openhands](https://chronovm.com/docs/openhands) | [Cookbook #14](../../examples/openhands-swe-swarm/) |
| **LlamaIndex & DSPy** | [llamaindex.md](./llamaindex.md) | [/docs/llamaindex](https://chronovm.com/docs/llamaindex) | [Cookbook #15](../../examples/llamaindex-dspy-swarm/) |
| **Trigger.dev & Inngest (TypeScript)** | [trigger-dev.md](./trigger-dev.md) | [/docs/trigger-dev](https://chronovm.com/docs/trigger-dev) | [Cookbook #13](../../examples/trigger-dev-inngest-swarm/) |
| **LangChain & LangGraph** | [langchain.md](./langchain.md) | [/docs/langchain](https://chronovm.com/docs/langchain) | [Cookbook #3](../../examples/langgraph-merkle-swarm/) |
| **OpenAI Agents SDK** | [openai-agents.md](./openai-agents.md) | [/docs/openai-agents](https://chronovm.com/docs/openai-agents) | [Cookbook #2](../../examples/openai-agents-swarm/) |
| **Pydantic AI** | [pydantic-ai.md](./pydantic-ai.md) | [/docs/pydantic-ai](https://chronovm.com/docs/pydantic-ai) | [Cookbook #9](../../examples/pydantic-ai-swarm/) |
| **CrewAI** | [crewai.md](./crewai.md) | [/docs/crewai](https://chronovm.com/docs/crewai) | [Cookbook #9](../../examples/pydantic-ai-swarm/) |
| **n8n & Dify Workflows (MCP / OpenAPI)** | [n8n.md](./n8n.md) | [/docs/n8n](https://chronovm.com/docs/n8n) | [Cookbook #17](../../examples/n8n-dify-swarm/) |
| **Vercel AI SDK & Next.js (TypeScript)** | [vercel-ai.md](./vercel-ai.md) | [/docs/vercel-ai](https://chronovm.com/docs/vercel-ai) | [Cookbook #4](../../examples/vercel-ai-swarm/) |
| **Mastra (TypeScript)** | [mastra.md](./mastra.md) | [/docs/mastra](https://chronovm.com/docs/mastra) | [Cookbook #4](../../examples/vercel-ai-swarm/) |
| **Inspect AI & Harbor (Evals)** | [inspect-ai.md](./inspect-ai.md) | [/docs/inspect-ai](https://chronovm.com/docs/inspect-ai) | [Cookbook #8](../../examples/rlvr-swe-bench-swarm/) |
| **AutoGen (AG2)** | [autogen.md](./autogen.md) | [/docs/autogen](https://chronovm.com/docs/autogen) | [Cookbook #6](../../examples/agent-swarm-3way-merge/) |
| **Google ADK** | [google-adk.md](./google-adk.md) | [/docs/google-adk](https://chronovm.com/docs/google-adk) | [MCP Quickstart](../mcp.md) |
| **Agno** | [agno.md](./agno.md) | [/docs/agno](https://chronovm.com/docs/agno) | [MCP Quickstart](../mcp.md) |
| **AWS Strands Agents** | [strands.md](./strands.md) | [/docs/strands](https://chronovm.com/docs/strands) | [MCP Quickstart](../mcp.md) |

- **Start Free (`$5` credit, no card · unlimited team seats · hard HTTP 402 spend caps):** [chronovm.com/studio](https://chronovm.com/studio?tab=billing&mode=register) · [Interactive Cost Calculator](https://chronovm.com/?view=calculator)
- **Builder (`$29/mo` · `$30` credit · 8 VMs):** [chronovm.com/builder](https://chronovm.com/builder) · **Pro (`$149/mo` · `$150` credit · 32 VMs · 32-vCPU burst · GPU):** [chronovm.com/pro](https://chronovm.com/pro)
- **Founding Swarm Partners (`$500` free Pro credits):** [chronovm.com/partners](https://chronovm.com/partners)
