# `fastmcp-ts-chronovm`

Zero-dependency strict TypeScript MCP tool bundle for **[`punkpeye/fastmcp`](https://github.com/punkpeye/fastmcp)** backed by **[ChronoVM](https://chronovm.com)** bare-metal AMD EPYC Zen 5 Linux 6.12 KVM microVMs.

- **Zero runtime dependencies** (Node 22+ native `fetch`, strict ESM TypeScript)
- **One-line registration:** `registerChronoVMTools(server, options)` wires 7 annotated MCP tools into any `FastMCP` server (`chronovm_create_sandbox`, `chronovm_exec`, `chronovm_read_file`, `chronovm_write_file`, `chronovm_sleep`, `chronovm_wake`, `chronovm_delete`)
- **Live Merkle CoW `checkpoint` → `fork`**, **`$0/hr` idle `sleep`/`wake`**, exact `__FM_EXIT__` exit codes, and idempotent `404` cleanup

## Quickstart

```ts
import { FastMCP } from 'fastmcp';
import { registerChronoVMTools } from 'fastmcp-ts-chronovm';

const server = new FastMCP({ name: 'my-agent', version: '1.0.0' });
registerChronoVMTools(server);
```
