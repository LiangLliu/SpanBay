//! Pure `.env` bulk parser and formatter for environment & global variable editors.

use std::collections::{HashMap, HashSet};

use spanbay_core::model::credentials::is_credential_key;
use spanbay_core::model::models::EnvironmentVariable;
use spanbay_core::model::validation::validate_variable_key;

/// One parsed entry from a `.env` text block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DotEnvEntry {
    pub key: String,
    pub value: String,
    pub note: String,
    /// Heuristic flag suggesting the key holds a credential (`TOKEN`, `SECRET`, `API_KEY`, etc.).
    pub likely_secret: bool,
}

/// Result of parsing a `.env` bulk text block.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DotEnvParseResult {
    pub entries: Vec<DotEnvEntry>,
    pub warnings: Vec<String>,
}

/// Parses `.env` format text (`KEY=VALUE`, optional `export ` prefix, single/double quotes,
/// `# comments`). Duplicate keys keep the last occurrence while preserving order of first appearance.
#[must_use]
pub fn parse_dotenv(text: &str) -> DotEnvParseResult {
    let mut entries: Vec<DotEnvEntry> = Vec::new();
    let mut entry_by_key = HashMap::<String, usize>::new();
    let mut warnings = Vec::new();
    let mut pending_note = String::new();

    for (index, raw_line) in text.lines().enumerate() {
        let line_no = index + 1;
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            pending_note.clear();
            continue;
        }
        if let Some(comment) = trimmed.strip_prefix('#') {
            pending_note = comment.trim().to_owned();
            continue;
        }
        let body = trimmed
            .strip_prefix("export ")
            .map(str::trim_start)
            .unwrap_or(trimmed);
        let Some((raw_key, raw_value)) = body.split_once('=') else {
            warnings.push(format!("line {line_no}: missing '=' separator"));
            pending_note.clear();
            continue;
        };
        let key = raw_key.trim();
        let valid_key = match validate_variable_key(key) {
            Ok(key) => key,
            Err(error) => {
                warnings.push(format!("line {line_no}: {error}"));
                pending_note.clear();
                continue;
            }
        };
        let (value, inline_note) = parse_dotenv_value(raw_value.trim());
        let note = if !inline_note.is_empty() {
            inline_note
        } else {
            std::mem::take(&mut pending_note)
        };
        if let Some(&index) = entry_by_key.get(&valid_key) {
            let existing = &mut entries[index];
            existing.value = value;
            if !note.is_empty() {
                existing.note = note;
            }
        } else {
            let likely_secret = is_credential_key(&valid_key);
            entry_by_key.insert(valid_key.clone(), entries.len());
            entries.push(DotEnvEntry {
                key: valid_key,
                value,
                note,
                likely_secret,
            });
        }
    }

    DotEnvParseResult { entries, warnings }
}

fn parse_dotenv_value(raw: &str) -> (String, String) {
    if let Some(rest) = raw.strip_prefix('"') {
        let mut out = String::new();
        let mut chars = rest.chars();
        let mut escaped = false;
        let mut closed = false;
        for ch in chars.by_ref() {
            if escaped {
                match ch {
                    'n' => out.push('\n'),
                    'r' => out.push('\r'),
                    't' => out.push('\t'),
                    '"' => out.push('"'),
                    '\\' => out.push('\\'),
                    other => {
                        out.push('\\');
                        out.push(other);
                    }
                }
                escaped = false;
                continue;
            }
            if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                closed = true;
                break;
            } else {
                out.push(ch);
            }
        }
        let trailing = if closed {
            chars
                .as_str()
                .trim()
                .strip_prefix('#')
                .map(|c| c.trim().to_owned())
                .unwrap_or_default()
        } else {
            String::new()
        };
        return (out, trailing);
    }
    if let Some(rest) = raw.strip_prefix('\'')
        && let Some((value, tail)) = rest.split_once('\'')
    {
        let trailing = tail
            .trim()
            .strip_prefix('#')
            .map(|c| c.trim().to_owned())
            .unwrap_or_default();
        return (value.to_owned(), trailing);
    }
    // Unquoted value: an unescaped ` #` starts an inline comment.
    if let Some(idx) = raw.find(" #") {
        let value = raw[..idx].trim_end().to_owned();
        let comment = raw[idx + 2..].trim().to_owned();
        return (value, comment);
    }
    (raw.to_owned(), String::new())
}

/// Formats variables into `.env` lines. Secret values are represented as empty placeholders
/// unless `include_secrets` is true.
#[must_use]
pub fn format_dotenv(variables: &[EnvironmentVariable], include_secrets: bool) -> String {
    let mut lines = Vec::with_capacity(variables.len());
    for var in variables {
        if !var.enabled {
            continue;
        }
        if !var.note.trim().is_empty() {
            lines.push(format!("# {}", var.note.trim()));
        }
        let raw_value = if var.is_secret && !include_secrets {
            ""
        } else {
            var.effective_value().unwrap_or("")
        };
        lines.push(format!("{}={}", var.key, quote_dotenv_value(raw_value)));
    }
    lines.join("\n")
}

fn quote_dotenv_value(value: &str) -> String {
    let needs_quotes = value.contains(['\n', '\r', '#', '"', '\''])
        || value.starts_with(char::is_whitespace)
        || value.ends_with(char::is_whitespace)
        || value.contains(' ');
    if !needs_quotes {
        return value.to_owned();
    }
    let mut escaped = String::with_capacity(value.len() + 2);
    escaped.push('"');
    for ch in value.chars() {
        match ch {
            '\\' => escaped.push_str("\\\\"),
            '"' => escaped.push_str("\\\""),
            '\n' => escaped.push_str("\\n"),
            '\r' => escaped.push_str("\\r"),
            other => escaped.push(other),
        }
    }
    escaped.push('"');
    escaped
}

/// Diff summary comparing parsed `.env` entries against existing variable rows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DotEnvDiff {
    pub added: Vec<String>,
    pub updated: Vec<String>,
    pub unchanged: Vec<String>,
    pub removed: Vec<String>,
}

/// Computes a preview diff between existing variables and incoming parsed `.env` entries.
/// `replace_all` controls whether keys missing from `entries` are reported in `removed`.
#[must_use]
pub fn diff_dotenv(
    existing: &[EnvironmentVariable],
    entries: &[DotEnvEntry],
    replace_all: bool,
) -> DotEnvDiff {
    let mut diff = DotEnvDiff::default();
    if entries.is_empty() && !replace_all {
        return diff;
    }
    let mut existing_by_key = HashMap::with_capacity(existing.len());
    for variable in existing {
        existing_by_key
            .entry(variable.key.as_str())
            .or_insert(variable);
    }
    for entry in entries {
        match existing_by_key.get(entry.key.as_str()) {
            None => diff.added.push(entry.key.clone()),
            Some(var) => {
                if var.is_secret {
                    if entry.value.is_empty() {
                        diff.unchanged.push(entry.key.clone());
                    } else {
                        diff.updated.push(entry.key.clone());
                    }
                } else if var.value.as_deref() == Some(entry.value.as_str()) {
                    diff.unchanged.push(entry.key.clone());
                } else {
                    diff.updated.push(entry.key.clone());
                }
            }
        }
    }
    if replace_all {
        let incoming_keys: HashSet<&str> = entries.iter().map(|entry| entry.key.as_str()).collect();
        for var in existing {
            if !incoming_keys.contains(var.key.as_str()) {
                diff.removed.push(var.key.clone());
            }
        }
    }
    diff
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_quotes_exports_comments_and_secret_hints() {
        let text = "\
# Base endpoint
BASE_URL=https://api.example.com
export API_TOKEN=\"tok_abc 123\" # team token
QUOTED='hello # world'
MULTILINE=\"line1\\nline2\"
BASE_URL=https://api2.example.com
bad line without equals
";
        let result = parse_dotenv(text);
        assert_eq!(result.warnings.len(), 1);
        assert_eq!(result.entries.len(), 4);
        assert_eq!(result.entries[0].key, "BASE_URL");
        assert_eq!(result.entries[0].value, "https://api2.example.com");
        assert!(!result.entries[0].likely_secret);
        assert_eq!(result.entries[1].key, "API_TOKEN");
        assert_eq!(result.entries[1].value, "tok_abc 123");
        assert_eq!(result.entries[1].note, "team token");
        assert!(result.entries[1].likely_secret);
        assert_eq!(result.entries[2].value, "hello # world");
        assert_eq!(result.entries[3].value, "line1\nline2");
    }

    #[test]
    fn duplicate_keys_keep_first_position_and_last_value_and_note() {
        let result = parse_dotenv("B=1\n# first note\nA=old\nB=2 # later note\nA=new\nB=3\n");
        assert_eq!(
            result
                .entries
                .iter()
                .map(|entry| entry.key.as_str())
                .collect::<Vec<_>>(),
            ["B", "A"]
        );
        assert_eq!(
            (
                result.entries[0].value.as_str(),
                result.entries[0].note.as_str()
            ),
            ("3", "later note")
        );
        assert_eq!(
            (
                result.entries[1].value.as_str(),
                result.entries[1].note.as_str()
            ),
            ("new", "first note")
        );
    }

    #[test]
    fn diff_uses_first_existing_duplicate_and_keeps_input_order() {
        let existing = vec![
            EnvironmentVariable::plain("A", "one").unwrap(),
            EnvironmentVariable::plain("A", "two").unwrap(),
            EnvironmentVariable::plain("C", "old").unwrap(),
            EnvironmentVariable::plain("D", "unused").unwrap(),
        ];
        let parsed = parse_dotenv("Z=9\nA=one\nB=2\nC=new\n");
        let diff = diff_dotenv(&existing, &parsed.entries, true);
        assert_eq!(diff.added, ["Z", "B"]);
        assert_eq!(diff.updated, ["C"]);
        assert_eq!(diff.unchanged, ["A"]);
        assert_eq!(diff.removed, ["D"]);
        assert_eq!(diff_dotenv(&existing, &[], false), DotEnvDiff::default());
        assert_eq!(
            diff_dotenv(&existing, &[], true).removed,
            ["A", "A", "C", "D"]
        );
    }

    #[test]
    fn formats_and_roundtrips_plain_vars_while_blanking_secrets() {
        let mut plain = EnvironmentVariable::plain("HOST", "hello world").unwrap();
        plain.note = "primary host".to_owned();
        let secret = EnvironmentVariable::masked("API_KEY", "sk-secret-value").unwrap();
        let formatted = format_dotenv(&[plain, secret], false);
        assert!(!formatted.contains("sk-secret-value"));
        let reparsed = parse_dotenv(&formatted);
        assert_eq!(reparsed.entries.len(), 2);
        assert_eq!(reparsed.entries[0].value, "hello world");
        assert_eq!(reparsed.entries[0].note, "primary host");
        assert_eq!(reparsed.entries[1].value, "");
    }
}
