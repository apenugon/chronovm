# Rig (`0xPlaygrounds/rig`) + ChronoVM Pure-Rust KVM MicroVM Transport


**Start in 10 seconds:** [Get Free $5 API Key (1-Click GitHub →)](https://chronovm.com/edge/auth/github/start?utm_source=docs_rig) · [Open Studio](https://chronovm.com/studio) · [Builder $29/mo (8 VMs · $30 credit)](https://chronovm.com/builder?utm_source=docs_rig) · [Pro $149/mo (32 VMs · $150 credit · GPU)](https://chronovm.com/pro?utm_source=docs_rig) · [Cost Calculator](https://chronovm.com/?view=calculator)

Give [Rig (`0xPlaygrounds/rig`)](https://github.com/0xPlaygrounds/rig) `[remote.hosts]` hardware-isolated **bare-metal AMD Zen 5 Linux 6.12 KVM microVMs** (`~80–115 ms` create, `~12–127 ms` copy-on-write forks, `$0/hr` auto-sleep) using the pure-Rust, zero-OpenSSL (`reqwest` + `rustls-tls`) binary **`chronovm-rig-exec`** in [packages/rig-remote-chronovm](https://github.com/apenugon/chronovm/tree/main/packages/rig-remote-chronovm).

## 1-Command Install (Nix Flake or Cargo)

```bash
# Option A: Run directly via Nix flake (x86_64/aarch64 Linux & macOS)
nix run github:apenugon/chronovm -- create

# Option B: Install from source with Cargo (pure Rust, rustls-tls, zero OpenSSL)
cargo install --path packages/rig-remote-chronovm
```

Claim a free Starter API key (**$5 credit (~330 active VM hours), no card required**, `$0/hr` auto-sleep) at [chronovm.com/studio](https://chronovm.com/studio?tab=billing&mode=register&utm_source=rig).

## Configure Rig `[remote.hosts]`

1. Create a persistent KVM microVM (or fork one from a checkpoint):

```bash
export CHRONOVM_API_KEY="cvm_..."
chronovm-rig-exec create
# -> sbx-1234abcd
```

2. Point Rig's `[remote.hosts]` at `chronovm-rig-exec`:

```toml
[remote.hosts]
zen5 = ["chronovm-rig-exec", "sbx-1234abcd", "--sh"]
```

## Transport Guarantees

- **Byte-exact `stdout` / `stderr` separation** via cryptographic nonce framing and faithful guest exit-code propagation (`255` on transport/edge error).
- **Binary `stdin` forwarding** and non-blocking unlinked-FIFO `HoldOpen` compatibility with Rig's `guarded()` process spawner.
- **Built-in lifecycle CLI:** `create`, `checkpoint`, `fork`, `sleep`, `wake`, and `delete` subcommands in the same single binary.

## Links

- **Crate source & tests (`cargo clippy -D warnings` + `5/5` tests):** [packages/rig-remote-chronovm](https://github.com/apenugon/chronovm/tree/main/packages/rig-remote-chronovm)
- **Nix flake:** [flake.nix](https://github.com/apenugon/chronovm/blob/main/flake.nix)
- **Free Starter ($5 credit, no card):** [chronovm.com/studio](https://chronovm.com/studio?tab=billing&mode=register&utm_source=rig)
- **Remote MCP Docs:** [chronovm.com/docs/mcp](https://chronovm.com/docs/mcp)
