# OpenSandbox ChronoVM Adapter

Zero-dependency, strictly typed Python adapter for [OpenSandbox](https://github.com/opensandbox-group/OpenSandbox) backed by [ChronoVM](https://chronovm.com) bare-metal KVM microVMs.

## Overview

This package implements the OpenSandbox `SandboxService` lifecycle interface using ChronoVM's Edge REST API. It enables:

- **Hardware-isolated sandboxes**: AMD Zen 5 Linux 6.12 KVM microVMs
- **Sub-10ms live snapshots**: Merkle CoW full-RAM + disk checkpoints
- **Instant forks**: ~11-37 ms to fork from a checkpoint
- **Zero-ext4 OCI image boots**: ChronoFS optimized image loading
- **$0/hr idle sleep/wake**: Pause and resume without compute costs

## Installation

```bash
pip install opensandbox-chronovm
```

## Quick Start

```python
from opensandbox_chronovm import ChronoVMBackend

# Initialize backend
backend = ChronoVMBackend(
    api_base="https://chronovm.com",
    api_key="your-api-key",
)

# Create a sandbox from template
sandbox = backend.create_sandbox(
    template="coding-agent",
    vcpus=4,
    memory_mb=4096,
)

# Execute a command
result = backend.exec_command(
    sandbox_id=sandbox.id,
    command="uname",
    args=["-sr"],
)
print(result.stdout)

# Snapshot the sandbox
checkpoint_id = backend.snapshot_sandbox(sandbox.id)

# Fork from checkpoint
forked = backend.fork_sandbox(
    checkpoint_id=checkpoint_id,
    vcpus=4,
    memory_mb=4096,
)

# Pause (sleep) and resume (wake)
backend.pause_sandbox(sandbox.id)
backend.resume_sandbox(sandbox.id)

# Clean up
backend.delete_sandbox(sandbox.id)
backend.delete_sandbox(forked.id)
```

## API Reference

### `ChronoVMBackend(api_base, api_key, timeout_secs=60)`

Initialize the ChronoVM backend adapter.

**Parameters:**
- `api_base`: Base URL for ChronoVM API (e.g., `https://chronovm.com`)
- `api_key`: API key for authentication
- `timeout_secs`: Request timeout in seconds (default: 60)

### Lifecycle Methods

#### `create_sandbox(template=None, oci_image=None, vcpus=1, memory_mb=512, env=None, timeout_secs=3600) → SandboxInfo`

Create a new sandbox from a template or OCI image.

**Parameters:**
- `template`: Template name (required unless `oci_image` provided)
- `oci_image`: OCI image URI (required unless `template` provided)
- `vcpus`: Number of vCPUs, 1-32 (default: 1)
- `memory_mb`: Memory in MB, minimum 128 (default: 512)
- `env`: Environment variables dict (optional)
- `timeout_secs`: Sandbox timeout (default: 3600)

**Returns:** `SandboxInfo` with sandbox details

#### `get_sandbox(sandbox_id) → SandboxInfo`

Get sandbox information.

**Raises:** `SandboxNotFoundError` if sandbox doesn't exist

#### `list_sandboxes(state=None, limit=100) → List[SandboxInfo]`

List sandboxes, optionally filtered by state.

**Parameters:**
- `state`: Filter by state (e.g., `"running"`, `"paused"`)
- `limit`: Max results (default: 100)

#### `exec_command(sandbox_id, command, args=None, env=None, timeout_secs=300) → ExecResult`

Execute a command in the sandbox.

**Parameters:**
- `sandbox_id`: Sandbox identifier
- `command`: Command to execute
- `args`: Command arguments (optional)
- `env`: Environment variables (secret-safe injection, separate from command)
- `timeout_secs`: Command timeout (default: 300)

**Returns:** `ExecResult` with `exit_code`, `stdout`, `stderr`

#### `pause_sandbox(sandbox_id) → None`

Pause sandbox (sleep state, $0/hr idle billing).

#### `resume_sandbox(sandbox_id) → None`

Resume sandbox from sleep.

#### `snapshot_sandbox(sandbox_id) → str`

Create a checkpoint snapshot.

**Returns:** Checkpoint ID string

#### `fork_sandbox(checkpoint_id, vcpus=1, memory_mb=512) → SandboxInfo`

Fork a sandbox from a checkpoint.

**Parameters:**
- `checkpoint_id`: Checkpoint ID from `snapshot_sandbox()`
- `vcpus`: Number of vCPUs, 1-32
- `memory_mb`: Memory in MB

#### `delete_sandbox(sandbox_id) → None`

Delete sandbox (idempotent; 404 is OK).

### Data Classes

#### `SandboxInfo`

```python
@dataclass
class SandboxInfo:
    id: str
    status: str
    template: Optional[str]
    vcpus: int
    memory_mb: int
    env: Dict[str, str]
    created_at: str
    timeout_secs: int
```

#### `ExecResult`

```python
@dataclass
class ExecResult:
    exit_code: int
    stdout: str
    stderr: str
```

### Exceptions

- `SandboxNotFoundError`: Sandbox ID not found
- `ChronoVMError`: API or protocol error

## Architecture

This adapter maps OpenSandbox `SandboxService` methods to ChronoVM Edge REST endpoints:

| OpenSandbox Method | ChronoVM Endpoint |
|---|---|
| `create_sandbox` | `POST /edge/v1/sandboxes` |
| `get_sandbox` | `GET /edge/v1/sandboxes/{id}` |
| `list_sandboxes` | `GET /edge/v1/sandboxes` |
| `exec_command` | `POST /edge/v1/sandboxes/{id}/exec` |
| `pause_sandbox` | `POST /edge/v1/sandboxes/{id}/sleep` |
| `resume_sandbox` | `POST /edge/v1/sandboxes/{id}/wake` |
| `snapshot_sandbox` | `POST /edge/v1/sandboxes/{id}/checkpoint` |
| `fork_sandbox` | `POST /edge/v1/sandboxes` (template=ckpt_id) |
| `delete_sandbox` | `DELETE /edge/v1/sandboxes/{id}` |

## Dependencies

**Runtime:** None (Python stdlib only: urllib, json, dataclasses, typing)

**Development:**
- mypy >= 1.0.0 (type checking)
- pytest >= 7.0.0 (testing)

## Type Safety

This package is fully type-annotated and passes `mypy --strict`:

```bash
mypy --strict src tests
```

All public APIs use complete type hints with `from __future__ import annotations` for forward compatibility.

## Testing

```bash
python3 -m unittest discover -s tests -v
```

Tests use mocked HTTP transport (no live API calls in unit tests).

## License

Apache License 2.0

## Links

- **OpenSandbox**: https://github.com/opensandbox-group/OpenSandbox
- **ChronoVM**: https://chronovm.com
- **RFC**: opensandbox-group/OpenSandbox#4482
- **OpenAPI Spec**: https://chronovm.com/openapi.json

## Example: Integration with OpenSandbox Server

```python
from opensandbox_chronovm import ChronoVMBackend
from opensandbox_server.services.sandbox_service import SandboxService

# Create adapter
chronovm_backend = ChronoVMBackend(
    api_base="https://chronovm.com",
    api_key=os.environ["CHRONOVM_API_KEY"],
)

# Use as a SandboxService implementation
# (Adapt methods as needed to match SandboxService ABC)
```

## Performance

- **Sandbox creation**: ~75-95 ms (HTTPS RTT, ~2-12 ms daemon fork)
- **Snapshot**: ~7-32 ms (Merkle CoW RAM + disk)
- **Fork from checkpoint**: ~11-37 ms
- **Exec command**: Bare-metal Zen 5 performance
- **Idle pause**: $0/hr billing, 0.0% host CPU

---

Built for the [OpenSandbox + ChronoVM integration RFC #4482](https://github.com/opensandbox-group/OpenSandbox/issues/4482).