//! Percent-encoding shared by request building and secret masking.

use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};

/// RFC 3986 unreserved characters stay literal in a path segment.
const PATH_SEGMENT: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'~');

/// Percent-encodes a path segment.
pub fn encode_path_segment(value: &str) -> String {
    utf8_percent_encode(value, PATH_SEGMENT).to_string()
}

/// Whether `scheme` is a valid RFC 3986 scheme (`ALPHA *( ALPHA / DIGIT / "+" / "-" / "." )`).
#[must_use]
pub fn is_valid_scheme(scheme: &str) -> bool {
    let mut chars = scheme.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

/// The scheme of `text` when it has one: `https://x`, but also `javascript:alert(1)`; a
/// `host:port` is not a scheme.
#[must_use]
pub fn leading_scheme(text: &str) -> Option<&str> {
    let (prefix, rest) = text.split_once(':')?;
    let valid = is_valid_scheme(prefix);
    if !valid || rest.starts_with("//") {
        return valid.then_some(prefix);
    }
    let digits = rest.chars().take_while(char::is_ascii_digit).count();
    let after_port = rest[digits..].chars().next();
    let is_port = digits > 0 && after_port.is_none_or(|c| matches!(c, '/' | '?' | '#'));
    (!is_port).then_some(prefix)
}

/// Prepends `http://` to `value` unless it is empty or already carries a `scheme://` prefix.
#[must_use]
pub fn with_default_scheme(value: &str) -> String {
    let value = value.trim();
    if value.is_empty() {
        return value.to_owned();
    }
    if let Some(rest) = value.strip_prefix("//") {
        return format!("http://{rest}");
    }
    if let Some((scheme, rest)) = value.split_once(':')
        && rest.starts_with("//")
        && is_valid_scheme(scheme)
    {
        return value.to_owned();
    }
    format!("http://{value}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scheme_detection_and_default_scheme_handle_ports_and_custom_schemes() {
        assert!(is_valid_scheme("https"));
        assert!(is_valid_scheme("custom+v1.0-a"));
        assert!(!is_valid_scheme(""));
        assert!(!is_valid_scheme("1http"));

        assert_eq!(leading_scheme("https://example.com"), Some("https"));
        assert_eq!(leading_scheme("javascript:alert(1)"), Some("javascript"));
        assert_eq!(leading_scheme("localhost:3000/api"), None);
        assert_eq!(leading_scheme("example.com:8080"), None);

        assert_eq!(
            with_default_scheme("localhost:3000/x"),
            "http://localhost:3000/x"
        );
        assert_eq!(
            with_default_scheme("//example.com/x"),
            "http://example.com/x"
        );
        assert_eq!(
            with_default_scheme("https://example.com/x"),
            "https://example.com/x"
        );
        assert_eq!(with_default_scheme("   "), "");
    }
}
