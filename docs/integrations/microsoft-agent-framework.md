# Microsoft Agent Framework (`microsoft/agent-framework`) + ChronoVM Bare-Metal KVM MicroVMs


**Start in 10 seconds:** [Get Free $5 API Key (1-Click GitHub →)](https://chronovm.com/edge/auth/github/start?utm_source=docs_microsoft_agent_framework) · [Open Studio](https://chronovm.com/studio) · [Builder $29/mo (8 VMs · $30 credit)](https://chronovm.com/builder?utm_source=docs_microsoft_agent_framework) · [Pro $149/mo (32 VMs · $150 credit · GPU)](https://chronovm.com/pro?utm_source=docs_microsoft_agent_framework) · [Cost Calculator](https://chronovm.com/?view=calculator)

Run **[Microsoft Agent Framework (`microsoft/agent-framework`)](https://github.com/microsoft/agent-framework)** CodeAct Python sessions inside **bare-metal AMD Zen 5 Linux 6.12 KVM microVMs** from any OS (including macOS Apple Silicon, Linux, Windows, Python 3.10–3.14+, CI, and serverless) — with persistent session state, live Merkle CoW `snapshot()` / `fork()`, and **`$0/hr` idle `sleep()` / `wake()`**.

## 1-Minute Setup

Claim a free Starter API key (**`$5` credit, ~330 active VM hours, no card required**) at [chronovm.com/studio](https://chronovm.com/studio?tab=billing&mode=register&utm_source=ms_agent_framework).

Install our zero-dependency, `mypy --strict` Python CodeAct provider aligned with `docs/features/code_act/python-implementation.md` ([`packages/agent-framework-chronovm`](https://github.com/apenugon/chronovm/tree/main/packages/agent-framework-chronovm), `46/46` unit tests + live E2E PASS: `214.3 ms` first call, `70.7 ms` stateful reuse, `74.2 ms` Merkle snapshot):

```bash
pip install agent-framework-chronovm
```

```python
from agent_framework_chronovm import ChronoVMCodeActProvider, ChronoVMConfig

with ChronoVMCodeActProvider(
    config=ChronoVMConfig(vcpus=4, memory_mb=2048),
    template="coding-agent",
) as provider:
    r1 = provider.execute_code("import platform, os; print(platform.release(), os.cpu_count())")
    print(r1.stdout)

    # Persistent VM state across CodeAct turns + Merkle CoW snapshot + $0/hr sleep/wake
    ckpt_id = provider.snapshot()
    provider.sleep()
    provider.wake()
```

## Links

- **PyPI Package (`v0.1.0`):** [pypi.org/project/agent-framework-chronovm](https://pypi.org/project/agent-framework-chronovm/)
- **Adapter Source (`packages/agent-framework-chronovm`):** [github.com/apenugon/chronovm/tree/main/packages/agent-framework-chronovm](https://github.com/apenugon/chronovm/tree/main/packages/agent-framework-chronovm)
- **Upstream Proposal:** [microsoft/agent-framework#11011](https://github.com/microsoft/agent-framework/issues/11011)
- **Free Starter (`$5` credit, no card):** [chronovm.com/studio](https://chronovm.com/studio?tab=billing&mode=register&utm_source=ms_agent_framework)
- **Remote MCP Docs:** [chronovm.com/docs/mcp](https://chronovm.com/docs/mcp)
