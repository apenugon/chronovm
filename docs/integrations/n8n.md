# Using ChronoVM with n8n & Dify AI Agent Workflows (2026)


**Start in 10 seconds:** [Get Free $5 API Key (1-Click GitHub →)](https://chronovm.com/edge/auth/github/start?utm_source=docs_n8n) · [Open Studio](https://chronovm.com/studio) · [Builder $29/mo (8 VMs · $30 credit)](https://chronovm.com/builder?utm_source=docs_n8n) · [Pro $149/mo (32 VMs · $150 credit · GPU)](https://chronovm.com/pro?utm_source=docs_n8n) · [Cost Calculator](https://chronovm.com/?view=calculator)

Give your **n8n AI Agent** and **Dify** workflow automations real hardware-isolated **bare-metal AMD Zen 5 Linux 6.12 KVM microVMs** — booting in **`12.47 ms` median (`9.76 ms` min!)** over the public internet, executing Python, Playwright, DuckDB, FFmpeg, PDF parsers, or SQLite inside a secure sandbox (`136,986` `fsync` commits/s), and costing **`$0.00/hr` while idle** between webhook or schedule triggers.

> **Independent Public Cloud Proof ([Microsoft GitHub-Hosted Run `#53042286215`](https://github.com/apenugon/chronovm/actions/runs/53042286215) & [`#52901973839`](https://github.com/apenugon/chronovm/actions/runs/52901973839)):** `12.47 ms` median (`9.76 ms` min!) Single TTI (`5/5 PASS`) · `29.98 ms` `10×` Concurrent Burst (`10/10 PASS`, `144.5 ms` wall) · `7.44 ms` Merkle CoW Checkpoint + `11.45 ms` Live CoW Fork (`7/7` Conformance PASS) · Hosted MCP `2025-06-18` (`16` tools, `7` prompts, `39` resources) · Native n8n Community Node [`n8n-nodes-chronovm@0.1.0`](https://www.npmjs.com/package/n8n-nodes-chronovm) (`227.6 ms` live E2E create→exec→delete).

**1-Click Importable Workflow Template (Cookbook #17):** Download [`chronovm_parallel_swarm.n8n.json`](https://raw.githubusercontent.com/apenugon/chronovm/main/examples/n8n-dify-swarm/chronovm_parallel_swarm.n8n.json) and import directly via **n8n → Workflows → Import from File** ([full cookbook README](https://github.com/apenugon/chronovm/tree/main/examples/n8n-dify-swarm)).

---

## Option 0: Native n8n Community Node (`n8n-nodes-chronovm` — `usableAsTool: true`)

Install ChronoVM directly inside n8n (**Settings → Community Nodes → Install**):

```text
n8n-nodes-chronovm
```

Or install via npm on self-hosted n8n:

```bash
npm install n8n-nodes-chronovm
```

- **AI Agent Tool-ready (`usableAsTool: true`):** Attach the **ChronoVM** node directly as a Tool to any n8n **AI Agent** node, or use it in regular workflows.
- **8 Built-In Operations:** `Create Sandbox`, `Execute Command`, `Scale Sandbox` (up to `32 vCPU / 64 GiB`), `Sleep Sandbox ($0/hr Idle)`, `Wake Sandbox`, `Delete Sandbox`, `Mint Agent Trial Key (No Auth)` (`$0.25` 24h key), and `Run Live Playground (No Auth)`.
- **Free `$5` Starter Key (1-click GitHub OAuth, no card):** [chronovm.com/studio](https://chronovm.com/studio?tab=billing&mode=register&utm_source=docs_n8n) · [Builder `$29/mo`](https://chronovm.com/builder?utm_source=docs_n8n) · [Pro `$149/mo`](https://chronovm.com/pro?utm_source=docs_n8n).

---

## Option 1: n8n `MCP Client Tool` Node (Zero Code, 30 Seconds)

n8n natively supports **Streamable HTTP MCP** via the **MCP Client Tool** node attached to any **AI Agent** node:

1. In your n8n workflow, attach an **MCP Client Tool** node to your **AI Agent** node.
2. Set **Transport** to **HTTP Streamable** and **Endpoint URL** to `https://chronovm.com/mcp`.
3. Set **Authentication** to **Header Auth** (optional for ChronoVM's 5 zero-signup tools including `mint_agent_trial_key`; required to launch live microVMs) with Header Name `Authorization` and Header Value `Bearer {{ $env.CHRONOVM_API_KEY }}`.
4. Mint your free `$5` starter API key in 1 click (no credit card): **[chronovm.com/studio](https://chronovm.com/studio?tab=billing&mode=register&utm_source=docs_n8n)**.

Your n8n AI Agent immediately discovers ChronoVM's `16` annotated MCP tools (`mint_agent_trial_key`, `vm_fork`, `vm_exec`, `vm_checkpoint`, `sandbox_scale`, `chronofs_merge`, `wasm_run`, `vm_stop`, etc.).

---

## Option 2: Direct REST API in n8n (`HTTP Request` Node) & Dify (`Custom Tool` via OpenAPI)

### Native Official Dify Marketplace Tool Plugin (`apenugon/chronovm@0.1.0`)

Install or build our zero-extra-dependency Dify tool plugin ([`packages/dify-plugin-chronovm`](https://github.com/apenugon/chronovm/tree/main/packages/dify-plugin-chronovm) · Marketplace PR [`langgenius/dify-plugins#4682`](https://github.com/langgenius/dify-plugins/pull/4682), live-E2E verified: `76.4 ms` create, `61.3 ms` exec, `62.4 ms` checkpoint, `69.2 ms` fork, `$0/hr` sleep/wake):

- **`run_code`:** One-shot execution (`boot -> exec -> automatic teardown` in `finally{}`).
- **`create_sandbox` & `exec_command`:** Persistent Linux 6.12 KVM microVMs (`1–32` vCPU, up to `64 GiB` RAM).
- **`manage_sandbox`:** Live Merkle CoW `checkpoint`, `$0/hr` `sleep`, `wake`, and `delete`.

### Dify 1-Click OpenAPI Import
In **Dify Studio → Tools → Custom → Create Custom Tool**, import ChronoVM's live OpenAPI 3.1 schema directly:
```text
https://chronovm.com/openapi.json
```
Configure **Bearer Token** auth (`CHRONOVM_API_KEY`), and every Dify Agent / Chatflow / Workflow node can create, exec, inspect, scale, and destroy isolated Linux microVMs.

### n8n 3-Step `HTTP Request` Pattern (Parallel Fan-Out Safe)

1. **Create Sandbox (`POST https://chronovm.com/edge/v1/sandboxes`):**
   ```json
   {
     "image": "coding-agent",
     "vcpus": 4
   }
   ```
   Returns `{{ $json.vm_id }}` in `~12.8 ms`.
2. **Execute Extraction / Browser / Python Step (`POST https://chronovm.com/edge/v1/sandboxes/{{ $json.vm_id }}/exec`):**
   ```json
   {
     "cmd": "python3 -c 'import json, platform; print(json.dumps({\"ok\": True, \"kernel\": platform.release()}))'"
   }
   ```
   Reads structured stdout from `{{ $json.daemon.clean_stdout }}`.
3. **Clean Up (`DELETE https://chronovm.com/edge/v1/sandboxes/{{ $json.vm_id }}`):**
   Reclaims the microVM immediately (or checkpoint/sleep at `$0.00/hr` during n8n **Wait for Webhook / Human Approval** steps!).

---

## Why Workflow Automation Builders Choose ChronoVM Over Host Code Nodes

| Capability | ChronoVM (`v0.4.14`, Bare-Metal Zen 5 KVM) | Local n8n / Dify Code Node |
|---|---|---|
| **Security Isolation** | **Dedicated Linux `6.12.20` KVM kernel** + host virtio-net SSRF firewall (`169.254.169.254` & RFC 1918 blocked) | Shares n8n/Dify host container & env secrets |
| **Packages & Binaries** | Full Linux userspace (Python, Node 24, SQLite, Chromium/Playwright, CLI tools) | Restricted JS/Python sandbox |
| **Parallel Fan-Out (`Split In Batches`)** | **`29.98 ms`** `10×` burst · **`11.45 ms`** live CoW forks | CPU/RAM contention on workflow host |
| **Human-in-the-Loop Wait Steps** | **`$0.00/hr` idle freeze** + instant resume | Keeps container memory pinned |
| **Pricing** | **Free `$5` credit** · **Builder `$29/mo` (`$30` credit)** · **Pro `$149/mo` (`$150` credit)** | Self-managed scaling |

- **Compare:** [ChronoVM vs Browserbase & Steel.dev](https://chronovm.com/compare/browserbase) · [vs Kedge & Runloop](https://chronovm.com/compare/kedge) · [vs Modal](https://chronovm.com/compare/modal)
- **Start Free (`$5` credit, 1-click GitHub OAuth):** [chronovm.com/studio](https://chronovm.com/studio?tab=billing&mode=register) · **Upgrade:** [Builder (`$29/mo`)](https://chronovm.com/builder) · [Pro (`$149/mo`)](https://chronovm.com/pro)
