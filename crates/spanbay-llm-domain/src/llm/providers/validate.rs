//! Checks of user-typed provider fields: names, proxy URL, base URL, relative paths and extra
//! headers. Every error is an [`AppError::Validation`] that never echoes a credential.

use std::collections::BTreeMap;

use http::header::{HeaderName, HeaderValue};

use spanbay_base::error::{AppError, ErrorCode};

/// Longest provider or key name, in characters.
pub const MAX_NAME_CHARS: usize = 60;
/// Longest key note, in characters.
pub const MAX_KEY_NOTES_CHARS: usize = 200;

/// Checks a provider or key name: 1 to [`MAX_NAME_CHARS`] characters after trimming.
///
/// # Errors
/// [`AppError::Validation`] naming `what` when the name is blank or too long.
pub fn validate_name(what: &str, name: &str) -> Result<(), AppError> {
    let length = name.trim().chars().count();
    if length == 0 {
        return Err(AppError::validation(format!("a {what} needs a name")));
    }
    if length > MAX_NAME_CHARS {
        return Err(AppError::validation(format!(
            "a {what} name has at most {MAX_NAME_CHARS} characters"
        )));
    }
    Ok(())
}

/// Checks the characters of a provider name: it appears verbatim in `<name>/<model>` references
/// and client config files, so no `/`, quotes, backslash or control characters.
///
/// # Errors
/// [`AppError::Validation`] naming the first character that is not allowed; coded
/// [`ErrorCode::NameHasSlash`] for `/`.
pub fn validate_provider_chars(name: &str) -> Result<(), AppError> {
    match name
        .chars()
        .find(|ch| matches!(ch, '/' | '"' | '\'' | '`' | '\\') || ch.is_control())
    {
        Some('/') => Err(AppError::validation("a provider name cannot contain '/'")
            .coded(ErrorCode::NameHasSlash, None)),
        Some(ch) => Err(AppError::validation(format!(
            "a provider name cannot contain {ch:?}"
        ))),
        None => Ok(()),
    }
}

/// Requires an `http(s)` URL with a host and no credentials, query or fragment, whose host is
/// not link-local, a cloud metadata address or name, multicast, unspecified or reserved.
///
/// # Errors
/// [`AppError::Validation`] when the URL does not parse, is not `http(s)` with a host, carries
/// credentials, a query or a fragment, or names a link-local, metadata or reserved host.
pub fn validate_base_url(raw: &str) -> Result<(), AppError> {
    let parsed = url::Url::parse(raw.trim())
        .map_err(|_| AppError::validation("the base URL is not a valid URL"))?;
    if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
        return Err(AppError::validation(
            "the base URL must start with http:// or https:// and name a host",
        ));
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(AppError::validation(
            "the base URL must not contain credentials; add the key as a provider key",
        ));
    }
    if parsed.query().is_some() || parsed.fragment().is_some() {
        return Err(AppError::validation(
            "the base URL must not contain a query or fragment",
        ));
    }
    if parsed
        .host_str()
        .and_then(spanbay_base::net_guard::classify_host_literal)
        == Some(spanbay_base::net_guard::HostClass::LinkLocalOrMetadata)
    {
        return Err(AppError::validation(
            "the base URL points at a link-local, cloud metadata or reserved address",
        ));
    }
    Ok(())
}

/// Requires a plain relative path (no scheme or authority, no fragment, whitespace or control
/// characters) that is appended to the base URL.
///
/// # Errors
/// [`AppError::Validation`] naming `what` when the path has a scheme or authority, a fragment, a
/// backslash, whitespace or a control character.
pub fn validate_relative_path(what: &str, path: &str) -> Result<(), AppError> {
    let path = path.trim();
    let bad = path.contains("://")
        || path.starts_with("//")
        || path.contains(['#', '\\'])
        || path.chars().any(|c| c.is_whitespace() || c.is_control());
    if bad {
        return Err(AppError::validation(format!(
            "{what} must be a path relative to the base URL"
        )));
    }
    Ok(())
}

/// Most extra headers a provider may add to its requests.
pub const MAX_EXTRA_HEADERS: usize = 32;
/// Longest extra header value, in bytes.
pub const MAX_HEADER_VALUE_BYTES: usize = 4096;
/// Headers owned by the HTTP client, the protocol adapters or the provider's auth style.
const RESERVED_HEADERS: [&str; 17] = [
    "host",
    "content-length",
    "content-type",
    "accept",
    "transfer-encoding",
    "connection",
    "keep-alive",
    "proxy-authorization",
    "proxy-connection",
    "te",
    "trailer",
    "upgrade",
    "authorization",
    "x-api-key",
    "x-goog-api-key",
    "api-key",
    "anthropic-version",
];

/// Checks the provider's extra request headers (names, values, count, size, reserved names).
///
/// # Errors
/// [`AppError::Validation`] when there are more than [`MAX_EXTRA_HEADERS`] headers, a name is not
/// a valid header name or is reserved, or a value is invalid or longer than
/// [`MAX_HEADER_VALUE_BYTES`].
pub fn validate_extra_headers(headers: &BTreeMap<String, String>) -> Result<(), AppError> {
    if headers.len() > MAX_EXTRA_HEADERS {
        return Err(AppError::validation(format!(
            "at most {MAX_EXTRA_HEADERS} extra headers are allowed"
        )));
    }
    for (name, value) in headers {
        let header = HeaderName::from_bytes(name.as_bytes())
            .map_err(|_| AppError::validation(format!("{name:?} is not a valid header name")))?;
        if RESERVED_HEADERS.contains(&header.as_str()) {
            return Err(AppError::validation(format!(
                "the {header} header is set by SpanBay (use the provider's auth style and \
                 anthropic version instead) and cannot be an extra header"
            )));
        }
        if value.len() > MAX_HEADER_VALUE_BYTES || HeaderValue::from_str(value).is_err() {
            return Err(AppError::validation(format!(
                "the value of the {header} header is invalid or longer than {MAX_HEADER_VALUE_BYTES} bytes"
            )));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn refused(result: Result<(), AppError>) -> String {
        match result {
            Err(AppError::Validation { message, .. }) => message,
            other => panic!("expected a validation error, got {other:?}"),
        }
    }

    #[test]
    fn base_urls_are_plain_http_hosts_off_link_local_and_metadata() {
        for (bad, expect) in [
            ("not a url", "not a valid URL"),
            ("ftp://example.test", "http://"),
            ("file:///etc/passwd", "http://"),
            ("https://user:pw-secret@example.test", "credentials"),
            ("https://user@example.test", "credentials"),
            ("https://example.test/v1?key=abc-secret", "query"),
            ("https://example.test/v1#frag", "fragment"),
            // net_guard owns the full host table; one per family proves the wiring.
            ("http://169.254.169.254/latest", "link-local"),
            ("http://[fd00:ec2::254]/", "link-local"),
            ("http://metadata.google.internal/v1", "link-local"),
            ("http://2852039166/", "link-local"),
        ] {
            let message = refused(validate_base_url(bad));
            assert!(message.contains(expect), "{bad}: {message}");
            assert!(!message.contains("secret"), "{bad}: {message}");
        }
        for good in [
            " http://127.0.0.1:8080/api ",
            "http://192.168.1.20:11434",
            "http://100.64.0.7:11434",
            "http://ollama.lan:11434",
            "http://[::1]:8080",
        ] {
            assert!(validate_base_url(good).is_ok(), "{good}");
        }
    }

    #[test]
    fn paths_must_be_relative_to_the_base_url() {
        for bad in [
            "https://evil.test/models",
            "//evil.test/models",
            "/a b",
            "/a#b",
            "/a\\b",
        ] {
            assert!(
                refused(validate_relative_path("the models endpoint", bad))
                    .contains("the models endpoint"),
                "{bad}"
            );
        }
        for good in ["", "/v1", "/models?limit=5"] {
            assert!(validate_relative_path("a path", good).is_ok(), "{good}");
        }
    }

    #[test]
    fn extra_headers_are_bounded_unreserved_and_never_echo_values() {
        let one = |name: &str, value: &str| BTreeMap::from([(name.to_owned(), value.to_owned())]);
        for name in [
            "Host",
            "content-length",
            "Transfer-Encoding",
            "connection",
            "Authorization",
            "X-Api-Key",
            "x-goog-api-key",
            "api-key",
            "anthropic-version",
            "bad name",
            "",
        ] {
            refused(validate_extra_headers(&one(name, "v")));
        }
        let message = refused(validate_extra_headers(&one("x-beta", "top\nsecret")));
        assert!(!message.contains("secret"), "{message}");
        refused(validate_extra_headers(&one(
            "x-beta",
            &"v".repeat(MAX_HEADER_VALUE_BYTES + 1),
        )));
        let many = (0..=MAX_EXTRA_HEADERS)
            .map(|index| (format!("x-h{index}"), "1".to_owned()))
            .collect();
        refused(validate_extra_headers(&many));
        assert!(validate_extra_headers(&one("X-Beta", "1")).is_ok());
    }
}
