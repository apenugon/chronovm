# Changelog

All notable releases of **ChronoVM** SDKs, MCP server, cookbooks, and verified public proofs.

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
