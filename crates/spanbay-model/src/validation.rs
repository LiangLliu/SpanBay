//! Trim-and-reject-blank validators and the workspace domain error type.

use thiserror::Error;

/// Validation and cookie-jar errors raised by workspace domain operations.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum WorkspaceError {
    #[error("{entity} name cannot be blank")]
    BlankName { entity: &'static str },
    #[error("{entity} id cannot be blank")]
    BlankId { entity: &'static str },
    #[error("environment variable key cannot be blank")]
    BlankVariableKey,
    #[error("request URL cannot be blank")]
    BlankUrl,
    #[error("invalid cookie source URL: {url}")]
    InvalidCookieSourceUrl { url: String },
    #[error("cookie domain {cookie_domain} does not match response host {source_host}")]
    CookieDomainMismatch {
        source_host: String,
        cookie_domain: String,
    },
    #[error("cookie domain {domain} is a public suffix and cannot set a cookie")]
    CookiePublicSuffixDomain { domain: String },
    #[error("unsupported cookie jar format: {format}")]
    UnsupportedCookieJarFormat { format: String },
    #[error("unsupported cookie jar version: {version}")]
    UnsupportedCookieJarVersion { version: u16 },
    #[error("cookie jar workspace mismatch: expected {expected}, got {actual}")]
    CookieJarWorkspaceMismatch { expected: String, actual: String },
    #[error("{reason}")]
    InvalidAiRequest { reason: String },
    /// A request assertion whose operator, target and expected value do not fit together.
    #[error("{reason}")]
    InvalidAssertion { reason: String },
    #[error("invalid cookie SameSite value: {same_site}")]
    InvalidCookieSameSite { same_site: String },
    /// Saved response examples over the count or body-size limit.
    #[error("{reason}")]
    InvalidExample { reason: String },
}

impl From<WorkspaceError> for spanbay_base::error::AppError {
    fn from(error: WorkspaceError) -> Self {
        let message = error.to_string();
        match error {
            WorkspaceError::UnsupportedCookieJarFormat { .. }
            | WorkspaceError::UnsupportedCookieJarVersion { .. } => Self::unsupported(message),
            WorkspaceError::CookieJarWorkspaceMismatch { .. } => Self::conflict(message),
            _ => Self::validation(message),
        }
    }
}

/// Trims an entity id, rejecting blank values.
pub fn validate_id(entity: &'static str, value: &str) -> Result<String, WorkspaceError> {
    let trimmed = value.trim();

    if trimmed.is_empty() {
        Err(WorkspaceError::BlankId { entity })
    } else {
        Ok(trimmed.to_owned())
    }
}

/// Trims an entity name, rejecting blank values.
pub fn validate_name(entity: &'static str, value: &str) -> Result<String, WorkspaceError> {
    let trimmed = value.trim();

    if trimmed.is_empty() {
        Err(WorkspaceError::BlankName { entity })
    } else {
        Ok(trimmed.to_owned())
    }
}

/// Trims an environment variable key, rejecting blank values.
pub fn validate_variable_key(value: &str) -> Result<String, WorkspaceError> {
    let trimmed = value.trim();

    if trimmed.is_empty() {
        Err(WorkspaceError::BlankVariableKey)
    } else {
        Ok(trimmed.to_owned())
    }
}

/// Trims a request URL, rejecting blank values.
pub fn validate_url(value: &str) -> Result<String, WorkspaceError> {
    let trimmed = value.trim();

    if trimmed.is_empty() {
        Err(WorkspaceError::BlankUrl)
    } else {
        Ok(trimmed.to_owned())
    }
}

/// Parses a plain host with an optional nonzero port. IPv6 literals must be bracketed.
#[must_use]
pub fn parse_host_port(value: &str) -> Option<(&str, Option<u16>)> {
    let (host, port) = if let Some(rest) = value.strip_prefix('[') {
        let (host, tail) = rest.split_once(']')?;
        host.parse::<std::net::Ipv6Addr>().ok()?;
        let port = if tail.is_empty() {
            None
        } else {
            Some(tail.strip_prefix(':')?)
        };
        (host, port)
    } else {
        let (host, port) = value
            .split_once(':')
            .map_or((value, None), |(host, port)| (host, Some(port)));
        if host.is_empty()
            || !host
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-' | b'_'))
        {
            return None;
        }
        (host, port)
    };
    let port = match port {
        Some(port) if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) => {
            Some(port.parse::<u16>().ok().filter(|port| *port != 0)?)
        }
        Some(_) => return None,
        None => None,
    };
    Some((host, port))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_variable_key_rejects_blank_keys() {
        let error = validate_variable_key("   ").expect_err("blank variable keys are invalid");

        assert_eq!(error, WorkspaceError::BlankVariableKey);
    }

    #[test]
    fn parse_host_port_requires_ascii_digit_ports_and_bracketed_ipv6() {
        assert_eq!(
            parse_host_port("host.docker.internal:8080"),
            Some(("host.docker.internal", Some(8080)))
        );
        assert_eq!(
            parse_host_port("[2001:db8::1]:443"),
            Some(("2001:db8::1", Some(443)))
        );
        assert_eq!(parse_host_port("example.com:+8080"), None);
        assert_eq!(parse_host_port("[::1]:+443"), None);
        assert_eq!(parse_host_port("example.com:0"), None);
        assert_eq!(parse_host_port("[10.0.2.2]"), None);
    }
}
