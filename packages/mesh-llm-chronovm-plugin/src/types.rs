//! Wire and response types for the ChronoVM Edge REST API.
//!
//! The live Edge API nests exec/checkpoint results inside a `"daemon"`
//! object (`resp["daemon"]["stdout"]`, `resp["daemon"]["clean_stdout"]`,
//! `resp["daemon"]["ckpt_id"]`, ...) while mocks and older Edge builds may
//! place fields at the top level. [`EdgeResponse`] abstracts over both.

use serde::Deserialize;
use serde_json::Value;

use crate::error::{ChronoVmError, Result};

/// Extract a string field from the nested `daemon` object, falling back to
/// the top level. Preference order: `nested_key`, then `fallback_key`
/// (still checked nested first), then top-level `nested_key`.
///
/// Returns `None` when none of the keys resolve to a JSON string.
pub(crate) fn extract_str(
    resp: &Value,
    nested_key: &str,
    fallback_key: Option<&str>,
) -> Option<String> {
    // Nested daemon lookups first (clean_stdout preferred over stdout).
    if let Some(daemon) = resp.get("daemon").and_then(Value::as_object) {
        if let Some(s) = daemon.get(nested_key).and_then(Value::as_str) {
            return Some(s.to_string());
        }
        if let Some(fb) = fallback_key {
            if let Some(s) = daemon.get(fb).and_then(Value::as_str) {
                return Some(s.to_string());
            }
        }
    }
    // Top-level fallback: try `nested_key` then `fallback_key`.
    if let Some(s) = resp.get(nested_key).and_then(Value::as_str) {
        return Some(s.to_string());
    }
    if let Some(fb) = fallback_key {
        if let Some(s) = resp.get(fb).and_then(Value::as_str) {
            return Some(s.to_string());
        }
    }
    None
}

/// An already-parsed ChronoVM Edge API JSON response with dual
/// (nested-`daemon` / top-level) field access.
#[derive(Debug, Clone, Deserialize)]
pub struct EdgeResponse {
    /// The raw parsed JSON body.
    pub raw: Value,
}

impl EdgeResponse {
    /// Parse a response body.
    pub fn from_json(value: Value) -> Self {
        Self { raw: value }
    }

    /// Extract a string field preferring the nested `daemon` object, then
    /// top level. See [`extract_str`].
    pub fn field(&self, nested_key: &str, fallback_key: Option<&str>) -> Option<String> {
        extract_str(&self.raw, nested_key, fallback_key)
    }

    /// Extract the checkpoint id (`daemon.ckpt_id` or top-level `ckpt_id`).
    pub fn ckpt_id(&self) -> Result<String> {
        self.field("ckpt_id", None)
            .ok_or_else(|| {
                ChronoVmError::MalformedResponse(
                    "checkpoint response missing ckpt_id (daemon.ckpt_id or ckpt_id)".to_string(),
                )
            })
    }

    /// Extract the public sandbox id: top-level `vm_id` -> `sandbox_id` -> `id`
    /// FIRST (live Edge puts the public `sbx-...` id at top-level `vm_id` while
    /// `daemon.vm_id` is internally tenant-prefixed), falling back to `daemon.*`.
    pub fn sandbox_id(&self) -> Result<String> {
        for key in ["vm_id", "sandbox_id", "id"] {
            if let Some(s) = self.raw.get(key).and_then(Value::as_str).filter(|s| !s.is_empty()) {
                return Ok(s.to_string());
            }
        }
        self.field("vm_id", Some("sandbox_id"))
            .or_else(|| self.field("id", None))
            .ok_or_else(|| {
                ChronoVmError::MalformedResponse(
                    "response missing sandbox id (vm_id, sandbox_id, or id)".to_string(),
                )
            })
    }

    /// Extract exit code, checking `daemon.exit_code` then top-level.
    pub fn exit_code(&self) -> Option<i64> {
        if let Some(daemon) = self.raw.get("daemon").and_then(Value::as_object) {
            if let Some(c) = daemon.get("exit_code").and_then(Value::as_i64) {
                return Some(c);
            }
        }
        self.raw.get("exit_code").and_then(Value::as_i64)
    }
}

/// Decode a base64 payload (ignoring 76-col line wraps / whitespace) to a
/// UTF-8 `String`, returning a clean error when the payload is not valid UTF-8.
pub(crate) fn b64_to_utf8(payload: &str) -> Result<String> {
    use base64::Engine;
    let cleaned: String = payload.chars().filter(|c| !c.is_whitespace()).collect();
    let bytes = base64::engine::general_purpose::STANDARD.decode(&cleaned)?;
    String::from_utf8(bytes)
        .map_err(|e| ChronoVmError::MalformedResponse(format!("file content not UTF-8: {e}")))
}

/// Encode a UTF-8 string to standard base64 for the wire.
pub(crate) fn utf8_to_b64(s: &str) -> String {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.encode(s.as_bytes())
}