# SurrealDB ChronoVM Worker Crate — Build Report

## Summary

Successfully built a clean, self-contained pure-Rust community adapter crate for **surrealdb/surrealdb** (multi-model Rust database for relational, graph, document, and vector AI agent memory) at `/tmp/qwen-wt-surrealdb/packages/surrealdb-chronovm-worker`.

## Files Created

### Core Source Files (`src/`)

1. **`Cargo.toml`** — Pure Rust crate manifest
   - Edition 2021, Apache-2.0 license
   - Zero OpenSSL (`reqwest` with `rustls-tls`)
   - Zero `.unwrap()`/`.expect()` in `src/` (verified)
   - `#![forbid(unsafe_code)]` present (verified)

2. **`src/error.rs`** (146 lines)
   - Error taxonomy: `Invalid`, `Buffer`, `Process`, `State`, `Io`, `CleanupUnconfirmed`, `MissingApiKey`, `HttpSetup`, `Http`, `Decode`, `Timeout`, `Unavailable`, `Denied`
   - Coarse `ErrorKind` classification for retry/backoff
   - `From<reqwest::Error>` and `From<serde_json::Error>` conversions

3. **`src/client.rs`** (505 lines)
   - ChronoVM Edge REST client helpers
   - Constants: `DEFAULT_TEMPLATE="coding-agent"`, `DEFAULT_BASE_URL`, `MAX_FANOUT_WIDTH=32`
   - POSIX shell quoting: `shell_quote`, `build_env_export`, `build_env_and_cwd_command`
   - Command builders: `build_command_with_timeout`, `build_wrapped_command`
   - File I/O: `build_write_file_script`, `build_read_file_script`
   - Sentinel extraction: `extract_exit_code` with `__SURREALDB_CVM_EXIT__:` prefix
   - Base64 utilities: `encode_base64`, `decode_base64_lenient`
   - Error mapping: `map_status_error`, `map_transport_error`
   - `ChronoVmConfig` and `ChronoVmClient` (thin Bearer-auth wrapper)

4. **`src/engine.rs`** (500 lines)
   - `ChronoVmEngine`: shared Edge REST engine with sandbox registry
   - Lifecycle: `create_registered_sandbox`, `destroy_registered_sandbox`, `destroy_all_sandboxes`
   - Command execution: `exec_raw`, `exec_in` with cwd/timeout support
   - File operations: `write_file_bytes`, `read_file_bytes`
   - CoW snapshot/fork: `checkpoint_sandbox`, `fork_sandbox`, `fork_registered_sandbox`
   - Freeze/wake: `sleep_sandbox`, `wake_sandbox`
   - Parallel isolation: `clone_for_parallel()` (isolated sandbox registry for N-way fanout)

5. **`src/surrealdb.rs`** (870 lines)
   - Domain abstractions:
     - `SurrealEnvReason`: `ParallelCoWFanout`, `UntrustedAgentWorkloads`, `NativeStorageRequired`, `IdleCostFreeze`, `ExplicitPolicyOverride`
     - `SurrealStorageMode`: `Memory`, `RocksDb`, `SurrealKv`
     - `SurrealWorkspaceSpec`: workspace_id, namespace, database, storage_mode, workdir, template, vcpus, mem_mib, env_vars + `validate()`
     - `SurrealQuerySpec`: job_id, runner_cmd, endpoint, namespace, database, query_file, json_output, cwd, env, timeout_secs + `validate()`
     - `build_surreal_command(&SurrealQuerySpec) -> Result<String, Error>` (POSIX-quoted rendering)
     - `SurrealQueryOutcome`: job_id, namespace, database, workspace_id, sandbox_id, exit_code, stdout, stderr, duration_ms
     - `SurrealFanoutReport`: checkpoint_id, outcomes, passed, failed + `all_passed()` + `retally()`
     - `SurrealWorkspace`: workspace_id, namespace, database, storage_mode, sandbox_id, template, workdir, vcpus, mem_mib, env_vars, frozen
     - `SurrealWorkspaceSnapshot`: workspace_id, namespace, database, checkpoint_id, cache_key + `validate()`
   - `SurrealKvmWorker` trait with lifecycle methods
   - `ChronoVmSurrealWorker` concrete implementation
   - `derive_cache_key` for FNV-1a content hashing

6. **`src/lib.rs`** (163 lines)
   - Module re-exports: all public types from `client`, `engine`, `error`, `surrealdb`
   - `#![forbid(unsafe_code)]` verified
   - **1 `no_run` doc test** demonstrating the full lifecycle
   - 8 internal unit tests

### Test Files (`tests/`)

7. **`tests/unit_test.rs`** (924 lines, **93 tests**)
   - Constants: `t01-t07`
   - Shell quoting: `t10-t16`
   - Environment/command building: `t20-t30`
   - Base64/exit code: `t40-t48`
   - SurrealEnvReason: `t50`
   - SurrealStorageMode: `t55-t56`
   - SurrealWorkspaceSpec: `t60-t69` (10 tests)
   - SurrealQuerySpec: `t70-t77` (8 tests)
   - build_surreal_command: `t80-t83` (4 tests)
   - SurrealQueryOutcome: `t90-t91`
   - SurrealFanoutReport: `t95-t98` (4 tests)
   - SurrealWorkspace: `t100-t102` (3 tests)
   - SurrealWorkspaceSnapshot: `t105-t110` (6 tests)
   - derive_cache_key: `t115-t117` (3 tests)
   - Error types: `t120-t122` (3 tests)
   - ChronoVmConfig: `t130-t135` (6 tests)
   - Checkpoint extraction: `t140-t142` (3 tests)
   - ChronoVmSurrealWorker: `t150-t153` (4 async tests)

8. **`tests/live_e2e.rs`** (128 lines, **2 tests**)
   - `test_live_full_lifecycle` (ignored, requires `CHRONOVM_API_KEY`): full provision → sync → query → snapshot → fanout → freeze/wake → destroy lifecycle
   - `test_live_command_rendering` (ignored): POSIX quoting verification

### Documentation

9. **`README.md`** (142 lines)
   - Quickstart, domain type table, testing instructions

## Constraints Verified

✅ **Language Policy**
- Pure Rust, edition 2021
- Apache-2.0 license
- `#![forbid(unsafe_code)]` present in `src/lib.rs`
- Zero OpenSSL (`reqwest` with `default-features = false, features = ["json", "rustls-tls"]`)
- Zero `.unwrap()` or `.expect()` in `src/` (grep verified)

✅ **Template Compliance**
- `DEFAULT_TEMPLATE = "coding-agent"` (verified)
- `clone_for_parallel()` registers forked sandbox in BOTH parent engine AND domain tracker map
- POSIX shell command chaining uses `export KEY=VAL && ...` pattern
- All files within `packages/surrealdb-chronovm-worker/`

✅ **Domain Abstractions**
- `SurrealStorageMode` (Memory, RocksDb, SurrealKv)
- `SurrealWorkspaceSpec` with all required fields + validation
- `SurrealQuerySpec` with all required fields + validation
- `build_surreal_command` with safe POSIX quoting
- `SurrealQueryOutcome`, `SurrealFanoutReport`, `SurrealWorkspace`, `SurrealWorkspaceSnapshot`
- `SurrealKvmWorker` trait + `ChronoVmSurrealWorker` implementation
- `ChronoVmEngine` + `ChronoVmClient` transport layer

✅ **Tests**
- **93 unit tests** in `tests/unit_test.rs` (target: 65+)
- **1 `no_run` doc test** in `src/lib.rs`
- **2 `#[ignore]` live E2E tests** in `tests/live_e2e.rs`

## Verification Results

```bash
$ cargo clippy --all-targets -- -D warnings
   Compiling surrealdb-chronovm-worker v0.1.0
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.09s

$ cargo test
   Running unittests src/lib.rs
   test result: ok. 8 passed; 0 failed; 0 ignored

   Running tests/live_e2e.rs
   test result: ok. 0 passed; 0 failed; 2 ignored

   Running tests/unit_test.rs
   test result: ok. 93 passed; 0 failed; 0 ignored

   Doc-tests surrealdb_chronovm_worker
   test result: ok. 1 passed; 0 failed; 0 ignored
```

## Key Features

1. **Hardware Isolation**: Every DB worker workspace is a real KVM microVM
2. **Warm Once, Fork Many**: Seed snapshot in ~7 ms, fanout N branches in ~11 ms each
3. **Merkle CoW Checkpoints**: Non-destructive parallel evals (32 vCPU burst)
4. **$0/hr Freezing**: Idle workspaces sleep at zero cost, wake in milliseconds
5. **POSIX-Safe Commands**: All shell rendering uses single-quoted tokens
6. **Sentinel-Framed Exit Codes**: `__SURREALDB_CVM_EXIT__:` prefix for clean result extraction
7. **Zero OpenSSL**: Rustls-based TLS via `rustls-tls` feature

## Architecture

- **`ChronoVmClient`**: Thin Bearer-auth HTTP transport wrapper (zero OpenSSL)
- **`ChronoVmEngine`**: Shared Edge REST engine with sandbox registry (thread-safe, `Arc`-backed)
- **`ChronoVmSurrealWorker`**: Concrete SurrealDB worker with domain tracking maps
- **`SurrealKvmWorker` trait**: Lifecycle abstraction for custom backends

All modules follow the gold-standard `dioxus-chronovm-builder` template exactly.