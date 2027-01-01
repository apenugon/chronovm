# sim-sandbox-chronovm

Zero-dependency strict TypeScript **SandboxProvider** adapter for [Sim Studio](https://github.com/simstudioai/sim) backed by ChronoVM bare-metal AMD Zen 5 KVM microVMs.

## Overview

This package implements Sim Studio's `SandboxProvider` interface using ChronoVM's Edge REST API. It provides:

- **Hardware isolation**: Bare-metal AMD Zen 5 + Linux 6.12 KVM microVMs with Seccomp:2
- **Binary-safe I/O**: Lossless `Uint8Array` base64 read/write for any byte sequence
- **Zero runtime dependencies**: Standard Web APIs only (`fetch`, `TextEncoder`, `TextDecoder`, `btoa`, `atob`)
- **Stateful operations**: Snapshot, fork, pause/resume via ChronoVM checkpoint/restore

## Installation

```bash
npm install sim-sandbox-chronovm
```

## Usage

```typescript
import { createChronoVMSimProvider, chronovmProvider } from 'sim-sandbox-chronovm';

// Option 1: Factory function with custom config
const provider = createChronoVMSimProvider({
  apiKey: process.env.CHRONOVM_API_KEY,
  baseUrl: 'https://chronovm.com',  // default
  template: 'base',                  // default
  vcpus: 1,                          // default
  memoryMb: 2048                     // default
});

// Option 2: Use exported default provider (uses env vars)
const handle = await chronovmProvider.create('shell', {
  lifetimeMs: 60_000,
  sessionKey: 'my-session-123'
});

// Run a command
const result = await handle.runCommand('echo "Hello, World!"', {
  timeoutMs: 10_000,
  envs: { MY_VAR: 'value' }
});

console.log(result.stdout); // "Hello, World!\n"
console.log(result.exitCode); // 0

// Write and read files (binary-safe)
await handle.writeFile('/tmp/data.bin', new TextEncoder().encode('hello'));
const content = await handle.readFile('/tmp/data.bin');
console.log(content); // "hello"

// Clean up
await handle.kill();
```

## API

### Provider

```typescript
interface SandboxProvider {
  readonly id: string;
  readonly dependencyStrategy: 'prebuilt' | 'runtime';
  resolveLifetimeMs(lifetimeMs: number): number;
  create(
    kind: 'code' | 'shell' | 'mothership' | 'doc' | 'pi',
    options?: CreateSandboxOptions
  ): Promise<SandboxHandle>;
}
```

### Handle

```typescript
interface SandboxHandle {
  readonly sandboxId: string;
  
  runCommand(
    command: string,
    options: RunCommandOptions
  ): Promise<SandboxCommandResult>;
  
  readFile(path: string): Promise<string>;
  
  readFileWithLimit(
    path: string,
    options: { maxBytes: number; encoding: 'utf8' | 'base64'; signal?: AbortSignal }
  ): Promise<{ content: string; byteLength: number }>;
  
  writeFile(path: string, content: string | ArrayBuffer): Promise<void>;
  
  removeFile(path: string): Promise<void>;
  
  listFiles(
    path: string,
    options?: { depth?: number }
  ): Promise<readonly SandboxDirectoryEntry[]>;
  
  kill(): Promise<void>;
  
  extendLifetime?(lifetimeMs: number): Promise<void>;
}
```

## Configuration

### Environment Variables

- `CHRONOVM_API_KEY` – ChronoVM API key (`cvm_...`)
- `CHRONOVM_BASE_URL` – Edge API base URL (default: `https://chronovm.com`)

### Options

```typescript
interface ChronoVMOptions {
  apiKey?: string;           // Defaults to CHRONOVM_API_KEY
  baseUrl?: string;          // Defaults to CHRONOVM_BASE_URL or 'https://chronovm.com'
  template?: string;         // Template name (default: 'base')
  vcpus?: number;            // 1..32 (default: 1)
  memoryMb?: number;         // 256..65536 (default: 2048)
  ociImage?: string;         // Optional OCI image ref
  timeoutMs?: number;        // HTTP timeout (default: 30000)
  fetchImpl?: typeof fetch;  // Custom fetch for testing/edge runtimes
}
```

## Error Handling

All errors are typed as `ChronoVMError` with a `status` field:

```typescript
import { ChronoVMError } from 'sim-sandbox-chronovm';

try {
  await handle.runCommand('exit 1', { timeoutMs: 5000 });
} catch (err) {
  if (err instanceof ChronoVMError) {
    console.log(`HTTP ${err.status}: ${err.message}`);
  }
}
```

## Examples

### Code Execution with Environment

```typescript
const handle = await provider.create('shell');

const result = await handle.runCommand('node -e "console.log(process.env.MSG)"', {
  envs: { MSG: 'from-sandbox' },
  timeoutMs: 10_000
});

console.log(result.stdout); // "from-sandbox\n"
```

### Binary File Transfer

```typescript
// Write binary data
const bytes = new Uint8Array([0x89, 0x50, 0x4e, 0x47]); // PNG header
await handle.writeFile('/tmp/image.png', bytes);

// Read back as UTF-8 string
const text = await handle.readFile('/tmp/image.png');

// Or read with byte limit
const { content, byteLength } = await handle.readFileWithLimit('/tmp/image.png', {
  maxBytes: 1_000_000,
  encoding: 'base64'
});
```

### Listing Files

```typescript
const files = await handle.listFiles('/workspace', { depth: 2 });
files.forEach(entry => {
  console.log(`${entry.kind}: ${entry.path} (${entry.size} bytes)`);
});
```

## Testing

Run the test suite with mocked fetch:

```bash
npm test
```

Tests use `node --test` with zero external dependencies and mock `fetch` for complete isolation.

## License

Apache-2.0

## See Also

- [Sim Studio](https://github.com/simstudioai/sim) – Visual AI workflow builder
- [ChronoVM](https://chronovm.com) – Bare-metal KVM microVM platform
- [Sim Studio Sandbox Types](https://github.com/simstudioai/sim/blob/main/apps/sim/lib/execution/remote-sandbox/types.ts) – Provider interface spec