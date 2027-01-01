# Cookbook #17 — n8n & Dify Parallel Agent Swarm Workflow (Importable Template)

> **Public Third-Party Proof (Microsoft GitHub-Hosted Run `#52901973839`):** [View Live CI Run](https://github.com/apenugon/chronovm/actions/runs/52901973839) — `12.81 ms` median (`9.76 ms` min) Single TTI · `35.81 ms` `10×` Burst · `7.44 ms` Checkpoint / `11.45 ms` Live CoW Fork · `7/7` PASS · `$0.00/hr` HITL Freeze.

Run parallel, hardware-isolated **Linux 6.12 KVM microVM swarms** directly from **n8n** or **Dify** — no Docker daemon, no local shell risks, and **`$0.00/hr`** billing whenever your workflow pauses on a `Wait` / Slack approval step.

## Option A — Import into n8n in 10 Seconds

1. Get a free `$5` starter API key (no credit card): **[1-Click GitHub OAuth](https://chronovm.com/studio?tab=billing&mode=register)**
2. Set `CHRONOVM_API_KEY` in your n8n environment variables (or replace `Bearer {{$env.CHRONOVM_API_KEY}}` with an n8n Header Auth credential).
3. In n8n, open **Workflows → Import from File** and upload [`chronovm_parallel_swarm.n8n.json`](./chronovm_parallel_swarm.n8n.json).
4. Or attach ChronoVM directly to an **n8n AI Agent** via **MCP Client Tool**:
   - **SSE / Streamable HTTP Endpoint:** `https://chronovm.com/mcp`
   - **Header:** `Authorization: Bearer <CHRONOVM_API_KEY>` (or omit the header to test 4 zero-signup discovery & ROI tools immediately).

## Option B — Import into Dify in 10 Seconds

1. In Dify, go to **Tools → Custom → Create Custom Tool → Import from URL**.
2. Paste **`https://chronovm.com/openapi.json`** (`76` OpenAPI 3.1 endpoints including `create`, `exec`, `checkpoint`, `fork`, `scale`, `sleep`, `wake`, and `merge`).
3. Set Authentication to **API Key (Bearer)** with your `CHRONOVM_API_KEY`.

## Validate Offline (`--dry-run`)

```bash
python3 examples/n8n-dify-swarm/validate_n8n_workflow.py --dry-run
python3 examples/n8n-dify-swarm/validate_n8n_workflow.py --dry-run --json
```

Full integration guide: **[chronovm.com/docs/n8n](https://chronovm.com/docs/n8n)** · Founding Swarm Partners (`$500` free Pro): **[chronovm.com/partners](https://chronovm.com/partners)**
