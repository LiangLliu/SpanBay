//! Who is calling: token extraction, client lookup and the identity a request runs under.
//!
//! Single responsibility: client token authentication. The token is read from `Authorization: Bearer`,
//! `x-api-key`, `x-goog-api-key` or `?key=`; ambiguous or malformed credentials are rejected. It is
//! hashed once and compared with cached client hashes in constant time ([`crate::llm::store::match_token`]).
//! The outcome is an [`Identity`] or a refusal; a missing, unknown and revoked token are told
//! apart only in the log (`errors::Refusal`). Presented tokens that no active client owns are
//! rate limited (`limiter`), and a client's `last_used` is written at most once per 30 s.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use hyper::Response;
use spanbay_base::error::AppError;
use spanbay_base::time::now_ms;
use spanbay_store::write;

use crate::llm::records;
use crate::llm::runtime::LlmRuntime;
use crate::llm::wire::Protocol;
use crate::llm::{
    records::{GatewayClient, TokenLookup},
    store,
};

use super::errors::{Refusal, error_response};
use super::limiter::Verdict;
use super::server::{Context, GatewayBody};

/// Name the log shows for a request without a (known) token when `require_token` is off.
pub(super) const ANONYMOUS: &str = "Anonymous";

/// Tokens kept for redaction: the plaintext of active client tokens seen on the request
/// path. Bounded; the oldest is forgotten first.
const MAX_SEEN_TOKENS: usize = 64;

/// Why a token was refused (the log row says it; the client cannot tell).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Reason {
    /// No token was presented.
    Missing,
    /// No client has this token.
    Unknown,
    /// The client was revoked.
    Revoked,
}

impl Reason {
    /// The `error` text of the log row.
    pub(super) const fn as_str(self) -> &'static str {
        match self {
            Self::Missing => "token_missing",
            Self::Unknown => "token_unknown",
            Self::Revoked => "token_revoked",
        }
    }
}

/// The caller of a request.
#[derive(Debug, Clone)]
pub(super) enum Identity {
    /// Not authenticated (yet): the guards and `/health`.
    Pending,
    /// `require_token` is off and no known token was presented: every alias is allowed.
    Anonymous,
    /// An active client.
    Client(Arc<GatewayClient>),
    /// A replay of log row `of`: in-process, no token, every model allowed.
    Replay {
        /// The row that is re-sent.
        of: i64,
    },
}

impl Identity {
    /// The client record, when there is one.
    pub(super) fn client(&self) -> Option<&GatewayClient> {
        match self {
            Self::Client(client) => Some(client),
            Self::Pending | Self::Anonymous | Self::Replay { .. } => None,
        }
    }

    /// Whether the caller may use `model` (an alias or a `provider/model` id).
    pub(super) fn allows(&self, model: &str) -> bool {
        self.client().is_none_or(|client| client.allows(model))
    }
}

/// When each client's `last_used` was last written.
#[derive(Default)]
pub(super) struct TouchBook(Mutex<HashMap<String, Instant>>);

impl TouchBook {
    /// Whether `client_id` is due for a write now (and records that it is being written).
    fn due(&self, client_id: &str, now: Instant) -> bool {
        const EVERY: Duration = Duration::from_millis(records::TOUCH_INTERVAL_MS.unsigned_abs());
        let mut book = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        match book.get(client_id) {
            Some(at) if now.saturating_duration_since(*at) < EVERY => false,
            _ => {
                book.insert(client_id.to_owned(), now);
                true
            }
        }
    }
}

/// The plaintext tokens of recently seen active clients, handed to the log writer as redaction
/// needles.
#[derive(Default)]
pub(crate) struct SeenTokens(Mutex<Vec<String>>);

impl SeenTokens {
    pub(super) fn note(&self, token: &str) {
        let mut seen = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if seen.iter().any(|known| known == token) {
            return;
        }
        if seen.len() >= MAX_SEEN_TOKENS {
            seen.remove(0);
        }
        seen.push(token.to_owned());
    }

    /// The tokens seen so far.
    pub(super) fn snapshot(&self) -> Vec<String> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

/// A missing credential differs from one that was presented but cannot be authenticated.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum PresentedToken {
    Missing,
    Token(String),
    Malformed,
}

/// Reads exactly one credential carrier. Ambiguous, empty or invalid carriers are never anonymous.
pub(super) fn presented_token(request: &hyper::http::request::Parts) -> PresentedToken {
    let mut token = None;
    for name in ["authorization", "x-api-key", "x-goog-api-key"] {
        let mut values = request.headers.get_all(name).iter();
        let Some(value) = values.next() else {
            continue;
        };
        if token.is_some() || values.next().is_some() {
            return PresentedToken::Malformed;
        }
        let Ok(value) = value.to_str() else {
            return PresentedToken::Malformed;
        };
        let value = value.trim();
        let value = if name == "authorization" {
            match (value.get(..7), value.get(7..)) {
                (Some(scheme), Some(value)) if scheme.eq_ignore_ascii_case("bearer ") => {
                    value.trim()
                }
                _ => return PresentedToken::Malformed,
            }
        } else {
            value
        };
        if value.is_empty() {
            return PresentedToken::Malformed;
        }
        token = Some(value.to_owned());
    }
    if let Some(query) = request.uri.query() {
        for (name, value) in url::form_urlencoded::parse(query.as_bytes()) {
            if name == "key" {
                if token.is_some() || value.trim().is_empty() {
                    return PresentedToken::Malformed;
                }
                token = Some(value.into_owned());
            }
        }
    }
    token.map_or(PresentedToken::Missing, PresentedToken::Token)
}

/// Writes `last_used` of `client_id` on the blocking pool without waiting for it: the request
/// never waits on the database (a locked one would stall it up to the busy timeout). Best
/// effort: a failed write is dropped, the in-memory throttle already allows the next try 30 s on.
fn touch(llm: &Arc<LlmRuntime>, client_id: String) {
    let llm = Arc::clone(llm);
    drop(tokio::task::spawn_blocking(move || {
        let connection = llm.conn()?;
        write(&connection, |tx| {
            store::touch_client(tx, &client_id, now_ms())
        })
    }));
}

/// Whether the request is the Verify test request: it comes from loopback and carries a secret
/// the core minted (one shot, see [`crate::llm::client_watch`]).
fn is_verify_request(context: &Context, parts: &hyper::http::request::Parts) -> bool {
    context.peer.ip().is_loopback()
        && parts
            .headers
            .get(crate::llm::client_watch::VERIFY_HEADER)
            .and_then(|value| value.to_str().ok())
            .is_some_and(|secret| context.llm.services.client_watch.verify.consume(secret))
}

/// Authenticates the request of `context`: sets its identity, or returns the refusal response.
///
/// A token that matches no active client (unknown, rotated away, revoked) is a 401 whatever
/// `require_token` says; only a request that presents no credential at all is anonymous when
/// it is off. Malformed credentials are counted and refused like an unknown token. Refusals of a
/// presented token are counted per (peer, token hash) on loopback and per peer in LAN mode; a
/// request without a token is refused without counting, and a valid token is never throttled.
pub(super) async fn authorize(
    context: &Context,
    parts: &hyper::http::request::Parts,
    route: &super::handlers::Route,
) -> Option<Response<GatewayBody>> {
    let family = route.family();
    // Extra allowed hosts require tokens whatever `require_token` says.
    let require = context.llm.settings().ai.gateway.token_required();
    let token = presented_token(parts);
    let outcome = match &token {
        PresentedToken::Missing => Ok(Err(Reason::Missing)),
        PresentedToken::Malformed => Ok(Err(Reason::Unknown)),
        PresentedToken::Token(token) => context.llm.client_hashes().await.map(|hashes| {
            match records::match_token(&hashes, token) {
                TokenLookup::Active(client) => Ok(client),
                TokenLookup::Revoked => Err(Reason::Revoked),
                TokenLookup::Unknown => Err(Reason::Unknown),
            }
        }),
    };
    let outcome = match outcome {
        Ok(outcome) => outcome,
        Err(error) => return Some(unavailable(&error, family)),
    };
    let reason = match outcome {
        Ok(client) => {
            if let PresentedToken::Token(token) = &token {
                context.shared.seen_tokens.note(token);
            }
            if is_verify_request(context, parts) {
                // The Verify test request of the client use case: logged
                // as a probe, never a "first request" and never a `last_used` write.
                context.mark_probe();
            } else if context.shared.touches.due(&client.id, Instant::now()) {
                // The first-request mark waits for the logged outcome (see `logwriter`).
                touch(&context.llm, client.id.clone());
            }
            context.set_identity(Identity::Client(Arc::new(client)));
            return None;
        }
        Err(Reason::Missing) if !require => {
            context.set_identity(Identity::Anonymous);
            return None;
        }
        Err(reason) => reason,
    };
    context
        .shared
        .auth_failures
        .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let peer = context.peer.ip();
    // The key never holds the token itself, only its hash.
    let key = match &token {
        PresentedToken::Missing => None,
        PresentedToken::Malformed if context.shared.lan => Some(peer.to_string()),
        PresentedToken::Malformed => Some(format!("{peer}#malformed")),
        PresentedToken::Token(_) if context.shared.lan => Some(peer.to_string()),
        PresentedToken::Token(token) => Some(format!(
            "{peer}#{}",
            spanbay_base::crypto::sha256_hex(token.as_bytes())
        )),
    };
    let verdict = context
        .shared
        .throttle
        .failed(peer, key.as_deref(), Instant::now());
    let (refusal, log) = match verdict {
        Verdict::Unauthorized { log } => (Refusal::Token(reason), log),
        Verdict::Throttled { retry_after_s, log } => (Refusal::Throttled { retry_after_s }, log),
    };
    Some(context.refuse(&refusal, route, None, log))
}

/// The answer when the client list cannot be read: a server error, not a 401 (the caller did
/// nothing wrong).
fn unavailable(error: &AppError, family: Option<Protocol>) -> Response<GatewayBody> {
    error_response(
        family,
        500,
        &format!(
            "The gateway cannot read its client list: {}",
            error.message()
        ),
        "api_error",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parts(request: hyper::Request<()>) -> hyper::http::request::Parts {
        request.into_parts().0
    }

    #[test]
    fn the_token_comes_from_each_carrier_and_repeats_are_malformed() {
        let bearer = parts(
            hyper::Request::get("/v1/models")
                .header("authorization", "Bearer  pd_x ")
                .body(())
                .unwrap(),
        );
        assert_eq!(
            presented_token(&bearer),
            PresentedToken::Token("pd_x".into())
        );
        let api_key = parts(
            hyper::Request::get("/v1/models")
                .header("x-api-key", "pd_y")
                .body(())
                .unwrap(),
        );
        assert_eq!(
            presented_token(&api_key),
            PresentedToken::Token("pd_y".into())
        );
        let goog = parts(
            hyper::Request::get("/v1beta/models")
                .header("x-goog-api-key", "pd_z")
                .body(())
                .unwrap(),
        );
        assert_eq!(presented_token(&goog), PresentedToken::Token("pd_z".into()));
        let query = parts(
            hyper::Request::get("/v1beta/models?a=1&key=pd_q%2B")
                .body(())
                .unwrap(),
        );
        assert_eq!(
            presented_token(&query),
            PresentedToken::Token("pd_q+".into())
        );
        let repeated = parts(
            hyper::Request::get("/v1/models")
                .header("x-api-key", "a")
                .header("x-api-key", "a")
                .body(())
                .unwrap(),
        );
        assert_eq!(presented_token(&repeated), PresentedToken::Malformed);
        let none = parts(hyper::Request::get("/v1/models").body(()).unwrap());
        assert_eq!(presented_token(&none), PresentedToken::Missing);
    }

    #[test]
    fn last_used_is_due_once_per_thirty_seconds_per_client() {
        let book = TouchBook::default();
        let start = Instant::now();
        assert!(book.due("a", start));
        for second in 1..30 {
            assert!(!book.due("a", start + Duration::from_secs(second)));
        }
        assert!(book.due("a", start + Duration::from_secs(30)));
        assert!(book.due("b", start), "per client");
    }

    #[test]
    fn seen_tokens_are_bounded_and_deduplicated() {
        let seen = SeenTokens::default();
        for index in 0..MAX_SEEN_TOKENS + 5 {
            seen.note(&format!("token-{index}"));
            seen.note("token-0");
        }
        let tokens = seen.snapshot();
        assert_eq!(tokens.len(), MAX_SEEN_TOKENS);
        assert!(tokens.contains(&format!("token-{}", MAX_SEEN_TOKENS + 4)));
    }
}
