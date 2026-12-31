# ChronoVM Open-Proof Verification Bundle

ChronoVM follows an **Open Proof, Closed Source** model:

- **Proprietary Runtime (Closed Source):** Our Pure-Rattle KVM VMM (`agentvmm-rt`), zero-ext4 ChronoFS, Merkle RAM fork engine, and edge control plane stay closed source.
- **Public Proofs & Reproducible Verification (Open Proof):**
  - [`VERDICT.txt`](./VERDICT.txt) — Exact AnTT machine-checked syscall contracts (`O_NOFOLLOW` anti-SyncJack, bounded `mmap`/`munmap`/`memcpy`/`madvise`/`ioctl`/`tgkill`) and deployed binary SHA-256.
  - [`SECURITY_PROOFS.md`](./SECURITY_PROOFS.md) — Formal invariants, Split-TCB trust boundary, and candid unproved-TCB disclosures.
  - [`adversarial_fuzz_suite.py`](./adversarial_fuzz_suite.py) & [`security_fuzz_results.json`](./security_fuzz_results.json) — Reproducible `159`-check adversarial security & `125`-payload Tier 0 Wasm fuzz harness (`0` HTTP 5xx crashes, `100%` pass) anyone can run against ChronoVM.
  - **Independent Live Cloud Proof ([Microsoft GitHub-Hosted Run #52901973839](https://github.com/apenugon/chronovm/actions/runs/52901973839), `2026-12-31`):** Daily + on-demand `ubuntu-latest` CI running zero-dep [`verify_live_public.py`](../examples/benchmark-swarm/verify_live_public.py) against live `https://chronovm.com` — verified `12.81 ms` median Single TTI (`5/5 PASS`), `35.81 ms` `10×` Burst (`10/10 PASS`), `7.44 ms` Merkle CoW Checkpoint + `11.45 ms` Live CoW Fork (`6/6` Conformance & Branch Isolation PASS), `nproc=32` elastic burst in `42.48 ms`, and `1.46 ms` durable `/workspace` SQLite `fsync`.
  - Full candid whitepaper & benchmark methodology served live over TLS 1.3: **[chronovm.com/docs/security](https://chronovm.com/docs/security)** · **[chronovm.com/docs/benchmarks](https://chronovm.com/docs/benchmarks)** · **[Founding Swarm Partners ($500 free Pro)](https://chronovm.com/partners)**.
