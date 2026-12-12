//! Tab enums and public model re-exports for `RequestsView`.

use std::collections::HashMap;

use spanbay_desktop::core::model::ai_request::RequestMode;
use spanbay_desktop::core::model::{
    AuthConfig, Folder, HttpMethod, Request, RequestBody, SidebarRequest,
};
use spanbay_desktop::state::palette::contains_case_insensitive;

pub use super::model_ai::*;
pub use super::model_tabs::*;

/// HTTP request editor sub-tabs (matching SpanBay prototype & `TabSession::EditorTab`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HttpEdTab {
    #[default]
    Params,
    Headers,
    Auth,
    Body,
    Assertions,
    Scripts,
    Network,
    Docs,
}

impl HttpEdTab {
    #[must_use]
    pub const fn index(self) -> usize {
        match self {
            Self::Params => 0,
            Self::Headers => 1,
            Self::Auth => 2,
            Self::Body => 3,
            Self::Assertions => 4,
            Self::Scripts => 5,
            Self::Network => 6,
            Self::Docs => 7,
        }
    }

    #[must_use]
    pub const fn from_index(idx: usize) -> Self {
        match idx {
            1 => Self::Headers,
            2 => Self::Auth,
            3 => Self::Body,
            4 => Self::Assertions,
            5 => Self::Scripts,
            6 => Self::Network,
            7 => Self::Docs,
            _ => Self::Params,
        }
    }
}

/// HTTP response inspector sub-tabs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HttpRespTab {
    #[default]
    Body,
    Headers,
    Cookies,
    Trace,
    Tests,
}

impl HttpRespTab {
    #[must_use]
    pub const fn index(self) -> usize {
        match self {
            Self::Body => 0,
            Self::Headers => 1,
            Self::Cookies => 2,
            Self::Trace => 3,
            Self::Tests => 4,
        }
    }

    #[must_use]
    pub const fn from_index(idx: usize) -> Self {
        match idx {
            1 => Self::Headers,
            2 => Self::Cookies,
            3 => Self::Trace,
            4 => Self::Tests,
            _ => Self::Body,
        }
    }
}

/// AI API request editor sub-tabs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AiEdTab {
    #[default]
    Messages,
    Params,
    Tools,
    RawJson,
    Assertions,
    Scripts,
}

impl AiEdTab {
    #[must_use]
    pub const fn index(self) -> usize {
        match self {
            Self::Messages => 0,
            Self::Params => 1,
            Self::Tools => 2,
            Self::RawJson => 3,
            Self::Assertions => 4,
            Self::Scripts => 5,
        }
    }

    #[must_use]
    pub const fn from_index(idx: usize) -> Self {
        match idx {
            1 => Self::Params,
            2 => Self::Tools,
            3 => Self::RawJson,
            4 => Self::Assertions,
            5 => Self::Scripts,
            _ => Self::Messages,
        }
    }
}

/// AI API response inspector sub-tabs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AiRespTab {
    #[default]
    Merged,
    Events,
    Raw,
    Headers,
    Timing,
    Tests,
    Usage,
    Compare,
}

impl AiRespTab {
    #[must_use]
    pub const fn index(self) -> usize {
        match self {
            Self::Merged => 0,
            Self::Events => 1,
            Self::Raw => 2,
            Self::Headers => 3,
            Self::Timing => 4,
            Self::Tests => 5,
            Self::Usage => 6,
            Self::Compare => 7,
        }
    }

    #[must_use]
    pub const fn from_index(idx: usize) -> Self {
        match idx {
            1 => Self::Events,
            2 => Self::Raw,
            3 => Self::Headers,
            4 => Self::Timing,
            5 => Self::Tests,
            6 => Self::Usage,
            7 => Self::Compare,
            _ => Self::Merged,
        }
    }
}

/// Body mode selector for HTTP requests.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BodyKind {
    #[default]
    None,
    Json,
    Raw,
    Form,
    Multipart,
    Graphql,
    Binary,
}

impl BodyKind {
    #[must_use]
    pub const fn from_body(body: &RequestBody) -> Self {
        match body {
            RequestBody::None => Self::None,
            RequestBody::Json { .. } => Self::Json,
            RequestBody::RawText { .. } => Self::Raw,
            RequestBody::FormUrlEncoded { .. } => Self::Form,
            RequestBody::Multipart { .. } => Self::Multipart,
            RequestBody::Graphql { .. } => Self::Graphql,
            RequestBody::Binary { .. } => Self::Binary,
        }
    }

    /// Position in the body-type segments. GraphQL is not a segment: it is chosen with the
    /// request type selector (HTTP / GraphQL / AI) and has its own query + variables editor.
    #[must_use]
    pub const fn index(self) -> Option<usize> {
        match self {
            Self::None => Some(0),
            Self::Json => Some(1),
            Self::Raw => Some(2),
            Self::Form => Some(3),
            Self::Multipart => Some(4),
            Self::Binary => Some(5),
            Self::Graphql => None,
        }
    }

    #[must_use]
    pub const fn from_index(idx: usize) -> Self {
        match idx {
            1 => Self::Json,
            2 => Self::Raw,
            3 => Self::Form,
            4 => Self::Multipart,
            5 => Self::Binary,
            _ => Self::None,
        }
    }
}

/// Request type picked in the identity strip; GraphQL is an HTTP request with a GraphQL body.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RequestType {
    Http,
    Graphql,
    Ai,
}

impl RequestType {
    #[must_use]
    pub const fn of(req: &spanbay_desktop::core::model::Request) -> Self {
        match (&req.mode, &req.body) {
            (RequestMode::AiApi, _) => Self::Ai,
            (_, RequestBody::Graphql { .. }) => Self::Graphql,
            _ => Self::Http,
        }
    }

    #[must_use]
    pub const fn index(self) -> usize {
        match self {
            Self::Http => 0,
            Self::Graphql => 1,
            Self::Ai => 2,
        }
    }

    #[must_use]
    pub const fn from_index(idx: usize) -> Self {
        match idx {
            1 => Self::Graphql,
            2 => Self::Ai,
            _ => Self::Http,
        }
    }
}

/// All 8 core authentication schemes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AuthKind {
    #[default]
    Inherit,
    None,
    Bearer,
    Basic,
    ApiKey,
    OAuth2,
    Digest,
    AwsSigV4,
}

impl AuthKind {
    #[must_use]
    pub const fn from_auth(auth: &AuthConfig) -> Self {
        match auth {
            AuthConfig::Inherit => Self::Inherit,
            AuthConfig::None => Self::None,
            AuthConfig::Bearer { .. } => Self::Bearer,
            AuthConfig::Basic { .. } => Self::Basic,
            AuthConfig::ApiKey { .. } => Self::ApiKey,
            AuthConfig::OAuth2 { .. } => Self::OAuth2,
            AuthConfig::Digest { .. } => Self::Digest,
            AuthConfig::AwsSignatureV4 { .. } => Self::AwsSigV4,
        }
    }

    #[must_use]
    pub const fn index(self) -> usize {
        match self {
            Self::Inherit => 0,
            Self::None => 1,
            Self::Bearer => 2,
            Self::Basic => 3,
            Self::ApiKey => 4,
            Self::OAuth2 => 5,
            Self::Digest => 6,
            Self::AwsSigV4 => 7,
        }
    }

    #[must_use]
    pub const fn from_index(idx: usize) -> Self {
        match idx {
            1 => Self::None,
            2 => Self::Bearer,
            3 => Self::Basic,
            4 => Self::ApiKey,
            5 => Self::OAuth2,
            6 => Self::Digest,
            7 => Self::AwsSigV4,
            _ => Self::Inherit,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ScriptSubTab {
    Pre,
    #[default]
    Post,
}

/// Request protocol/mode template for immediately opening a new untitled draft tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NewRequestKind {
    #[default]
    Http,
    Graphql,
    AiApi,
}

/// Ordered entries in the Requests sidebar `+ New` anchored menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NewMenuEntry {
    Http,
    Graphql,
    AiApi,
    Collection,
    Folder,
}

impl NewMenuEntry {
    pub const ALL: [Self; 5] = [
        Self::Http,
        Self::Graphql,
        Self::AiApi,
        Self::Collection,
        Self::Folder,
    ];

    pub const WITHOUT_FOLDER: [Self; 4] =
        [Self::Http, Self::Graphql, Self::AiApi, Self::Collection];

    #[must_use]
    pub const fn index(self) -> usize {
        match self {
            Self::Http => 0,
            Self::Graphql => 1,
            Self::AiApi => 2,
            Self::Collection => 3,
            Self::Folder => 4,
        }
    }
}

/// Pre-indexed sidebar hierarchy (`collection -> root folders / requests`, `folder -> child
/// folders / requests`, unfiled buckets, and agent-modified count) so `render_sidebar` never
/// performs O(C·R) or O(F·(F+R)) linear scans per frame.
#[derive(Debug, Clone, Default)]
pub struct SidebarTreeIndex {
    pub requests_by_collection: HashMap<String, Vec<usize>>,
    pub root_requests_by_collection: HashMap<String, Vec<usize>>,
    pub requests_by_folder: HashMap<String, Vec<usize>>,
    pub root_folders_by_collection: HashMap<String, Vec<usize>>,
    pub child_folders_by_parent: HashMap<String, Vec<usize>>,
    pub unfiled_http: Vec<usize>,
    pub unfiled_ai: Vec<usize>,
    pub agent_touched_count: usize,
}

impl SidebarTreeIndex {
    #[must_use]
    pub fn rebuild(folders: &[Folder], requests: &[SidebarRequest]) -> Self {
        let mut idx = Self::default();
        for (fi, folder) in folders.iter().enumerate() {
            if let Some(parent) = &folder.parent_folder_id {
                idx.child_folders_by_parent
                    .entry(parent.as_str().to_owned())
                    .or_default()
                    .push(fi);
            } else {
                idx.root_folders_by_collection
                    .entry(folder.collection_id.as_str().to_owned())
                    .or_default()
                    .push(fi);
            }
        }
        for (ri, req) in requests.iter().enumerate() {
            if req.agent_touched_ms.is_some() {
                idx.agent_touched_count += 1;
            }
            if let Some(cid) = &req.collection_id {
                idx.requests_by_collection
                    .entry(cid.as_str().to_owned())
                    .or_default()
                    .push(ri);
                if let Some(fid) = &req.folder_id {
                    idx.requests_by_folder
                        .entry(fid.as_str().to_owned())
                        .or_default()
                        .push(ri);
                } else {
                    idx.root_requests_by_collection
                        .entry(cid.as_str().to_owned())
                        .or_default()
                        .push(ri);
                }
            } else if req.mode == RequestMode::AiApi {
                idx.unfiled_ai.push(ri);
            } else {
                idx.unfiled_http.push(ri);
            }
        }
        idx
    }
}

#[must_use]
pub fn matches_sidebar_request(
    req: &SidebarRequest,
    query_lower: &str,
    agent_touched_only: bool,
) -> bool {
    if agent_touched_only && req.agent_touched_ms.is_none() {
        return false;
    }
    if query_lower.is_empty() {
        return true;
    }
    contains_case_insensitive(&req.name, query_lower)
        || contains_case_insensitive(&req.url, query_lower)
        || contains_case_insensitive(req.method.as_str(), query_lower)
}

/// GraphQL body for a request switched to GraphQL; a `{"query", "variables"}` JSON body carries
/// over, anything else starts from an empty query.
#[must_use]
pub fn graphql_body_from(body: &RequestBody) -> RequestBody {
    let parsed = match body {
        RequestBody::Json { content } => serde_json::from_str::<serde_json::Value>(content).ok(),
        _ => None,
    };
    let field = |key: &str| parsed.as_ref().and_then(|v| v.get(key));
    let query = field("query")
        .and_then(serde_json::Value::as_str)
        .map_or_else(|| "query {\n  \n}".to_owned(), str::to_owned);
    let variables = field("variables")
        .filter(|v| !v.is_null())
        .and_then(|v| serde_json::to_string_pretty(v).ok())
        .unwrap_or_else(|| "{}".to_owned());
    let operation_name = field("operationName")
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned);
    RequestBody::Graphql {
        query,
        variables_json: Some(variables),
        operation_name,
    }
}

/// JSON body (`{"query", "variables", "operationName"?}`, the GraphQL-over-HTTP shape) for a
/// GraphQL request switched to plain HTTP. Variables that are not valid JSON are kept as a string.
#[must_use]
pub fn json_body_from_graphql(
    query: &str,
    variables_json: Option<&str>,
    operation_name: Option<&str>,
) -> RequestBody {
    let variables = match variables_json.map(str::trim).filter(|v| !v.is_empty()) {
        None => serde_json::Value::Object(serde_json::Map::new()),
        Some(raw) => {
            serde_json::from_str(raw).unwrap_or_else(|_| serde_json::Value::String(raw.to_owned()))
        }
    };
    let mut doc = serde_json::json!({ "query": query, "variables": variables });
    if let Some(name) = operation_name {
        doc["operationName"] = serde_json::Value::String(name.to_owned());
    }
    RequestBody::Json {
        content: serde_json::to_string_pretty(&doc).unwrap_or_default(),
    }
}

/// The body the other mode had: the HTTP method and body a request had before it became
/// GraphQL when GraphQL could not carry them, or (in HTTP mode) the GraphQL body it had, so
/// edits made in either mode survive a switch back.
pub type HttpBodyStash = Option<(HttpMethod, RequestBody)>;

/// Whether an HTTP request converts to GraphQL and back without loss: a POSTed JSON object with
/// exactly a string `query`, and optionally `variables` and a string `operationName`.
fn carries_as_graphql(method: HttpMethod, body: &RequestBody) -> bool {
    let RequestBody::Json { content } = body else {
        return false;
    };
    let Ok(serde_json::Value::Object(doc)) = serde_json::from_str::<serde_json::Value>(content)
    else {
        return false;
    };
    method == HttpMethod::Post
        && doc.get("query").is_some_and(serde_json::Value::is_string)
        && doc
            .get("operationName")
            .is_none_or(|name| name.is_string() || name.is_null())
        && doc
            .keys()
            .all(|key| matches!(key.as_str(), "query" | "variables" | "operationName"))
}

/// Converts `draft` for an HTTP ⇄ GraphQL switch; returns `false` when nothing changes.
/// A body that converts without loss converts; any other is stashed and swapped back on the
/// next switch, the GraphQL body (with its edits) taking its place in the stash.
pub fn apply_graphql_switch(
    draft: &mut Request,
    stash: &mut HttpBodyStash,
    to_graphql: bool,
) -> bool {
    if to_graphql {
        if matches!(draft.body, RequestBody::Graphql { .. }) {
            return false;
        }
        if carries_as_graphql(draft.method, &draft.body) {
            draft.body = graphql_body_from(&draft.body);
            *stash = None;
            return true;
        }
        let body = match stash.take() {
            Some((_, body @ RequestBody::Graphql { .. })) => body,
            _ => graphql_body_from(&draft.body),
        };
        let old_body = std::mem::replace(&mut draft.body, body);
        let old_method = std::mem::replace(&mut draft.method, HttpMethod::Post);
        *stash = Some((old_method, old_body));
        return true;
    }
    let RequestBody::Graphql {
        query,
        variables_json,
        operation_name,
    } = &draft.body
    else {
        return false;
    };
    match stash.take() {
        Some((method, body)) if !matches!(body, RequestBody::Graphql { .. }) => {
            draft.method = method;
            let graphql = std::mem::replace(&mut draft.body, body);
            *stash = Some((HttpMethod::Post, graphql));
        }
        _ => {
            draft.body =
                json_body_from_graphql(query, variables_json.as_deref(), operation_name.as_deref());
        }
    }
    true
}

#[cfg(test)]
mod graphql_body_tests {
    use spanbay_desktop::core::model::{HttpMethod, Request, RequestBody};

    #[test]
    fn switching_to_graphql_and_back_restores_a_body_graphql_cannot_carry() {
        let mut req = Request::new("r", "ws", "R", "https://example.test").unwrap();
        req.method = HttpMethod::Put;
        let form = RequestBody::Binary {
            file_path: "/tmp/keep.bin".to_owned(),
            content_type: None,
        };
        req.body = form.clone();
        let mut stash = None;
        assert!(super::apply_graphql_switch(&mut req, &mut stash, true));
        assert!(matches!(req.body, RequestBody::Graphql { .. }));
        assert_eq!(req.method, HttpMethod::Post);
        if let RequestBody::Graphql { query, .. } = &mut req.body {
            *query = "{ edited }".to_owned();
        }
        assert!(super::apply_graphql_switch(&mut req, &mut stash, false));
        assert_eq!(req.body, form);
        assert_eq!(req.method, HttpMethod::Put);
        // The query edited as GraphQL comes back on the next switch.
        assert!(super::apply_graphql_switch(&mut req, &mut stash, true));
        assert!(matches!(&req.body, RequestBody::Graphql { query, .. } if query == "{ edited }"));
        assert!(super::apply_graphql_switch(&mut req, &mut stash, false));
        assert_eq!(req.body, form);
    }

    #[test]
    fn only_an_exact_graphql_shaped_body_converts_without_a_stash() {
        let mut req = Request::new("r", "ws", "R", "https://example.test").unwrap();
        req.method = HttpMethod::Post;
        let extra = RequestBody::Json {
            content: r#"{"query": "{ a }", "extensions": {"persisted": true}}"#.to_owned(),
        };
        req.body = extra.clone();
        let mut stash = None;
        assert!(super::apply_graphql_switch(&mut req, &mut stash, true));
        assert!(
            stash.is_some(),
            "a field GraphQL cannot carry stays in the stash"
        );
        assert!(super::apply_graphql_switch(&mut req, &mut stash, false));
        assert_eq!(req.body, extra);

        req.body = RequestBody::Json {
            content: r#"{"query": "{ a }", "operationName": "A"}"#.to_owned(),
        };
        stash = None;
        assert!(super::apply_graphql_switch(&mut req, &mut stash, true));
        assert!(stash.is_none());
        assert!(super::apply_graphql_switch(&mut req, &mut stash, false));
        let RequestBody::Json { content } = &req.body else {
            panic!("expected a JSON body");
        };
        assert!(content.contains("\"operationName\": \"A\""), "{content}");
    }

    #[test]
    fn a_graphql_shaped_json_body_converts_both_ways_without_a_stash() {
        let mut req = Request::new("r", "ws", "R", "https://example.test").unwrap();
        req.method = HttpMethod::Post;
        req.body = super::json_body_from_graphql("{ a }", None, None);
        let mut stash = None;
        assert!(super::apply_graphql_switch(&mut req, &mut stash, true));
        assert!(stash.is_none());
        if let RequestBody::Graphql { query, .. } = &mut req.body {
            *query = "{ b }".to_owned();
        }
        assert!(super::apply_graphql_switch(&mut req, &mut stash, false));
        let RequestBody::Json { content } = &req.body else {
            panic!("expected a JSON body");
        };
        assert!(
            content.contains("{ b }"),
            "edits made as GraphQL carry back"
        );
    }

    #[test]
    fn http_graphql_round_trip_keeps_query_and_variables() {
        let json = super::json_body_from_graphql("query Q { a }", Some(r#"{"id": 1}"#), None);
        let RequestBody::Graphql {
            query,
            variables_json,
            ..
        } = super::graphql_body_from(&json)
        else {
            panic!("expected a GraphQL body");
        };
        assert_eq!(query, "query Q { a }");
        let vars: serde_json::Value =
            serde_json::from_str(&variables_json.unwrap_or_default()).unwrap();
        assert_eq!(vars, serde_json::json!({ "id": 1 }));
    }

    #[test]
    fn invalid_variables_survive_as_text_and_plain_bodies_get_a_template() {
        let RequestBody::Json { content } =
            super::json_body_from_graphql("{ a }", Some("{oops"), None)
        else {
            panic!("expected a JSON body");
        };
        assert!(content.contains("\"{oops\""));
        let RequestBody::Graphql { query, .. } = super::graphql_body_from(&RequestBody::None)
        else {
            panic!("expected a GraphQL body");
        };
        assert!(query.starts_with("query"));
    }
}

#[cfg(test)]
mod sidebar_search_tests {
    #[test]
    fn sidebar_search_handles_unicode_lowercase_expansion() {
        let request =
            spanbay_desktop::core::model::Request::new("r", "ws", "İ", "https://example.test")
                .unwrap();
        assert!(super::matches_sidebar_request(
            &(&request).into(),
            &"İ".to_lowercase(),
            false
        ));
    }
}
