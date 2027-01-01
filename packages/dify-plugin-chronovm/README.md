# ChronoVM for Dify

Fast Linux microVM sandboxes for AI agents—code execution, lifecycle, and fork/merge workflows.

**Source repository:** https://github.com/apenugon/chronovm

## Tools

| Tool | What it does | Parameters |
|---|---|---|
| Run Code (One-Shot) | Create a microVM, execute code, and delete it automatically | `command`, optional `vcpus`, `memory_mb`, `template` |
| Create Sandbox | Create a persistent microVM sandbox | optional `vcpus`, `memory_mb`, `template` |
| Execute Command | Run a command in an existing sandbox | `vm_id`, `command` |
| Manage Sandbox Lifecycle | Checkpoint, sleep, wake, or delete a sandbox | `vm_id`, `action` (checkpoint/sleep/wake/delete), optional `checkpoint_name` |

Each tool returns a text message and a JSON message.

## Setup

1. Create a free API key at https://chronovm.com/studio?tab=billing&mode=register (new accounts get $5 starter credit).
2. Install the plugin in Dify and open **Plugins > ChronoVM**.
3. Paste your API key and save. Dify validates it with one call to the sandboxes endpoint.
4. Add the tools to an agent, or as nodes in a workflow or chatflow.

## Usage

Ask an agent:

- "Run `echo 'Hello from ChronoVM'` in a fresh sandbox."
- "Create a 4-vCPU sandbox with 8GB memory and run a Python script in it."
- "Checkpoint sandbox `vm-abc123` before refactoring."
- "Delete sandbox `vm-xyz789`."

In a workflow, use **Create Sandbox** to persist state across steps, then **Execute Command** multiple times, then **Manage Sandbox Lifecycle** with action `delete` to clean up.

## Connection requirements

The plugin makes HTTPS requests to `chronovm.com` only (or your configured base URL). A self-hosted Dify needs outbound access to that host. Each tool call is one API request.

For stateless code execution, **Run Code** creates a microVM, runs your command, and automatically deletes the sandbox in a `finally` block. Output includes clean stdout, stderr (if any), and exit code.

For persistent workloads, **Create Sandbox** returns a `vm_id` you can reuse across multiple **Execute Command** calls. Use **Manage Sandbox Lifecycle** with `checkpoint` to snapshot RAM+disk state, `sleep` to park at $0/hr, `wake` to resume in ~2ms, and `delete` to destroy.

## Privacy

See [PRIVACY.md](PRIVACY.md).

## Support

support@chronovm.com or the issues page of the source repository.