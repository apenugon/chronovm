# Using ChronoVM with Trigger.dev, Inngest & TypeScript Durable Swarms (2026)


**Start in 10 seconds:** [Get Free $5 API Key (1-Click GitHub →)](https://chronovm.com/edge/auth/github/start?utm_source=docs_trigger_dev) · [Open Studio](https://chronovm.com/studio) · [Builder $29/mo (8 VMs · $30 credit)](https://chronovm.com/builder?utm_source=docs_trigger_dev) · [Pro $149/mo (32 VMs · $150 credit · GPU)](https://chronovm.com/pro?utm_source=docs_trigger_dev) · [Cost Calculator](https://chronovm.com/?view=calculator)

Pair **Trigger.dev**, **Inngest**, or **Cloudflare Workflows** with bare-metal AMD EPYC Zen 5 **Linux 6.12 KVM microVMs** — zero-dependency `fetch()` from Node 22+ / Edge workers, **12.47 ms public Single TTI**, **11.45 ms live Merkle CoW forks**, **idempotent `idempotency_key` execution** (safe across workflow retries!), and **$0.00/hr idle freeze** between durable steps.

> **Verified Public Proof ([GitHub Actions Run #52901973839](https://github.com/apenugon/chronovm/actions/runs/52901973839)):** `12.47 ms` Single TTI (`5/5`) · `29.98 ms` `10×` Concurrent Burst (`10/10`, `145.29 ms` wall) · `7.44 ms` Live Merkle CoW Checkpoint · `11.45 ms` Live CoW Fork (`6/6` Conformance & Isolation PASS) · `nproc=32` in `42.59 ms`.

---

## Why Durable Workflow Queues Need Idempotent MicroVMs

1. **Duplicate retries shouldn't execute side effects twice:** Durable engines (Trigger.dev, Inngest, Temporal) retry failed HTTP steps automatically. ChronoVM's native `idempotency_key` on `POST /edge/v1/sandboxes/:id/exec` guarantees at-most-once execution backed by PostgreSQL `idempotent_execs`.
2. **Serverless functions can't run native Linux tools, Chromium, or 32-core builds:** Offload untrusted agent code, Playwright scraping, FFmpeg/PDF rendering, or repo builds into an isolated Linux 6.12 KVM microVM that boots in `19 ms` and disappears cleanly.
3. **Checkpoint across `wait.for` / HITL pauses at `$0.00/hr`:** Checkpoint a running microVM in `12.5 ms` before `wait.forEvent()` or human approval, pay `$0.00/hr` while paused, and resume exact live RAM+disk state in `16 ms` when the webhook fires.

---

## Zero-Install TypeScript Task (Trigger.dev v3 / Inngest / Node 22+)

Grab a free `$5` starter key in 5 seconds via 1-click GitHub OAuth: **[chronovm.com/studio](https://chronovm.com/studio?tab=billing&mode=register)** (or claim Free Pro + `$500` credits at **[chronovm.com/partners](https://chronovm.com/partners)**).

```ts
const API = "https://chronovm.com";
const HEADERS = {
  Authorization: `Bearer ${process.env.CHRONOVM_API_KEY}`,
  "Content-Type": "application/json",
};

export async function runDurableSwarmStep(runId: string, cmd: string): Promise<string> {
  // 1. Boot isolated bare-metal Zen 5 Linux 6.12 KVM microVM (~19 ms public TTI)
  const createRes = await fetch(`${API}/edge/v1/sandboxes`, {
    method: "POST",
    headers: HEADERS,
    body: JSON.stringify({ template: "base" }),
  });
  const { vm_id } = (await createRes.json()) as { vm_id: string };

  try {
    // 2. Idempotent exec — safe across Trigger.dev / Inngest retries
    const execRes = await fetch(`${API}/edge/v1/sandboxes/${vm_id}/exec`, {
      method: "POST",
      headers: HEADERS,
      body: JSON.stringify({ cmd, idempotency_key: `step-${runId}` }),
    });
    const out = (await execRes.json()) as { daemon?: { clean_stdout?: string } };
    return (out.daemon?.clean_stdout ?? "").trim();
  } finally {
    await fetch(`${API}/edge/v1/sandboxes/${vm_id}/stop`, {
      method: "POST",
      headers: HEADERS,
      body: "{}",
    });
  }
}
```

---

## Fan Out 10 Parallel Workers in `Promise.all` (51.7 ms Median Burst)

Use `batchTriggerAndWait` (Trigger.dev) or `step.run` (Inngest) to fan out 10–32 concurrent ChronoVM microVMs from a single warm Merkle checkpoint (`template: ckptId`) with **zero cold-start penalty** and **hard per-worker spend caps**.

---

## Pricing

* **Free Starter (`$0/mo`):** `$5` credit · No card · 2 concurrent 4-vCPU KVM VMs → [Start Free with GitHub](/studio?tab=billing&mode=register)
* **Builder (`$29/mo`):** `$30/mo` credit · 8 concurrent VMs · 8-worker swarms → [/builder](/builder)
* **Pro (`$149/mo`):** `$150/mo` credit · 32 concurrent VMs · 32-vCPU burst · Blackwell GPU → [/pro](/pro)
* **Founding Swarm Partner:** Free Pro (6 mo) + `$500` credits → [/partners](/partners)

- **Runnable Cookbook #13 (Node 22+ zero-dep `--dry-run` or live):** [examples/trigger-dev-inngest-swarm](https://github.com/apenugon/chronovm/tree/main/examples/trigger-dev-inngest-swarm)
