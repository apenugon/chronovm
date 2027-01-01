# `roomote-provider-chronovm`

Zero-dependency TypeScript `@roomote/compute-providers` adapter for [RooCode Roomote](https://github.com/RooCodeInc/Roomote) backed by [ChronoVM](https://chronovm.com) bare-metal AMD Zen 5 Linux 6.12 KVM microVMs.

## Features
- Matches Roomote's `packages/compute-providers/src/types.ts` lifecycle (`createInstance`, `createSnapshot`, `resumeInstance`, `enterStandby`, status-aware `resumeFromStandby`, `getInstanceStatus`, `runCommand`, `destroyInstance`)
- `$0/hr` Merkle CoW standby (`enterStandby` → `/sleep`, `resumeFromStandby` → `/wake`) and millisecond snapshot-fork restores (`resumeInstance`)

## Quickstart
Get a free `$5` starter API key (no card) at [chronovm.com/studio](https://chronovm.com/studio?tab=billing&mode=register&utm_source=github&utm_medium=package&utm_campaign=roomote_provider_chronovm), or mint a zero-browser 24h `$0.25` agent trial key via `POST https://chronovm.com/edge/v1/agent/trial`.
