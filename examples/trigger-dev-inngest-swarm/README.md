# Cookbook #13: Trigger.dev & Inngest Durable Agent Workflow Swarm (Node 22+ ESM)

Run durable, crash-safe background agent swarms from **Trigger.dev**, **Inngest**, or **Next.js** workers on bare-metal AMD Zen 5 KVM microVMs — with **idempotent `exec` keys** (safe across workflow retries), **`7.44 ms` Merkle CoW checkpoints + `11.45 ms` parallel forks**, and **`$0/hr` sleep** while paused on `wait.forToken()` or `step.waitForEvent()`.

> **Public Third-Party Proof (Microsoft GitHub-Hosted Run `#52901973839`):** [View Live CI Run](https://github.com/apenugon/chronovm/actions/runs/52901973839) — `12.81 ms` median Single TTI (`5/5 PASS`), `35.81 ms` `10x` burst (`10/10 PASS`), `7.44 ms` checkpoint + `11.45 ms` live CoW fork, `32-vCPU` SMP in `42.48 ms`, `6/6` conformance PASS.

## Quickstart

### 1. Zero-Dependency Dry Run (Node 22+, No API Key Needed)
```bash
node examples/trigger-dev-inngest-swarm/swarm_workflow.mjs --dry-run
node examples/trigger-dev-inngest-swarm/swarm_workflow.mjs --dry-run --json
```

### 2. Live Durable Workflow Swarm on ChronoVM
```bash
npm install https://github.com/apenugon/chronovm/releases/download/v0.4.7/chronovm-0.4.7.tgz
export CHRONOVM_API_KEY="cvm_live_..."  # Free $5 credit via https://chronovm.com/studio?tab=billing&mode=register
node examples/trigger-dev-inngest-swarm/swarm_workflow.mjs --workers 4
```

## Full Guide & Partner Credits
- **Trigger.dev & Inngest Integration Guide:** [chronovm.com/docs/trigger-dev](https://chronovm.com/docs/trigger-dev)
- **Founding Swarm Partners:** Building durable agent workflows? Claim **`$500` free Pro credits** at [chronovm.com/partners](https://chronovm.com/partners).
