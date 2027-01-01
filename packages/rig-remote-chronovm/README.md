# `rig-remote-chronovm`

Pure-Rust ChronoVM bare-metal AMD Zen 5 Linux 6.12 KVM microVM **`[remote.hosts]` transport** (`chronovm-rig-exec`) for [`0xPlaygrounds/rig`](https://github.com/0xPlaygrounds/rig).

Works out-of-the-box with Rig's `RemoteHostsPlugin` (`plugins/rig-basics/src/coding_tools/remote.rs`) and `rig_tools::remote::{Hosts, Remote}` across every Rig coding tool (`read`, `edit`, `write`, `search`, `shell`) with **zero core patches**.

## Why ChronoVM for Rig Remote Hosts?

- **Bare-metal AMD Zen 5 KVM microVMs:** ~89 ms cold create, ~12 ms Merkle CoW fork, 32-vCPU SMP burst (`#1` ComputeSDK public benchmarks).
- **Exact `rig-tools` transport contract:**
  - Runs the final shell-line argument in the sandbox's `$HOME`.
  - Byte-exact `stdout` / `stderr` separation (base64-framed; binary & invalid UTF-8 safe).
  - Full `stdin` forwarding for `write` / `edit`, plus non-blocking held-open `stdin` handling for `guarded()` `spawn` processes.
  - Propagates exact remote exit codes and returns `255` (`TRANSPORT_FAILED`) on transport errors.
- **Pure Rust (`rustls-tls`, zero OpenSSL).**
- **Free starter credit ($5):** [Sign up in ChronoVM Studio](https://chronovm.com/studio?tab=billing&mode=register&utm_source=rig) (`$0/hr` auto-sleep, instant wake).

## Quickstart

```bash
# 1. Install the transport binary
cargo install --path packages/rig-remote-chronovm

# 2. Export your ChronoVM API key (free $5 credit at chronovm.com/studio)
export CHRONOVM_API_KEY="cvm_..."

# 3. Boot a bare-metal Zen 5 KVM microVM (~89 ms)
SBX_ID=$(chronovm-rig-exec create --vcpus 8 --memory-mb 2048)
echo "Sandbox: $SBX_ID"
```

Add the sandbox to your Rig user `settings.toml`:

```toml
[remote.hosts]
zen5 = ["chronovm-rig-exec", "sbx-1234abcd", "--sh"]
```

Now every Rig coding tool reaches your ChronoVM microVM transparently using `zen5:` paths:

- `read zen5:~/app/src/lib.rs`
- `write zen5:~/app/src/main.rs`
- `edit zen5:~/app/Cargo.toml`
- `search` with `path: "zen5:~/app"`
- `shell` with `cwd: "zen5:~/app"`

## Merkle CoW Checkpoints & Parallel Branching

```bash
# Snapshot VM memory + disk state
CKPT=$(chronovm-rig-exec checkpoint "$SBX_ID")

# Fork two isolated Zen 5 branches in ~12 ms each
BRANCH_A=$(chronovm-rig-exec fork "$CKPT" --vcpus 8 --memory-mb 2048)
BRANCH_B=$(chronovm-rig-exec fork "$CKPT" --vcpus 8 --memory-mb 2048)

# Clean up when finished
chronovm-rig-exec delete "$BRANCH_A"
chronovm-rig-exec delete "$BRANCH_B"
chronovm-rig-exec delete "$SBX_ID"
```
