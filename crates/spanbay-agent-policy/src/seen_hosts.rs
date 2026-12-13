//! The hosts a run has seen from a trusted source: the provenance the outbound checks
//! (`fetch_url` and the remote `shell` commands) compare a target host with.
//!
//! Single responsibility: collect and match host names. Nothing here resolves or contacts a host.

use url::Url;

/// The hosts a run has seen from a trusted source: the chat's user messages and
/// attachments, `web_search` results and fetches the user approved. A fetched page's links are
/// never added: that is the path a page's hidden instructions take. Kept in memory per run.
#[derive(Debug, Clone, Default)]
pub struct SeenHosts(std::collections::HashSet<String>);

impl SeenHosts {
    /// Adds every host named in `text`: the host of each `scheme://` URL and each bare
    /// `name.tld` word (`docs.rs/serde` names `docs.rs`).
    pub fn note_text(&mut self, text: &str) {
        for word in text.split(|c: char| c.is_whitespace() || "<>\"'`()[]{}|,;".contains(c)) {
            let word = word.trim_matches(|c: char| matches!(c, '.' | ':' | '!' | '?' | '*'));
            if let Some(host) = word_host(word) {
                self.0.insert(host);
            }
        }
    }

    /// Adds `host` (a host a shell command named, lower case).
    pub fn note_host(&mut self, host: &str) {
        let host = host.trim_end_matches('.').to_ascii_lowercase();
        let host = host.strip_prefix("www.").map(str::to_owned).unwrap_or(host);
        if !host.is_empty() {
            self.0.insert(host);
        }
    }

    /// Adds the host of `url`.
    pub fn note_url(&mut self, url: &str) {
        if let Some(host) = url_host(url) {
            self.0.insert(host);
        }
    }

    /// Whether the host of `url` was seen, or is a subdomain of a seen host.
    #[must_use]
    pub fn covers(&self, url: &str) -> bool {
        url_host(url).is_some_and(|host| self.covers_host(&host))
    }

    /// Whether `host` (lower case, as a shell command names it) was seen, or is a subdomain of a
    /// seen host.
    #[must_use]
    pub fn covers_host(&self, host: &str) -> bool {
        let host = host.trim_end_matches('.');
        let mut rest = host.strip_prefix("www.").unwrap_or(host);
        loop {
            if self.0.contains(rest) {
                return true;
            }
            match rest.split_once('.') {
                Some((_, parent)) if parent.contains('.') => rest = parent,
                _ => return false,
            }
        }
    }
}

/// The lower-case host of an http(s) URL, without a leading `www.`.
fn url_host(url: &str) -> Option<String> {
    let parsed = Url::parse(url.trim()).ok()?;
    let host = parsed
        .host_str()?
        .trim_end_matches('.')
        .to_ascii_lowercase();
    let host = host.strip_prefix("www.").map(str::to_owned).unwrap_or(host);
    (!host.is_empty()).then_some(host)
}

/// The host a word of a message names, if it names one.
fn word_host(word: &str) -> Option<String> {
    if word.contains("://") {
        return url_host(word);
    }
    let name = word.split(['/', '?', '#']).next()?;
    let name = name.split(':').next()?.to_ascii_lowercase();
    let tld = name.rsplit('.').next()?;
    let plausible = name.contains('.')
        && !name.starts_with('.')
        && !name.contains("..")
        && tld.len() >= 2
        && tld.bytes().all(|byte| byte.is_ascii_alphabetic())
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'.');
    plausible.then(|| name.strip_prefix("www.").map(str::to_owned).unwrap_or(name))
}

#[cfg(test)]
mod tests;
