//! Pack integrity helpers: checksum computation is tamper-evidence, not
//! authenticity, and redactable material is refused with a path instead of
//! the value so errors cannot leak secrets.

use super::artifact::KnowledgeArtifact;
use super::pack::PackFile;
use super::sanitize::sanitize_text;
use crate::error::{HarnessError, Result};
use crate::store::sha256_hex;

pub(super) fn compute_checksum(pack: &PackFile) -> Result<String> {
    let mut copy = pack.clone();
    copy.id.clear();
    copy.checksum.clear();
    Ok(sha256_hex(&serde_json::to_vec(&copy)?))
}

/// Refuse to move material that the sanitizer would still redact. A path is
/// reported instead of the value so the error cannot leak the secret.
pub(super) fn ensure_no_redactable_material(artifact: &KnowledgeArtifact) -> Result<()> {
    let value = serde_json::to_value(artifact)?;
    let mut path = None;
    find_redactable(&value, "artifact", &mut path);
    match path {
        Some(path) => Err(HarnessError::Refused(format!(
            "{} contains redactable secret or personal data at {path}; sanitize it before packing",
            artifact.id
        ))),
        None => Ok(()),
    }
}

fn find_redactable(value: &serde_json::Value, path: &str, found: &mut Option<String>) {
    if found.is_some() {
        return;
    }
    match value {
        serde_json::Value::String(text) => {
            if sanitize_text(text, 16_000).redactions > 0 {
                *found = Some(path.to_owned());
            }
        }
        serde_json::Value::Array(items) => {
            for (index, item) in items.iter().enumerate() {
                find_redactable(item, &format!("{path}[{index}]"), found);
            }
        }
        serde_json::Value::Object(fields) => {
            for (key, field) in fields {
                find_redactable(field, &format!("{path}.{key}"), found);
            }
        }
        _ => {}
    }
}
