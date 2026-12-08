//! Request model helpers: URL/query/path-variable sync, new/normalised drafts and effective auth.
//!
//! Single responsibility: every rule about what a request *is* while it is being edited, so a
//! shell re-implements none of it. Three files: [`url_sync`] (URL text ⇄ Params table ⇄ path
//! variables), [`draft`] (defaults, templates, normalisation, history → draft) and
//! [`effective_auth`] (what an `Inherit` auth resolves to, and the `Authorization` preview).
//! The AI API mode rules (HTTP ⇄ AI switch, the `{{provider key}}` send guard) live in
//! `workspace::ai_request` and are re-exported here as `request_switch_mode` and
//! `request_ensure_sendable`; a draft is a plain `Request`, so `mode` and `ai` travel through
//! every function of this module untouched, and URL sync treats the non-routable label of a
//! provider target like any other URL text.
//!
//! # URL sync contract
//!
//! URL sync runs synchronously on every keystroke (`sync_request_url`, `url_with_query_params`,
//! `query_params_from_url`, `path_variable_names`, `merge_path_variables`) and is pinned by
//! `fixtures/url-sync-cases.json` (verified by
//! `crates/spanbay-core/tests/rule_conformance/url_sync_fixture.rs`). The core is the
//! specification: when a case changes, the fixture is updated alongside this module.
//!
//! # URL and token rules
//!
//! * One `{{variable}}` token definition everywhere: `{{`, one or more characters that are
//!   neither `{` nor `}`, `}}`. Tokens are never encoded or decoded; they keep `+`, `%`, `&`, `=`
//!   and spaces untouched in both directions.
//! * Query encoding is the `encodeURIComponent` set (everything but `A-Za-z0-9-_.!~*'()` is
//!   `%XX`, a space is `%20`, never `+`), outside tokens. The executor (`executor/request.rs`)
//!   re-serialises with `application/x-www-form-urlencoded` at send time, but it first *decodes*
//!   the URL text with the same form decoding used here (`+` and `%20` are both a space,
//!   `%2B` is `+`), so the URL bar text and the sent request always carry identical keys and
//!   values; the bar keeps the readable `%20` form.
//! * The query is the text after the first `?` **before** the first `#`. A URL without a `?` has
//!   no URL-backed rows.
//! * Editing the URL keeps the rows the URL cannot represent (disabled rows and enabled rows
//!   with a blank key), appended after the rows parsed from the URL.
//! * Path variable names: a `:name` only counts right after a `/` (or at the start), exactly
//!   where the executor substitutes it, so `host:port` and `a:b` are not variables; names are
//!   listed in URL order.

mod draft;
mod effective_auth;
mod url_sync;
pub(crate) use url_sync::{encode_component, map_outside_tokens};

pub use draft::draft_normalize;
pub use effective_auth::{
    AuthPreview, AuthPreviewLocation, AuthSource, EffectiveAuth, EffectiveAuthInput,
    request_effective_auth,
};
pub use url_sync::{
    UrlSyncEdit, UrlSyncInput, UrlSyncOutput, merge_path_variables, path_variable_names,
    query_params_from_url, sync_request_url, url_with_query_params,
};

pub use crate::workspace::ai_request::{
    ensure_sendable as request_ensure_sendable, switch_mode as request_switch_mode,
};

#[cfg(test)]
mod ai_mode_tests;
