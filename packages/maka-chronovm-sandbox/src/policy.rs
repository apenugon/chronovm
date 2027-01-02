//! Apache Maka policy types: [`Mode`], [`Approval`], [`Network`], [`Sandbox`],
//! [`Permissions`], and the [`IsolationContract`] trait implemented by
//! [`ChronoVmKvmContract`].
//!
//! These mirror upstream `apache/maka`'s `platform/sandbox/src/policy.rs` so
//! callers can pass their existing policy structs directly into the adapter.

use serde::{Deserialize, Serialize};

/// Execution mode inside a sandbox (mirrors Maka `Mode`, kebab-case on the wire).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Mode {
    /// Read-only filesystem (no writes permitted).
    ReadOnly,
    /// Workspace directory writable, rest read-only.
    WorkspaceWrite,
    /// Full access to the entire filesystem.
    DangerFullAccess,
}

impl Mode {
    /// Whether this mode allows write operations.
    #[must_use]
    pub fn allows_write(&self) -> bool {
        matches!(self, Self::WorkspaceWrite | Self::DangerFullAccess)
    }

    /// Whether this mode allows mutating helper calls (e.g. `write_file`).
    #[must_use]
    pub fn allows_mutating_helper(&self) -> bool {
        self.allows_write()
    }
}

/// Approval policy for sandbox operations.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Approval {
    /// Ask for approval on every request.
    OnRequest,
    /// Never ask for approval.
    Never,
    /// Granular rules: sandbox-specific, rule-based, permission-based, and client-specific approvals.
    Granular {
        /// Only for `Sandbox::External`.
        #[serde(skip_serializing_if = "Option::is_none")]
        sandbox: Option<String>,
        /// Custom rules (e.g. command allowlists).
        #[serde(skip_serializing_if = "Vec::is_empty")]
        rules: Vec<String>,
        /// Permission patterns (e.g. `"write:/workspace/**"`).
        #[serde(skip_serializing_if = "Vec::is_empty")]
        permissions: Vec<String>,
        /// Client identifier.
        #[serde(skip_serializing_if = "Option::is_none")]
        client: Option<String>,
    },
}

impl Approval {
    /// Check if this approval is a subset of `other` (i.e. more restrictive or equal).
    #[must_use]
    pub fn is_subset_of(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Never, Self::Never) => true,
            (Self::Never, _) => true,
            (_, Self::Never) => false,
            (Self::OnRequest, Self::OnRequest) => true,
            (Self::OnRequest, Self::Granular { .. }) => false,
            (Self::Granular { sandbox, rules, permissions, client }, Self::Granular { .. }) => {
                let sandbox_ok = match sandbox {
                    Some(s) => {
                        if let Self::Granular { sandbox, .. } = other {
                            Some(s) == sandbox.as_ref()
                        } else {
                            false
                        }
                    }
                    None => true,
                };
                let rules_ok = if rules.is_empty() {
                    true
                } else if let Self::Granular { rules: other_rules, .. } = other {
                    rules.iter().all(|r| other_rules.contains(r))
                } else {
                    false
                };
                let perms_ok = if permissions.is_empty() {
                    true
                } else if let Self::Granular { permissions: other_permissions, .. } = other {
                    permissions.iter().all(|p| other_permissions.contains(p))
                } else {
                    false
                };
                let client_ok = match client {
                    Some(c) => {
                        if let Self::Granular { client, .. } = other {
                            Some(c) == client.as_ref()
                        } else {
                            false
                        }
                    }
                    None => true,
                };
                sandbox_ok && rules_ok && perms_ok && client_ok
            }
            (Self::Granular { sandbox, rules, permissions, client }, Self::OnRequest) => {
                // Granular is more permissive than OnRequest only if it's asking for approval anyway
                sandbox.is_some() || !rules.is_empty() || !permissions.is_empty() || client.is_some()
            }
        }
    }

    /// Compute the intersection (most restrictive) of two approvals.
    #[must_use]
    pub fn intersect(&self, other: &Self) -> Self {
        match (self, other) {
            (Self::Never, _) | (_, Self::Never) => Self::Never,
            (Self::OnRequest, Self::OnRequest) => Self::OnRequest,
            (Self::OnRequest, Self::Granular { .. }) | (Self::Granular { .. }, Self::OnRequest) => {
                other.clone()
            }
            (Self::Granular { sandbox: s1, rules: r1, permissions: p1, client: c1 }, Self::Granular { sandbox: s2, rules: r2, permissions: p2, client: c2 }) => {
                let sandbox = match (s1, s2) {
                    (Some(a), Some(b)) if a == b => Some(a.clone()),
                    _ => None,
                };
                let rules: Vec<String> = if r1.is_empty() {
                    r2.clone()
                } else if r2.is_empty() {
                    r1.clone()
                } else {
                    r1.iter().filter(|r| r2.contains(r)).cloned().collect()
                };
                let permissions: Vec<String> = if p1.is_empty() {
                    p2.clone()
                } else if p2.is_empty() {
                    p1.clone()
                } else {
                    p1.iter().filter(|p| p2.contains(p)).cloned().collect()
                };
                let client = match (c1, c2) {
                    (Some(a), Some(b)) if a == b => Some(a.clone()),
                    _ => None,
                };
                Self::Granular {
                    sandbox,
                    rules,
                    permissions,
                    client,
                }
            }
        }
    }
}

/// Network access policy (mirrors Maka `Network`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Network {
    /// No outbound network.
    Disabled,
    /// Restricted network (e.g. localhost, private CIDR).
    Restricted,
    /// Full outbound network.
    Enabled,
}

/// Sandbox flavor (mirrors Maka `Sandbox` tagged enum).
///
/// Only an executor with a separately established isolation contract may use
/// [`Sandbox::External`].
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Sandbox {
    /// Platform-managed sandbox (ChronoVM's default).
    Managed,
    /// Sandbox disabled (no isolation).
    Disabled,
    /// Externally established isolation contract (e.g. ChronoVM KVM microVM).
    External {
        /// Network policy for this external sandbox.
        network: Network,
    },
}

/// Permissions for a sandbox session (mirrors Maka `Permissions`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Permissions {
    /// The sandbox flavor and network policy.
    pub sandbox: Sandbox,
    /// Approval policy.
    pub approval: Approval,
}

impl Permissions {
    /// Create a default full-access permission set.
    #[must_use]
    pub fn full_access() -> Self {
        Self {
            sandbox: Sandbox::Managed,
            approval: Approval::Never,
        }
    }

    /// Create a read-only permission set.
    #[must_use]
    pub fn read_only() -> Self {
        Self {
            sandbox: Sandbox::Managed,
            approval: Approval::OnRequest,
        }
    }

    /// Check if the permissions allow mutating operations.
    #[must_use]
    pub fn allows_write(&self) -> bool {
        !matches!(self.sandbox, Sandbox::Disabled)
    }
}

/// Isolation contract for [`Sandbox::External`].
///
/// A contract verifies that an executor can provide hardware-level isolation
/// (e.g. KVM microVM) for the requested permissions.
pub trait IsolationContract: Send + Sync {
    /// A short human-readable name for this contract (e.g. `"ChronoVM KVM"`).
    fn name(&self) -> &'static str;

    /// Verify that the given permissions can be satisfied by this contract.
    ///
    /// Returns `Ok(())` if the contract supports the permissions, or `Err(String)`
    /// with a reason if not.
    ///
    /// # Errors
    ///
    /// Returns `Err` when:
    /// - [`Sandbox::Disabled`] is requested (unless explicitly allowed).
    /// - The network policy is unsupported.
    /// - Other contract-specific checks fail.
    fn verify(&self, perms: &Permissions, allow_disabled: bool) -> Result<(), String>;

    /// Map a [`Mode`] to an execution policy string (e.g. read-only, workspace-write, full-access).
    fn exec_policy_for_mode(&self, mode: Mode) -> &'static str;
}

/// ChronoVM KVM hardware-isolation contract.
///
/// Verifies that KVM microVMs can satisfy the requested permissions, rejecting
/// `Sandbox::Disabled` unless explicitly allowed.
pub struct ChronoVmKvmContract;

impl ChronoVmKvmContract {
    /// Create a new KVM contract.
    #[must_use]
    pub fn new() -> Self {
        Self
    }
}

impl Default for ChronoVmKvmContract {
    fn default() -> Self {
        Self::new()
    }
}

impl IsolationContract for ChronoVmKvmContract {
    fn name(&self) -> &'static str {
        "ChronoVM KVM"
    }

    fn verify(&self, perms: &Permissions, allow_disabled: bool) -> Result<(), String> {
        match &perms.sandbox {
            Sandbox::Disabled if !allow_disabled => {
                Err("Sandbox::Disabled requires explicit allow_disabled=true".to_string())
            }
            Sandbox::Disabled => Ok(()),
            Sandbox::Managed => Ok(()),
            Sandbox::External { network } => match network {
                Network::Disabled | Network::Restricted | Network::Enabled => Ok(()),
            },
        }
    }

    fn exec_policy_for_mode(&self, mode: Mode) -> &'static str {
        match mode {
            Mode::ReadOnly => "read-only",
            Mode::WorkspaceWrite => "workspace-write",
            Mode::DangerFullAccess => "full-access",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_mode_allows_write() {
        assert!(!Mode::ReadOnly.allows_write());
        assert!(Mode::WorkspaceWrite.allows_write());
        assert!(Mode::DangerFullAccess.allows_write());
    }

    #[test]
    fn test_approval_subset() {
        assert!(Approval::Never.is_subset_of(&Approval::Never));
        assert!(Approval::Never.is_subset_of(&Approval::OnRequest));
        assert!(!Approval::OnRequest.is_subset_of(&Approval::Never));
    }

    #[test]
    fn test_permissions_full_access() {
        let perms = Permissions::full_access();
        assert!(perms.allows_write());
    }

    #[test]
    fn test_chronovm_contract() {
        let contract = ChronoVmKvmContract::new();
        let perms = Permissions::full_access();
        assert!(contract.verify(&perms, false).is_ok());

        let disabled_perms = Permissions {
            sandbox: Sandbox::Disabled,
            approval: Approval::Never,
        };
        assert!(contract.verify(&disabled_perms, false).is_err());
        assert!(contract.verify(&disabled_perms, true).is_ok());
    }
}