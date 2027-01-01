# `rllm-chronovm`

ChronoVM bare-metal AMD Zen 5 KVM microVM `RemoteAgentRuntime` backend for [UC Berkeley rLLM (`rllm-org/rllm`)](https://github.com/rllm-org/rllm) GRPO/RLVR rollouts.

## Install

```bash
pip install "git+https://github.com/apenugon/chronovm.git#subdirectory=packages/rllm-chronovm"
```

## Quickstart

```python
import asyncio
from rllm_chronovm import ChronoVMRemoteRuntime, TaskSubmission

async def main() -> None:
    rt = ChronoVMRemoteRuntime()
    results = await rt.execute_tasks([
        TaskSubmission(
            task={"command": "python3 -c 'import json; print(json.dumps({\"reward\": 1.0}))'"},
            session_id="rollout-0",
            task_id="grpo-task-1",
            inference_url="http://127.0.0.1:8000/v1",
        )
    ])
    print(results)
    rt.shutdown()

asyncio.run(main())
```

## Free API Keys

- **$5 Free Starter Credit (no card):** https://chronovm.com/studio?tab=billing&mode=register&utm_source=rllm_chronovm
- **Zero-browser $0.25 Agent Trial Key:** `POST https://chronovm.com/edge/v1/agent/trial`
