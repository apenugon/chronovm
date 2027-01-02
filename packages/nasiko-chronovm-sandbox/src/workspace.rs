// Workspace path-traversal rejection: confine relative paths to the
// configured in-VM workspace root.
use std::path::Path;

use crate::error::ChronoVmError;

/// Resolve a relative (or absolute) path against `root`, rejecting any
/// traversal that escapes the root.
///
/// Rules:
/// - Empty paths and `"."` resolve to `root` itself.
/// - `"."` components are collapsed.
/// - `".."` components walk up; if they escape above `root`, the path is
///   rejected with [`ChronoVmError::PathTraversal`].
/// - Absolute paths are allowed only when they are lexically inside `root`
///   (e.g. `/work/foo` with root `/work`), otherwise rejected.
/// - The returned path always has `root` as a prefix (lexical check; the
///   guest VM enforces the same confinement at the filesystem level).
///
/// This is a pure lexical check — no filesystem access — so it works both
/// host-side (tests) and as the canonical resolver for in-VM paths.
pub fn resolve(root: &str, path: &str) -> Result<String, ChronoVmError> {
    let root_clean = normalize_root(root);
    if path.is_empty() || path == "." {
        return Ok(root_clean);
    }

    // Build the candidate path: if absolute, use as-is; if relative, join
    // with root.
    let joined: String = if Path::new(path).is_absolute() {
        path.to_string()
    } else {
        format!("{}/{}", root_clean.trim_end_matches('/'), path)
    };

    // Lexical normalization: collapse `.`, resolve `..` without escaping root.
    // We track the path as a list of components relative to `/`.
    let mut out_parts: Vec<String> = Vec::new();
    let root_parts: Vec<&str> = root_clean
        .trim_start_matches('/')
        .split('/')
        .filter(|s| !s.is_empty())
        .collect();

    for comp in Path::new(&joined).components() {
        match comp {
            Component::CurDir => {}
            Component::Normal(seg) => {
                out_parts.push(seg.to_string_lossy().into_owned());
            }
            Component::ParentDir => {
                // If we've popped back to (or below) the root prefix, we've
                // escaped.
                if out_parts.len() <= root_parts.len() {
                    return Err(ChronoVmError::PathTraversal {
                        path: path.to_string(),
                        root: root_clean.clone(),
                    });
                }
                out_parts.pop();
            }
            Component::RootDir | Component::Prefix(_) => {
                // Leading `/` — already handled by the join above.
            }
        }
    }

    // Verify the result is still under root.
    let resolved = if out_parts.is_empty() {
        root_clean.clone()
    } else {
        format!("/{}", out_parts.join("/"))
    };

    if !is_under_root(&resolved, &root_clean) {
        return Err(ChronoVmError::PathTraversal {
            path: path.to_string(),
            root: root_clean,
        });
    }

    Ok(resolved)
}

use std::path::Component;

/// Normalize a root path: strip trailing slashes, ensure leading `/` for
/// absolute roots, collapse duplicate slashes.
fn normalize_root(root: &str) -> String {
    let trimmed = root.trim_end_matches('/');
    if trimmed.is_empty() {
        return "/".to_string();
    }
    if !trimmed.starts_with('/') {
        // Relative root: treat as absolute under `/`.
        return format!("/{trimmed}");
    }
    // Collapse duplicate slashes.
    let mut out = String::with_capacity(trimmed.len());
    let mut prev_slash = false;
    for ch in trimmed.chars() {
        if ch == '/' {
            if !prev_slash {
                out.push(ch);
            }
            prev_slash = true;
        } else {
            out.push(ch);
            prev_slash = false;
        }
    }
    out
}

/// Lexical check: is `candidate` at or under `root`?
fn is_under_root(candidate: &str, root: &str) -> bool {
    let root_norm = root.trim_end_matches('/');
    if root_norm.is_empty() || root_norm == "/" {
        return true;
    }
    candidate == root_norm || candidate.starts_with(&format!("{root_norm}/"))
}

/// Render a resolved absolute path as a relative path under `root`, for
/// `list_dir` output. Returns `None` if the path is not under root.
#[must_use]
pub fn to_relative(root: &str, path: &str) -> Option<String> {
    let root_norm = normalize_root(root);
    let root_trimmed = root_norm.trim_end_matches('/');
    let path_norm = path.trim_start_matches('/').to_string();
    let root_trimmed_stripped = root_trimmed.trim_start_matches('/');

    if path_norm == root_trimmed_stripped || path_norm == root_trimmed {
        return Some(".".to_string());
    }
    let prefix = format!("{root_trimmed_stripped}/");
    path_norm
        .strip_prefix(&prefix)
        .map(|rest| rest.to_string())
        .or_else(|| {
            // Already relative and not absolute?
            if !path.starts_with('/') {
                Some(path.to_string())
            } else {
                None
            }
        })
}