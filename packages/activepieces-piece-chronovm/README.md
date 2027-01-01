# activepieces-piece-chronovm

A standalone, **zero-dependency**, strict-TypeScript [Activepieces](https://www.activepieces.com)
community piece adapter for [ChronoVM](https://chronovm.com) — bare-metal AMD Zen 5
Linux 6.12 KVM microVMs with live Merkle CoW forks (~11 ms), ~12 ms cold TTI,
`$0/hr` sleep with instant wake, and 32-vCPU bursts.

The Activepieces framework surface (`createPiece`, `createAction`, `Property`,
`PieceAuth.SecretText`) is re-declared as **structural interfaces**, so this package
type-checks with `tsc` and **zero external npm installs**, while remaining shape-compatible
with the real `@activepieces/pieces-framework` types used by
`packages/pieces/community/*` upstream.

## Actions

| Action | Name | Behavior |
| --- | --- | --- |
| Run Code (Ephemeral MicroVM) | `run_code` | `POST /edge/v1/sandboxes` → exec → `DELETE` **in `finally`** (nothing left running) |
| Create Sandbox | `create_sandbox` | Fork a persistent microVM from a template or checkpoint id |
| Exec Command | `exec_command` | Bash exec in an existing sandbox; strips trailing `__CMD_DONE__:<rc>` sentinel from `daemon.stdout`, surfaces `daemon.ckpt_id` |
| Checkpoint And Fork | `checkpoint_and_fork` | `sleep` → take `ckpt_id`, then fork a new sandbox with `template=<ckpt_id>` |
| Manage Sandbox | `manage_sandbox` | Sleep (`$0/hr`) / Wake (~ms) / Delete (idempotent, 404 = success) |

## Auth

`PieceAuth.SecretText` — paste your `cvm_...` API key from
[ChronoVM Studio → Billing → API keys](https://chronovm.com/studio?tab=billing).
The key is only ever sent as an `Authorization: Bearer` header; it is never written
to disk or logged.

## Edge REST details (real parsing)

- Base URL default: `https://chronovm.com`
- Create: `POST /edge/v1/sandboxes` → reads `vm_id` (falls back to `id`), `daemon.merkle_root`, `tenant_daemon_boot_ms`
- Exec: `POST /edge/v1/sandboxes/<id>/exec` → reads `daemon.stdout` (strips `__CMD_DONE__:<rc>`) and `daemon.ckpt_id`
- Fork from checkpoint: `POST /edge/v1/sandboxes` with `template=<ckpt_id>`
- Sleep: `POST /edge/v1/sandboxes/<id>/sleep` → `sleep_ckpt_id`
- Wake: `POST /edge/v1/sandboxes/<id>/wake`
- Delete: `DELETE /edge/v1/sandboxes/<id>` — **idempotent** (404 treated as success)

## Constraints honored

- Zero runtime deps; standard Web APIs only (`fetch`, `AbortController`, `TextEncoder`-free, no `Buffer`).
- Strict TypeScript: `strict`, `noUncheckedIndexedAccess`, `noImplicitOverride`,
  `verbatimModuleSyntax`, `isolatedModules`, `target: ES2022`, `module: NodeNext`.

## Verify

```bash
tsc -p tsconfig.json && node --test test/*.test.mjs
```

## Vendoring into activepieces/activepieces

See [ACTIVEPIECES_CONTRIB_NOTES.md](./ACTIVEPIECES_CONTRIB_NOTES.md) for the exact
upstream PR rules and the import-swap needed when moving this into
`packages/pieces/community/chronovm/`.

## License

Apache-2.0