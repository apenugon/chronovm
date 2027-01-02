//! The 9 ChronoVM function declarations exported for aichat's `llm-functions`
//! contract.

use serde::{Deserialize, Serialize};

/// A function declaration following the exact OpenAI/aichat `functions.json`
/// schema.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FunctionDeclaration {
    /// The function name.
    pub name: String,
    /// A description of what the function does.
    pub description: String,
    /// JSON schema for the function parameters.
    pub parameters: serde_json::Value,
}

/// Export all 9 ChronoVM tool declarations for aichat.
#[must_use]
pub fn function_declarations() -> Vec<FunctionDeclaration> {
    vec![
        FunctionDeclaration {
            name: "chronovm_create_sandbox".to_string(),
            description: "Provision a new ChronoVM bare-metal AMD Zen 5 Linux KVM microVM. \
                           The sandbox is registered under the provided name and is ready \
                           for exec/write_file/read_file operations. A /workspace directory \
                           is automatically created and verified."
                .to_string(),
            parameters: serde_json::json!({
                "type": "object",
                "properties": {
                    "name": {
                        "type": "string",
                        "description": "Caller-chosen name to register the VM under (required)"
                    },
                    "template": {
                        "type": "string",
                        "description": "Sandbox template id (default: coding-agent)"
                    },
                    "vcpus": {
                        "type": "integer",
                        "description": "vCPU count (default: 2)"
                    },
                    "mem_mib": {
                        "type": "integer",
                        "description": "Memory in MiB (default: 2048)"
                    }
                },
                "required": ["name"]
            }),
        },
        FunctionDeclaration {
            name: "chronovm_exec".to_string(),
            description: "Run a shell command inside the microVM. Supports cwd for directory \
                           context and timeout_secs for wall-clock budget."
                .to_string(),
            parameters: serde_json::json!({
                "type": "object",
                "properties": {
                    "sandbox_id": {
                        "type": "string",
                        "description": "The sandbox name or raw ID (required)"
                    },
                    "command": {
                        "type": "string",
                        "description": "Shell command to run (required)"
                    },
                    "cwd": {
                        "type": "string",
                        "description": "Working directory for the command"
                    },
                    "timeout_secs": {
                        "type": "integer",
                        "description": "Wall-clock timeout in seconds"
                    }
                },
                "required": ["sandbox_id", "command"]
            }),
        },
        FunctionDeclaration {
            name: "chronovm_write_file".to_string(),
            description: "Write a file to the sandbox using a base64-encoded payload. \
                           Automatically creates parent directories as needed."
                .to_string(),
            parameters: serde_json::json!({
                "type": "object",
                "properties": {
                    "sandbox_id": {
                        "type": "string",
                        "description": "The sandbox name or raw ID (required)"
                    },
                    "path": {
                        "type": "string",
                        "description": "Absolute path to write to (required)"
                    },
                    "content_b64": {
                        "type": "string",
                        "description": "Base64-encoded file content (required)"
                    }
                },
                "required": ["sandbox_id", "path", "content_b64"]
            }),
        },
        FunctionDeclaration {
            name: "chronovm_read_file".to_string(),
            description: "Read a file from the sandbox and return its contents \
                           base64-encoded. Handles Linux base64 wrapping at 76 columns."
                .to_string(),
            parameters: serde_json::json!({
                "type": "object",
                "properties": {
                    "sandbox_id": {
                        "type": "string",
                        "description": "The sandbox name or raw ID (required)"
                    },
                    "path": {
                        "type": "string",
                        "description": "Absolute path to read (required)"
                    }
                },
                "required": ["sandbox_id", "path"]
            }),
        },
        FunctionDeclaration {
            name: "chronovm_checkpoint".to_string(),
            description: "Take a Merkle CoW snapshot of the sandbox and return its \
                           checkpoint ID. Snapshots are fast (~7ms) and can be used \
                           to fork new sandboxes."
                .to_string(),
            parameters: serde_json::json!({
                "type": "object",
                "properties": {
                    "sandbox_id": {
                        "type": "string",
                        "description": "The sandbox name or raw ID (required)"
                    }
                },
                "required": ["sandbox_id"]
            }),
        },
        FunctionDeclaration {
            name: "chronovm_fork".to_string(),
            description: "Create a new sandbox from a checkpoint. The forked sandbox is \
                           a fresh KVM microVM with the checkpoint's filesystem state."
                .to_string(),
            parameters: serde_json::json!({
                "type": "object",
                "properties": {
                    "ckpt_id": {
                        "type": "string",
                        "description": "Checkpoint ID to fork from (required)"
                    },
                    "name": {
                        "type": "string",
                        "description": "Name to register the forked sandbox under"
                    },
                    "vcpus": {
                        "type": "integer",
                        "description": "vCPU count for the fork (default: 2)"
                    },
                    "mem_mib": {
                        "type": "integer",
                        "description": "Memory in MiB for the fork (default: 2048)"
                    }
                },
                "required": ["ckpt_id"]
            }),
        },
        FunctionDeclaration {
            name: "chronovm_sleep".to_string(),
            description: "Hibernate the sandbox at $0/hr idle billing. The VM is \
                           fully preserved and can be woken later with chronovm_wake."
                .to_string(),
            parameters: serde_json::json!({
                "type": "object",
                "properties": {
                    "sandbox_id": {
                        "type": "string",
                        "description": "The sandbox name or raw ID (required)"
                    }
                },
                "required": ["sandbox_id"]
            }),
        },
        FunctionDeclaration {
            name: "chronovm_wake".to_string(),
            description: "Wake a previously hibernated sandbox. The VM resumes \
                           with its full state intact."
                .to_string(),
            parameters: serde_json::json!({
                "type": "object",
                "properties": {
                    "sandbox_id": {
                        "type": "string",
                        "description": "The sandbox name or raw ID (required)"
                    }
                },
                "required": ["sandbox_id"]
            }),
        },
        FunctionDeclaration {
            name: "chronovm_destroy".to_string(),
            description: "Destroy the sandbox and release its resources. A 404 response \
                           is treated as idempotent success."
                .to_string(),
            parameters: serde_json::json!({
                "type": "object",
                "properties": {
                    "sandbox_id": {
                        "type": "string",
                        "description": "The sandbox name or raw ID (required)"
                    }
                },
                "required": ["sandbox_id"]
            }),
        },
    ]
}