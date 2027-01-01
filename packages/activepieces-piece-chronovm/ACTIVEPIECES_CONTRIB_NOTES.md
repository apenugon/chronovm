# Activepieces Contribution Notes — ChronoVM piece

Exact upstream rules for contributing this piece to `activepieces/activepieces`,
inspected from the repo's `CONTRIBUTING.md` (fetched 2027-01-01 from `main`) and a
recent small merged API piece PR.

## 1. Current PR policy (CONTRIBUTING.md, main branch)

> **We've temporarily paused unsolicited pull requests from outside the core team.**
> PRs from contributors who aren't organization members or collaborators are
> automatically closed with a friendly note. You can still build and publish your own
> piece — as your own package outside this repo, rather than a PR here.

Key facts:

- **Unsolicited outside PRs are auto-closed.** Exception: PRs pre-discussed with the
  team over Slack get the `keep-open` label and go through normal review.
- **The sanctioned path today is a standalone package outside the repo** — exactly
  what this adapter is (`activepieces-piece-chronovm`, published/imported as its own
  package rather than a PR into the monorepo).
- Code-review guidance that still applies to any PR that *is* taken:
  - Keep PRs small — aim for **under ~400 changed lines**.
  - **Green CI first** (lint, build, tests, migrations) before a human review; don't
    suppress lint.
  - An AI reviewer (**Greptile**) does the first pass; resolve/reply to its comments
    before requesting human review.

## 2. Reference piece: Bird (`packages/pieces/community/bird`)

Chosen as a recent small merged API piece PR — **PR #18363** `feat(bird): add Bird
piece` (merged 2026-12-15). Its file structure is the canonical layout for a new
community piece:

```
packages/pieces/community/bird/
├── .eslintrc.json          # extends ../../../../.eslintrc.base.json
│                           # (bans lodash, @activepieces/core-*, server, engine, shared imports)
├── README.md
├── package.json            # name: @activepieces/piece-<slug>, version 0.0.1,
│                           # main/types → ./dist/src/index.{js,d.ts}
│                           # deps: @activepieces/pieces-common (workspace:*),
│                           #       @activepieces/pieces-framework (workspace:*), zod
│                           # devDeps: tslib
│                           # scripts: build (tsc -p tsconfig.lib.json && cp package.json dist/),
│                           #          bundle (node ../../../../dist/packages/cli/src/index.js pieces bundle),
│                           #          lint (eslint 'src/**/*.ts')
├── tsconfig.json           # extends ../../../../tsconfig.base.json; strict +
│                           # noImplicitOverride + noPropertyAccessFromIndexSignature +
│                           # noImplicitReturns + noFallthroughCasesInSwitch; references tsconfig.lib.json
├── tsconfig.lib.json
└── src/
    ├── index.ts            # createPiece({ auth, displayName, description, actions: [...] })
    └── lib/
        ├── auth.ts         # export const birdAuth = PieceAuth.SecretText({
        │                   #   displayName, description, required: true,
        │                   #   validate: ({ auth }) => ..., 
        │                   #   getConnectionIdentifier: ({ auth }) => ... })
        ├── actions/*.ts    # export const xAction = createAction({
        │                   #   auth, name, displayName, description,
        │                   #   audience: 'both', classification: 'WRITE' | 'READ',
        │                   #   aiMetadata: { description, idempotent: boolean },
        │                   #   props: { ...Property.ShortText/LongText/StaticDropdown/Dropdown },
        │                   #   run: async ({ props, auth }) => ... })
        └── common/         # client.ts (HttpMethod-based request wrapper),
                            # props.ts (shared prop factories), types.ts, utils.ts
```

Patterns this adapter mirrors:

- **Auth**: `PieceAuth.SecretText` with `displayName`, multi-line `description`
  (numbered steps to get the key), `required: true`, and an async `validate`
  returning `{ valid, error? }`.
- **Action**: `createAction({ auth, name (snake_case), displayName, description,
  props: { key: Property.* }, run })`, with `HttpMethod`-typed requests through a
  small client module.
- **Registration**: one `createPiece({ auth, displayName, description, actions })`
  export per piece; `src/index.ts` re-exports it.

## 3. What to change when vendoring this adapter upstream

This package deliberately uses **structural interfaces** instead of real framework
imports so it compiles with zero npm installs. To vendor it into
`packages/pieces/community/chronovm/`:

1. Rename package to `@activepieces/piece-chronovm`; set `main`/`types` to
   `./dist/src/index.{js,d.ts}`; add workspace deps `@activepieces/pieces-common`
   and `@activepieces/pieces-framework`.
2. Replace the local `createPiece` / `createAction` / `Property` / `PieceAuth`
   declarations in `src/index.ts` with:
   ```ts
   import { createPiece, createAction, Property, PieceAuth } from '@activepieces/pieces-framework';
   import { HttpMethod } from '@activepieces/pieces-common';
   ```
   The action/auth objects below are already structurally identical, so no other
   code changes are needed.
3. Add `.eslintrc.json` extending `../../../../.eslintrc.base.json`, plus
   `tsconfig.json`/`tsconfig.lib.json` extending `../../../../tsconfig.base.json`
   (upstream enables `noPropertyAccessFromIndexSignature`, `noImplicitReturns`,
   `noImplicitOverride`, `noFallthroughCasesInSwitch` — this package already satisfies
   all four).
4. Optionally add `aiMetadata: { description, idempotent }` per action and
   `classification: 'WRITE' | 'READ'` / `audience: 'both'` fields to match the
   newest house style (present in Bird).
5. Keep the PR under ~400 changed lines (the piece is ~600 LOC including tests;
   splitting the ChronoVM client into its own PR from the piece itself keeps each
   under the limit).

## 4. Eligibility verdict

**Standalone package: eligible today.** Upstream explicitly says outside
contributors should publish their own piece package rather than open a PR.
**In-repo PR: conditionally eligible** — only if pre-discussed with the team over
Slack (`keep-open` label), small (< ~400 lines), CI-green, and after the
import-swap in §3.