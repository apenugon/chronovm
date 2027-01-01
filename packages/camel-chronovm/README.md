# `camel-chronovm`

Typed, `mypy --strict`, zero-dependency [CAMEL-AI](https://github.com/camel-ai/camel) `BaseInterpreter` implementation (`ChronoVMInterpreter`) powered by [ChronoVM](https://chronovm.com) bare-metal AMD Zen 5 Linux 6.12 KVM microVMs.

## Quickstart
Get a free `$5` starter API key (no card) at [chronovm.com/studio](https://chronovm.com/studio?tab=billing&mode=register&utm_source=github&utm_medium=package&utm_campaign=camel_chronovm), or mint a zero-browser 24h `$0.25` agent trial key via `POST https://chronovm.com/edge/v1/agent/trial`.

```bash
pip install "git+https://github.com/apenugon/chronovm.git#subdirectory=packages/camel-chronovm"
```

```python
from camel_chronovm import ChronoVMInterpreter

with ChronoVMInterpreter() as interp:
    print(interp.run("echo CAMEL_OK:$(nproc)", "bash").strip())
```
