# ChronoVM Open-Proof Verification Bundle

ChronoVM follows an **Open Proof, Closed Source** model:

- **Proprietary Runtime (Closed Source):** Our Pure-Rattle KVM VMM (`agentvmm-rt`), zero-ext4 ChronoFS, Merkle RAM fork engine, and edge control plane stay closed source.
- **Public Proofs & Reproducible Verification (Open Proof):**
  - [`VERDICT.txt`](./VERDICT.txt) — Exact AnTT machine-checked syscall contracts (`O_NOFOLLOW` anti-SyncJack, bounded `mmap`/`munmap`/`memcpy`/`madvise`/`ioctl`/`tgkill`) and deployed binary SHA-256.
  - [`SECURITY_PROOFS.md`](./SECURITY_PROOFS.md) — Formal invariants, Split-TCB trust boundary, and candid unproved-TCB disclosures.
  - [`adversarial_fuzz_suite.py`](./adversarial_fuzz_suite.py) & [`security_fuzz_results.json`](./security_fuzz_results.json) — Reproducible `159`-check adversarial security & `125`-payload Tier 0 Wasm fuzz harness (`0` HTTP 5xx crashes, `100%` pass) anyone can run against ChronoVM.
  - Full candid whitepaper served live over TLS 1.3: **[https://chronovm.com/docs/security](https://chronovm.com/docs/security)**.
