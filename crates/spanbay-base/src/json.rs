//! Deterministic JSON key ordering regardless of `serde_json/preserve_order` feature unification.

use serde_json::Value;

/// Recursively sorts every JSON object's keys in lexicographical order so serialized output and
/// content hashes stay deterministic even when `serde_json/preserve_order` is active.
#[must_use]
pub fn canonicalize_json_keys(value: Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut entries: Vec<(String, Value)> = map
                .into_iter()
                .map(|(k, v)| (k, canonicalize_json_keys(v)))
                .collect();
            entries.sort_by(|a, b| a.0.cmp(&b.0));
            Value::Object(entries.into_iter().collect())
        }
        Value::Array(items) => {
            Value::Array(items.into_iter().map(canonicalize_json_keys).collect())
        }
        other => other,
    }
}
