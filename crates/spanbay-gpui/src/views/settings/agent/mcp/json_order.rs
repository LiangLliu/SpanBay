//! Preserves pasted server-name order for the detected-names hint only.

use std::collections::HashSet;
use std::fmt;

use serde::de::{DeserializeSeed, Deserializer, IgnoredAny, MapAccess, Visitor};

pub(super) fn detected_names(raw: &str, separator: &str) -> serde_json::Result<String> {
    let names =
        NameKeys { root: true }.deserialize(&mut serde_json::Deserializer::from_str(raw))?;
    let mut seen = HashSet::with_capacity(names.len());
    Ok(names
        .iter()
        .map(|name| name.trim())
        .filter(|name| seen.insert(*name))
        .collect::<Vec<_>>()
        .join(separator))
}

struct NameKeys {
    root: bool,
}

impl<'de> DeserializeSeed<'de> for NameKeys {
    type Value = Vec<String>;

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<Self::Value, D::Error> {
        deserializer.deserialize_map(self)
    }
}

impl<'de> Visitor<'de> for NameKeys {
    type Value = Vec<String>;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("an MCP server-name map")
    }

    fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Self::Value, M::Error> {
        let mut names = Vec::with_capacity(map.size_hint().unwrap_or(0));
        let mut wrapped = None;
        while let Some(name) = map.next_key::<String>()? {
            if self.root && name == "mcpServers" {
                wrapped = Some(map.next_value_seed(NameKeys { root: false })?);
            } else {
                map.next_value::<IgnoredAny>()?;
                names.push(name);
            }
        }
        Ok(wrapped.unwrap_or(names))
    }
}

#[cfg(test)]
mod tests {
    use super::detected_names;

    #[test]
    fn hint_keeps_pasted_order_and_decodes_keys_without_reading_config_fields() {
        assert_eq!(
            detected_names(
                r#"{"z":{"command":"npx","extra":{"nested":[1,{"b":2}]}},"\u0062":{"command":"uvx"},"z":{"command":"other"}}"#,
                ", ",
            )
            .expect("direct map"),
            "z, b",
        );
        assert_eq!(
            detected_names(
                r#"{"mcpServers":{"z":{"command":"npx"},"mcpServers":{"command":"uvx"},"\u03bb":{"command":"other"}},"metadata":{"ignored":true}}"#,
                "、",
            )
            .expect("wrapped map"),
            "z、mcpServers、λ",
        );
    }
}
