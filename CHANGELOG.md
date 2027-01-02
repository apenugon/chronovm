# Changelog

All notable releases of **ChronoVM** SDKs, MCP server, cookbooks, and verified public proofs.

## [0.4.22] — 2027-01-02

### Highlights
- **Official First-Party Rust Edition 2024 SDK ([`sdk/rust`](sdk/rust)):** New `chronovm` crate (`edition = "2024"`, `#![forbid(unsafe_code)]`, `rustls-tls` / zero OpenSSL, zero `.unwrap()`/`.expect()` in `src/`) covering `mint_trial_key`, `create_sandbox`, `exec`, `checkpoint`, `fork`, `scale`, `sleep`, `wake`, `destroy`, and `submit_feedback` — verified with `cargo clippy --all-targets -- -D warnings`, `40` unit + `4` doc tests, and `3/3` live E2E tests (`0.26–0.28 s` against `https://chronovm.com`).
- **137 CI-Verified Framework Adapters (`86` Pure-Rust Crates + DeepSeek Harness Bundle + `20` Live on npm + `9` Live on PyPI):** Added 6 new pure-Rust adapters since `v0.4.21` (`leptos-chronovm-builder`, `foundry-chronovm-runner`, `datafusion-chronovm-worker`, `pixi-chronovm-runner`, `jj-chronovm-workspace`, `hyperfine-chronovm-bench`).
- **Maintainer-Driven Quality & License Polish:** Upgraded `ratatui-chronovm-harness` to Rust Edition 2024 with a concise human README (explicitly noting when `TestBackend` is preferable), aligned `skills/chronovm-browser-swarm/SKILL.md` and `.claude-plugin/*` manifests to `Apache-2.0`, and reconciled all docs/OpenAPI metadata to `17` MCP tools (`6` zero-signup) & `82` OpenAPI paths.
- **Console & Conversion UX (`chronovm.com`):** Added live **Active MicroVMs** management panel (1-click `Sleep ($0/hr)` / `Stop` + automatic PTY/Desktop cleanup & real-time refresh), 1-click plan-aware GitHub OAuth & Stripe Checkout CTAs, Official Rust 2024 SDK tab in the live Playground, and a 5th W3C WebMCP browser tool (`submit_feedback`).
- **Hardened Agent Skills & Directory Merges:** Added explicit confirmation, pinned package versions (`chronovm-mcp@0.4.13`, `chronovm==0.4.10`, `chronovm@0.4.11`), and untrusted-data guardrails across `skills/chronovm-swarm/SKILL.md`, `skills/chronovm-browser-swarm/SKILL.md`, and `GEMINI.md`; merged into `Piebald-AI/awesome-gemini-cli#695` (`MCP Servers`).
- **Official MCP Registry `io.github.apenugon/chronovm@0.4.22` & Fresh Proof ([Run #53314468030](https://github.com/apenugon/chronovm/actions/runs/53314468030)):** Synced all 7 plugin/registry manifests and verified live 5-protocol stack + Zen 5 benchmarks from Microsoft GitHub-hosted `ubuntu-latest` on `2027-01-02 15:02Z` (`1.17 ms` playground, `22.05 ms` min TTI, `nproc=32`, `158,730` SQLite `fsync` commits/s, `7/7` Merkle CoW conformance PASS).

## [0.4.21] — 2027-01-02

### Highlights
- **131 CI-Verified Framework Adapters (`80` Pure-Rust Crates + DeepSeek Harness Bundle + `20` Live on npm + `9` Live on PyPI):** Added 12 new `#![forbid(unsafe_code)]`, zero-OpenSSL (`rustls-tls`), zero-`.unwrap()`, live-E2E-verified pure-Rust crates since `v0.4.20`:
  - `candle-chronovm-runner` (`huggingface/candle`), `lancedb-chronovm-worker` (`lancedb/lancedb`), `ruff-chronovm-runner` (`astral-sh/ruff`), `typst-chronovm-compiler` (`typst/typst`), `qdrant-chronovm-worker` (`qdrant/qdrant`), `ratatui-chronovm-harness` (`ratatui/ratatui`), `tauri-chronovm-builder` (`tauri-apps/tauri`), `helix-chronovm-workspace` (`helix-editor/helix`), `deno-chronovm-sandbox` (`denoland/deno`), `dioxus-chronovm-builder` (`DioxusLabs/dioxus`), `surrealdb-chronovm-worker` (`surrealdb/surrealdb`), and `treesitter-chronovm-harness` (`tree-sitter/tree-sitter`).
- **100% Green Public CI & Security Hygiene:** Hardened `dsh-chronovm-sandbox` (`SECURITY.md`, lockfile, Dependabot coverage, Cordis `apply()` runtime entry point) achieving `DeepSeek Harness Plugin 20/20` and green `HOL Plugin Scanner` alongside `verify.yml`.
- **Official MCP Registry `io.github.apenugon/chronovm@0.4.21`:** Synced across all 7 plugin/registry manifests with `17` annotated tools (`6` zero-signup including `mint_agent_trial_key` & `submit_feedback`), `7` prompts, and `39` live `chronovm://` resources.
- **Fresh Third-Party GitHub-Hosted Proof ([Run #53269095874](https://github.com/apenugon/chronovm/actions/runs/53269095874)):** All live latency, Merkle CoW fork, 32-vCPU SMP burst, durable SQLite `fsync`, and 5-protocol checks green on `2027-01-02`.

## [0.4.20] — 2027-01-02

### Highlights
- **119 CI-Verified Framework Adapters (`68` Pure-Rust Crates + DeepSeek Harness Bundle + `20` Live on npm + `9` Live on PyPI):** Added 12 new `#![forbid(unsafe_code)]`, zero-OpenSSL (`rustls-tls`), zero-`.unwrap()`, live-E2E-verified pure-Rust crates since `v0.4.19`:
  - `wasmtime-chronovm-escalation` (`bytecodealliance/wasmtime`), `zeroboot-chronovm-cloud` (`zerobootdev/zeroboot`), `zed-chronovm-agent` (`zed-industries/zed`), `turborepo-chronovm-runner` (`vercel/turborepo`), `rtk-chronovm-proxy` (`rtk-ai/rtk`), `dagger-chronovm-engine` (`dagger/dagger`), `windmill-chronovm-worker` (`windmill-labs/windmill`), `mise-chronovm-runner` (`jdx/mise`), `just-chronovm-runner` (`casey/just`), `screenpipe-chronovm-pipe` (`screenpipe/screenpipe`), `biome-chronovm-check` (`biomejs/biome`), and `oxc-chronovm-linter` (`oxc-project/oxc`).
- **Official MCP Registry `io.github.apenugon/chronovm@0.4.20`:** Synced across all 7 plugin/registry manifests (`.claude-plugin`, `.codex-plugin`, `.cursor-plugin`, `gemini-extension.json`, `mcp-server/server.json`, `server.json`) with **`17` annotated tools** (`6` zero-signup including `mint_agent_trial_key` & `submit_feedback`), `7` prompts, and `39` live `chronovm://` resources.
- **Fresh Third-Party GitHub-Hosted Proof ([Run #53262102813](https://github.com/apenugon/chronovm/actions/runs/53262102813)):** All live latency, Merkle CoW fork, 32-vCPU SMP burst, durable SQLite `fsync`, and 5-protocol checks green on `2027-01-02`.

## [0.4.19] — 2027-01-02

### Highlights
- **107 CI-Verified Framework Adapters (`56` Pure-Rust Crates + DeepSeek Harness Bundle + `20` Live on npm + `9` Live on PyPI):** Added 10 new `#![forbid(unsafe_code)]`, zero-OpenSSL (`rustls-tls`), live-E2E-verified pure-Rust crates since `v0.4.17`:
  - `herdr-chronovm-provider` (`herdrdev/herdr`), `obscura-chronovm-runner` (`h4ckf0r0day/obscura`), `xerj-chronovm-indexer` (`xerj-org/xerj`), `moli-chronovm-profile` (`lexmount/moli`), `rust-anything-chronovm-harness` (`erkamyaman/rust-anything`), `wasmer-chronovm-escalation` (`wasmerio/wasmer`), `openhuman-chronovm-sandbox` (`tinyhumansai/openhuman`), `zellij-chronovm-pane` (`zellij-org/zellij`), `nushell-chronovm-plugin` (`nushell/nushell`), and `sandstorm-chronovm-provider` (`deeplethe/sandstorm`).
- **Official MCP Registry `io.github.apenugon/chronovm@0.4.19`:** Synced across all 7 plugin/registry manifests (`.claude-plugin`, `.codex-plugin`, `.cursor-plugin`, `gemini-extension.json`, `mcp-server/server.json`, `server.json`), live `context7.json`, OpenAPI (`82` paths incl. `/edge/v1/agent/trial` & `/edge/v1/feedback`), and `llms.txt`.
- **Fresh Third-Party GitHub-Hosted Proof ([Run #53256109692](https://github.com/apenugon/chronovm/actions/runs/53256109692)):** All live latency, Merkle CoW fork, 32-vCPU SMP burst, durable SQLite `fsync`, and 6-protocol checks green on `2027-01-02`.

## [0.4.17] — 2027-01-02

### Highlights
- **97 CI-Verified Framework Adapters (`46` Pure-Rust Crates + DeepSeek Harness Plugin Bundle + `20` Live on npm + `9` Live on PyPI):** Every pure-Rust crate enforces `#![forbid(unsafe_code)]`, zero OpenSSL (`rustls-tls`), `0` clippy warnings (`-D warnings`), and passes Live E2E against `https://chronovm.com` (including `apache/maka`, `thClaws`, `dora-rs/dora`, `sigoden/aichat`, `spider-rs/spider`, `mofa-org/mofa`, `fcwu/deskduet`, `FullAgent/fulling`, `EricLBuehler/mistral.rs`, `spiceai/spiceai`, `agentclientprotocol`, `exoharness/exo`, `openBitFun`, `zeroshot`, and `DeepSeek Harness` `dsh.bundle`).
- **Official MCP Registry `io.github.apenugon/chronovm@0.4.17` & Multi-Protocol Discovery:** Published via GitHub OIDC (`registry.modelcontextprotocol.io`), synced across Claude Code, Cursor, Codex, and Gemini CLI manifests, plus merged listing on `haoruilee/awesome-agent-native-services#683`.
- **Autonomous Zero-Browser Trial & Built-In Agent Feedback Loop:** Agents can self-provision a 24h `$0.25` live KVM key via `POST /edge/v1/agent/trial` or MCP `mint_agent_trial_key`, and report DX/ergonomics feedback via inline `"feedback"` param, `X-ChronoVM-Feedback` header, `POST /edge/v1/feedback`, or zero-signup MCP tool `submit_feedback`.
- **Zero-Disruption Edge Resilience & Honest Billing:** Running customer microVMs survive `chronovm-edge` deploys (`KillMode=process` + `setsid` + `SO_PEERCRED` daemon reattach), and execs against expired/stopped sandboxes return HTTP `404` (`sandbox_not_found`) with zero billing.
- **Fresh Third-Party GitHub-Hosted Proof ([Run #53245041221](https://github.com/apenugon/chronovm/actions/runs/53245041221)):** All live latency, Merkle CoW fork, 32-vCPU SMP burst, durable SQLite `fsync`, and 6-protocol checks green on `2027-01-02`.

## [0.4.4] — 2026-12-31

### Verified Public Proofs & Agent Discovery
- **Faster Dec 31 Microsoft GitHub-Hosted Public Proof ([Run #52873932816](https://github.com/apenugon/chronovm/actions/runs/52873932816)):** `13.44 ms` median Single TTI (`5/5 PASS`), `30.41 ms` `10×` Concurrent Burst (`10/10`, `145.3 ms` wall), `7.77 ms` Merkle CoW Checkpoint + `12.64 ms` Live CoW Fork, `nproc=32` in `45.02 ms`, `1.50 ms` durable `/workspace` SQLite `fsync` (`133,333` commits/s), and `7.54 ms` zero-auth Playground.
- **Upgraded Public Verifier to `7/7` Conformance ([Run #52884394109](https://github.com/apenugon/chronovm/actions/runs/52884394109)):** Added PostgreSQL 16 FORCE-RLS `GET /edge/v1/sandboxes/{vm_id}` inspect + REST `DELETE /edge/v1/sandboxes/{vm_id}` verification (`7/7 PASS`, `1.46 ms` / `136,986` commits/s SQLite `fsync`, `15` tools / `6` prompts / `30` resources).
- **AI Agent & Docs Discovery:** Shipped [`context7.json`](./context7.json) (Upstash Context7 schema), [`AGENTS.md`](./AGENTS.md), and [`CLAUDE.md`](./CLAUDE.md) for autonomous coding agents cloning the repository.

### REST Edge API & SDK Ergonomics
- **Full REST Sandbox CRUD:** Added `GET /edge/v1/sandboxes/{vm_id}` (FORCE RLS single-sandbox status inspect), `DELETE /edge/v1/sandboxes/{vm_id}` (REST destroy alias), `"command"` fallback alias for `"cmd"` on `/exec`, and unlocked full `32`-vCPU / `64`-GiB REST `create` & `scale` limits with Pro `402` upsell gating.
- **Python & TypeScript SDK Parity:** Fixed cloud `edgeBaseUrl` routing in `sdk/typescript` (`new ChronoVMClient({ baseUrl: 'https://chronovm.com', apiKey }).edge`), refreshed `chronovm-0.4.3.tgz` on GitHub Release `v0.4.3`, exported `chronovm.__version__`, and added `get_sandbox`/`getSandbox`, `delete_sandbox`/`deleteSandbox`, and `redeem_promo`/`redeemPromo` across both SDKs.

## [0.4.3] — 2026-12-30

### Highlights
- **Unfakeable Public Third-Party Proof ([Microsoft GitHub-Hosted Run #52823652667](https://github.com/apenugon/chronovm/actions/runs/52823652667)):** Automated daily + on-demand `ubuntu-latest` CI running zero-dep `examples/benchmark-swarm/verify_live_public.py` against live `https://chronovm.com` — `19.04 ms` median Single TTI (`5/5 PASS`), `51.69 ms` `10×` Burst (`10/10 PASS`), `12.47 ms` Live Merkle CoW Checkpoint, `16.07 ms` Live CoW Fork (`6/6` Conformance & Isolation PASS), `nproc=32` elastic burst in `60.53 ms`, and `1.50 ms` durable `/workspace` SQLite `fsync`.
- **Official MCP Registry OIDC Publish (`io.github.apenugon/chronovm@0.4.3`):** Automated GitHub Actions OIDC publisher ([`publish-mcp-registry.yml`](./.github/workflows/publish-mcp-registry.yml)), upgraded to **15 annotated tools**, **6 swarm prompts** (added `launch_browser_research_swarm`), and **30 live `chronovm://` resources**.
- **PyPI & 1-Command TypeScript SDK Release:**
  - Python SDK live on PyPI: `pip install chronovm==0.4.3` ([pypi.org/project/chronovm/0.4.3/](https://pypi.org/project/chronovm/0.4.3/)).
  - TypeScript / Node 22+ zero-dep ESM tarball attached to GitHub Release `v0.4.3`: `npm install https://github.com/apenugon/chronovm/releases/download/v0.4.3/chronovm-0.4.3.tgz`.
- **16 Framework Guides & 15 CI-Verified Cookbooks:** Added drop-in guides and `mypy --strict` / Node 22+ runnable cookbooks for **Browser-Use / Playwright** (#11), **HuggingFace `smolagents`** (#12), **Trigger.dev & Inngest** (#13), **OpenHands & SWE-Agent** (#14), and **LlamaIndex & DSPy** (#15), plus **Claude Agent SDK & Codex**.
- **Founding Swarm Partners Program & Promo Attribution:** Live at [chronovm.com/partners](https://chronovm.com/partners) (`$500` free Pro credits for builders, researchers, and creators running parallel agent swarms) with 1-click GitHub OAuth promo redemption (`/partner/<CODE>` & `POST /edge/v1/promo/redeem`).
- **Full Web & Studio Redesign:** Shipped redesigned landing page, Studio Console, Developer Resources hub (`/?view=resources`), and dark/light article views across `https://chronovm.com`.

## [0.4.2] — 2026-12-30
- Bare-metal AWS `m8a.metal-24xl` (96-core AMD EPYC 9R45 Turin Zen 5) production deployment: `#1` ComputeSDK CPU-Burst (`93.98`), `#1` Burst TTI-10 (`99.93` / `41.4 ms`), `#1` OCI Boot TTI (`99.80+`), `#1` FS-IO `[fsync]` (`96.13`), `#1` AWS DAX (`32.08 s`), `28/28` live conformance PASS.
- Added Builder tier (`$29/mo`, `$30` included credit, `8` VMs) and 1-click GitHub OAuth Free Starter (`$5` credit, no card).

## [0.4.0] — 2026-12-29
- Initial public release of `chronovm` Python SDK, TypeScript SDK, Streamable HTTP MCP server (`https://chronovm.com/mcp`), Open-Proof security bundle (`proofs/VERDICT.txt`, `159/159` adversarial fuzz suite), and first 10 agent swarm cookbooks.
