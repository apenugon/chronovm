# `rlm-chronovm`

Bare-metal AMD Zen 5 KVM microVM `IsolatedEnv` REPL for [Recursive Language Models (`alexzhang13/rlm`)](https://github.com/alexzhang13/rlm).

## Install

```bash
pip install "git+https://github.com/apenugon/chronovm.git#subdirectory=packages/rlm-chronovm"
```

## Quickstart

```python
from rlm_chronovm import ChronoVMREPL

with ChronoVMREPL(context_payload={"corpus": ["alpha", "beta", "gamma"]}) as env:
    r1 = env.execute_code("n = len(context['corpus'])")
    r2 = env.execute_code("print(f'count={n}')")
    print(r2.stdout)  # count=3
```

## Free API Keys

- **$5 Free Starter Credit (no credit card):** https://chronovm.com/studio?tab=billing&mode=register&utm_source=rlm_chronovm
- **Zero-browser $0.25 Agent Trial Key:** `POST https://chronovm.com/edge/v1/agent/trial`
