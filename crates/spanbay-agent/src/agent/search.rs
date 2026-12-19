//! Pluggable web search for the agent's `web_search` tool.
//!
//! Turn a query into a short list of [`SearchHit`]s through the backend
//! chosen in Settings (Brave Search, Tavily, a SearXNG instance, DuckDuckGo's keyless HTML
//! fallback, or `Auto`: the first of Brave, Tavily, SearXNG that has its key or URL, else
//! DuckDuckGo) and render them as a numbered, citable tool result for the model. A provider's
//! native search is chosen by the runner before any tool call and never reaches this module.
//! API keys travel only in request headers and never appear in error text.

use std::time::Duration;

use futures_util::StreamExt;
use reqwest::header::{ACCEPT, CONTENT_TYPE, USER_AGENT};
use serde_json::{Value, json};
use url::Url;

use spanbay_agent_policy::untrusted::sanitize_untrusted;
use spanbay_base::{
    cancel::{CancelToken, until_cancelled},
    error::AppError,
};
use spanbay_llm::llm::hub::{HubCitation, HubPart};
use spanbay_model::settings::{AiSearchSettings, SearchBackend};

use super::fetch::decode_entities;
use super::tools::ToolOutput;

const REQUEST_TIMEOUT: Duration = Duration::from_secs(20);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const DDG_TIMEOUT: Duration = Duration::from_secs(10);
/// Largest DuckDuckGo page read; the result list is at the top.
const DDG_MAX_BODY: usize = 256 * 1024;
const MAX_QUERY_CHARS: usize = 400;
const MAX_RESULTS: usize = 10;
const TAVILY_URL: &str = "https://api.tavily.com/search";
const BRAVE_URL: &str = "https://api.search.brave.com/res/v1/web/search";
const DDG_URL: &str = "https://html.duckduckgo.com/html/";
/// DuckDuckGo's HTML endpoint turns away the bare `SpanBay` agent more often than a browser-like one.
const DDG_USER_AGENT: &str = "Mozilla/5.0 (compatible; SpanBay)";

/// Which backend to call, with its credentials and API endpoints.
#[derive(Clone)]
pub struct SearchConfig {
    /// The selected backend; `Auto` picks the first usable one ([`SearchConfig::resolved`]).
    pub backend: SearchBackend,
    pub tavily_api_key: String,
    /// Brave Search API key.
    pub brave_api_key: String,
    /// SearXNG base URL (no trailing `/search`).
    pub searxng_base_url: String,
    /// Tavily endpoint; tests point it at a local server.
    pub tavily_url: String,
    /// Brave endpoint; tests point it at a local server.
    pub brave_url: String,
    /// DuckDuckGo HTML endpoint; tests point it at a local server.
    pub ddg_url: String,
    /// "Use DuckDuckGo when no search key is set": without it `Auto` never contacts DuckDuckGo.
    pub use_duckduckgo: bool,
}

// Hand-written so a stray `{:?}` can never print the API keys.
impl std::fmt::Debug for SearchConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SearchConfig")
            .field("backend", &self.backend)
            .field("searxng_base_url", &self.searxng_base_url)
            .finish_non_exhaustive()
    }
}

impl SearchConfig {
    /// Builds the production config (real endpoints) from the search settings and the two API
    /// keys, which the caller reads from the secret store (empty when unset).
    #[must_use]
    pub fn from_settings(
        search: &AiSearchSettings,
        tavily_api_key: String,
        brave_api_key: String,
    ) -> Self {
        Self {
            backend: search.backend,
            tavily_api_key,
            brave_api_key,
            searxng_base_url: search.searxng_base_url.clone(),
            tavily_url: TAVILY_URL.to_owned(),
            brave_url: BRAVE_URL.to_owned(),
            ddg_url: DDG_URL.to_owned(),
            use_duckduckgo: search.use_duckduckgo,
        }
    }

    /// The backend a search runs on, in this order: the chosen one; for `Auto` the first
    /// of Brave (key), Tavily (key), SearXNG (URL) that is set, then DuckDuckGo only when the
    /// user switched it on. `None` means nothing is available. Choosing `duckduckgo` explicitly is
    /// the same opt-in.
    #[must_use]
    pub fn resolved(&self) -> Option<SearchBackend> {
        match self.backend {
            SearchBackend::Auto if !self.brave_api_key.trim().is_empty() => {
                Some(SearchBackend::Brave)
            }
            SearchBackend::Auto if !self.tavily_api_key.trim().is_empty() => {
                Some(SearchBackend::Tavily)
            }
            SearchBackend::Auto if !self.searxng_base_url.trim().is_empty() => {
                Some(SearchBackend::Searxng)
            }
            SearchBackend::Auto => self.use_duckduckgo.then_some(SearchBackend::DuckDuckGo),
            chosen => Some(chosen),
        }
    }

    /// Whether [`web_search`] can run: a backend resolved and it has its key (or base URL).
    #[must_use]
    pub fn is_configured(&self) -> bool {
        let required = match self.resolved() {
            None => return false,
            Some(SearchBackend::Tavily) => &self.tavily_api_key,
            Some(SearchBackend::Brave) => &self.brave_api_key,
            Some(SearchBackend::Searxng) => &self.searxng_base_url,
            Some(SearchBackend::Auto | SearchBackend::DuckDuckGo) => return true,
        };
        !required.trim().is_empty()
    }

    /// Why [`web_search`] cannot run, naming the Settings entry to fill in.
    fn not_configured(&self) -> AppError {
        let missing = match self.resolved() {
            Some(SearchBackend::Tavily) => "add the Tavily API key",
            Some(SearchBackend::Brave) => "add the Brave Search API key",
            Some(SearchBackend::Searxng) => "add the SearXNG URL",
            Some(SearchBackend::Auto | SearchBackend::DuckDuckGo) | None => {
                return AppError::validation(NO_BACKEND);
            }
        };
        AppError::validation(format!(
            "web search is not configured: {missing} in Settings > AI > Agent"
        ))
    }
}

/// What the tool says when no search backend is available (Settings > AI > Agent).
pub const NO_BACKEND: &str = "No search backend is set up. Add a Brave, Tavily or SearXNG key or URL, or turn on \"Use DuckDuckGo when no search key is set\", in Settings > AI > Agent.";

/// One search result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchHit {
    /// Page title.
    pub title: String,
    /// Page URL.
    pub url: String,
    /// Short excerpt.
    pub snippet: String,
}

/// The HTTP client search requests use: 5 s connect timeout, no redirects, and `proxy`
/// (an `http`/`https`/`socks5`/`socks5h` URL) when non-blank.
///
/// # Errors
/// Validation for an unusable proxy URL (never echoed), `Network` when the client cannot be built.
#[cfg(test)]
pub fn http_client(proxy: Option<&str>) -> Result<reqwest::Client, AppError> {
    http_client_with_ca(proxy, "")
}

/// Builds the search HTTP client with an optional custom PEM CA bundle (used when an active
/// Global Profile or Settings supplies extra trusted roots). TLS verification is always enforced.
pub fn http_client_with_ca(
    proxy: Option<&str>,
    ca_bundle_path: &str,
) -> Result<reqwest::Client, AppError> {
    let mut builder = reqwest::Client::builder()
        .connect_timeout(CONNECT_TIMEOUT)
        .redirect(reqwest::redirect::Policy::none())
        .user_agent("SpanBay");
    for root in crate::agent::load_ca_roots(ca_bundle_path.trim())? {
        builder = builder.add_root_certificate(root);
    }
    let proxy = proxy.map(str::trim).filter(|proxy| !proxy.is_empty());
    let mut proxied = false;
    if proxy.is_some_and(|proxy| proxy.eq_ignore_ascii_case(spanbay_base::proxy_url::DIRECT)) {
        // Settings › Network "None": not even the system proxy.
        builder = builder.no_proxy();
    } else if let Some(proxy) = proxy {
        let proxy = reqwest::Proxy::all(proxy)
            .map_err(|_| AppError::validation("the network proxy URL is invalid"))?;
        builder = builder.proxy(proxy);
        proxied = true;
    }
    if !proxied {
        builder = builder.dns_resolver(std::sync::Arc::new(crate::agent::mcp::GuardedResolver));
    }
    builder.build().map_err(|error| {
        AppError::network(format!(
            "could not build the HTTP client: {}",
            error.without_url()
        ))
    })
}

/// Searches the web through the configured backend; `max_results` is clamped to `1..=10`.
///
/// # Errors
/// Validation for a blank/over-long query or a missing key/URL (the text names the Settings entry),
/// `Network` for transport failures and non-2xx answers (the keyless DuckDuckGo fallback says it
/// is unreliable), `Cancelled` when `cancel` fires.
pub async fn web_search(
    config: &SearchConfig,
    client: &reqwest::Client,
    query: &str,
    max_results: usize,
    cancel: Option<&CancelToken>,
) -> Result<Vec<SearchHit>, AppError> {
    let query = query.trim();
    if query.is_empty() {
        return Err(AppError::validation("search query must not be blank"));
    }
    if query.chars().count() > MAX_QUERY_CHARS {
        return Err(AppError::validation(format!(
            "search query is longer than {MAX_QUERY_CHARS} characters"
        )));
    }
    if !config.is_configured() {
        return Err(config.not_configured());
    }
    let limit = max_results.clamp(1, MAX_RESULTS);
    until_cancelled(cancel, search(config, client, query, limit))
        .await
        .unwrap_or_else(|| Err(AppError::cancelled()))
}

async fn search(
    config: &SearchConfig,
    client: &reqwest::Client,
    query: &str,
    limit: usize,
) -> Result<Vec<SearchHit>, AppError> {
    match config.resolved() {
        None => Err(AppError::validation(NO_BACKEND)),
        Some(SearchBackend::Auto | SearchBackend::DuckDuckGo) => {
            duckduckgo(config, client, query, limit).await
        }
        Some(SearchBackend::Tavily) => {
            let body = json!({ "query": query, "max_results": limit, "search_depth": "basic" });
            let request = client
                .post(&config.tavily_url)
                .bearer_auth(config.tavily_api_key.trim())
                .header(CONTENT_TYPE, "application/json")
                .body(body.to_string());
            let value = send_json(request, "Tavily").await?;
            Ok(parse_hits(&value["results"], "content", limit, false))
        }
        Some(SearchBackend::Brave) => {
            let url = with_query(
                &config.brave_url,
                &[("q", query), ("count", &limit.to_string())],
            )?;
            let request = client
                .get(url)
                .header("X-Subscription-Token", config.brave_api_key.trim())
                .header(ACCEPT, "application/json");
            let value = send_json(request, "Brave").await?;
            Ok(parse_hits(
                &value["web"]["results"],
                "description",
                limit,
                true,
            ))
        }
        Some(SearchBackend::Searxng) => {
            let base = config.searxng_base_url.trim().trim_end_matches('/');
            let url = with_query(
                &format!("{base}/search"),
                &[("q", query), ("format", "json")],
            )?;
            if !matches!(url.scheme(), "http" | "https") {
                return Err(AppError::validation(
                    "the search endpoint URL must start with http:// or https://",
                ));
            }
            let host = url.host_str().unwrap_or_default();
            if spanbay_base::net_guard::classify_host_literal(host)
                == Some(spanbay_base::net_guard::HostClass::LinkLocalOrMetadata)
            {
                return Err(AppError::validation(format!(
                    "refusing to connect to {host}: link-local, cloud metadata, multicast, unspecified and reserved addresses are never allowed"
                )));
            }
            let value = send_json(client.get(url), "SearXNG").await?;
            Ok(parse_hits(&value["results"], "content", limit, false))
        }
    }
}

fn with_query(base: &str, pairs: &[(&str, &str)]) -> Result<Url, AppError> {
    let mut url =
        Url::parse(base).map_err(|_| AppError::validation("the search endpoint URL is invalid"))?;
    url.query_pairs_mut().extend_pairs(pairs);
    Ok(url)
}

async fn read_capped(
    response: reqwest::Response,
    max_bytes: usize,
    failed: impl Fn(reqwest::Error) -> AppError,
) -> Result<Vec<u8>, AppError> {
    let mut body = Vec::new();
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(&failed)?;
        let room = max_bytes - body.len();
        body.extend_from_slice(&chunk[..chunk.len().min(room)]);
        if chunk.len() >= room {
            break;
        }
    }
    Ok(body)
}

/// Sends `request` and parses a 2xx JSON body; the error text never carries the URL or headers.
async fn send_json(request: reqwest::RequestBuilder, backend: &str) -> Result<Value, AppError> {
    let failed = |error: reqwest::Error| {
        if error.is_timeout() {
            AppError::network(format!("{backend} request timed out"))
        } else {
            AppError::network(format!("{backend} request failed: {}", error.without_url()))
        }
    };
    let response = request
        .timeout(REQUEST_TIMEOUT)
        .send()
        .await
        .map_err(failed)?;
    let status = response.status();
    if !status.is_success() {
        return Err(AppError::network(format!(
            "{backend} returned HTTP {}",
            status.as_u16()
        )));
    }
    let bytes = read_capped(response, DDG_MAX_BODY, failed).await?;
    serde_json::from_slice(&bytes)
        .map_err(|_| AppError::network(format!("{backend} returned an invalid response")))
}

fn parse_hits(
    results: &Value,
    snippet_key: &str,
    limit: usize,
    strip_markup: bool,
) -> Vec<SearchHit> {
    let text = |item: &Value, key: &str| {
        let raw = item[key].as_str().unwrap_or_default().trim();
        if strip_markup {
            raw.replace("<strong>", "").replace("</strong>", "")
        } else {
            raw.to_owned()
        }
    };
    results
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| {
            let url = item["url"].as_str()?.trim();
            (!url.is_empty()).then(|| SearchHit {
                title: text(item, "title"),
                url: url.to_owned(),
                snippet: text(item, snippet_key),
            })
        })
        .take(limit)
        .collect()
}

/// The failure of the keyless fallback: always says it is unreliable and where to fix it.
fn ddg_failed(reason: &str) -> AppError {
    AppError::network(format!(
        "DuckDuckGo search failed ({reason}). The keyless fallback is unreliable because DuckDuckGo blocks automated queries; choose a search backend and key in Settings > AI > Agent."
    ))
}

/// Queries DuckDuckGo's HTML endpoint and scrapes the result list; best effort by nature.
async fn duckduckgo(
    config: &SearchConfig,
    client: &reqwest::Client,
    query: &str,
    limit: usize,
) -> Result<Vec<SearchHit>, AppError> {
    let failed = |error: reqwest::Error| {
        ddg_failed(&if error.is_timeout() {
            "the request timed out".to_owned()
        } else {
            format!("the request failed: {}", error.without_url())
        })
    };
    let url = with_query(&config.ddg_url, &[("q", query)])?;
    let response = client
        .get(url)
        .header(USER_AGENT, DDG_USER_AGENT)
        .header(ACCEPT, "text/html")
        .timeout(DDG_TIMEOUT)
        .send()
        .await
        .map_err(failed)?;
    let status = response.status();
    if !status.is_success() {
        return Err(ddg_failed(&format!("it returned HTTP {}", status.as_u16())));
    }
    let body = read_capped(response, DDG_MAX_BODY, failed).await?;
    parse_duckduckgo(&String::from_utf8_lossy(&body), limit)
}

/// Extracts up to `limit` hits from DuckDuckGo result markup using `dom_query`: `a.result__a`
/// carries the title and the (redirect-wrapped) link, the following `a.result__snippet` the
/// excerpt. Ads are skipped.
fn parse_duckduckgo(html: &str, limit: usize) -> Result<Vec<SearchHit>, AppError> {
    let doc = dom_query::Document::from(html);
    let mut hits: Vec<SearchHit> = Vec::new();
    // A snippet is expected next: false after an ad or once the snippet is read.
    let mut open = false;
    for anchor in doc.select("a.result__a, a.result__snippet").iter() {
        if anchor.has_class("result__a") {
            if hits.len() >= limit {
                break;
            }
            let url = anchor
                .attr("href")
                .and_then(|href| resolve_duckduckgo_link(&href));
            open = url.is_some();
            if let Some(url) = url {
                hits.push(SearchHit {
                    title: anchor
                        .text()
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" "),
                    url,
                    snippet: String::new(),
                });
            }
        } else if open && anchor.has_class("result__snippet") {
            if let Some(hit) = hits.last_mut() {
                hit.snippet = anchor
                    .text()
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ");
            }
            open = false;
        }
    }
    if hits.is_empty() {
        return if html.contains("no-results") {
            Ok(hits)
        } else if html.contains("anomaly") {
            Err(ddg_failed("blocked: it asked for a bot check"))
        } else {
            Err(ddg_failed("its page layout was not recognised"))
        };
    }
    Ok(hits)
}

/// The target of a result link: DuckDuckGo wraps results as `//duckduckgo.com/l/?uddg=<target>`,
/// ads go through `y.js` (no `uddg`, skipped), anything else is taken as the direct link.
fn resolve_duckduckgo_link(href: &str) -> Option<String> {
    let link = Url::parse("https://duckduckgo.com/")
        .ok()?
        .join(&decode_entities(href.trim()))
        .ok()?;
    let host = link.host_str()?;
    let target = if host == "duckduckgo.com" || host.ends_with(".duckduckgo.com") {
        link.query_pairs()
            .find(|(key, _)| key == "uddg")?
            .1
            .into_owned()
    } else {
        link.into()
    };
    Url::parse(&target)
        .ok()
        .filter(|target| matches!(target.scheme(), "http" | "https") && target.has_host())
        .map(String::from)
}

/// Renders hits as a numbered plain-text list for the model; titles and snippets are page text,
/// so their hidden characters are made visible (`sanitize_untrusted`).
fn format_hits(hits: &[SearchHit]) -> String {
    hits.iter()
        .enumerate()
        .map(|(index, hit)| {
            let mut entry = format!(
                "{}. {}\n   {}",
                index + 1,
                sanitize_untrusted(&hit.title),
                sanitize_untrusted(&hit.url)
            );
            if !hit.snippet.is_empty() {
                entry.push_str("\n   ");
                entry.push_str(&sanitize_untrusted(&hit.snippet));
            }
            entry
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// The tool result for `hits`: one text part listing them (title, URL, snippet) whose citations
/// carry one source per hit, so the UI can render the sources next to the answer. It is external
/// data ([`ToolOutput::external`]).
#[must_use]
pub fn search_output(query: &str, hits: &[SearchHit]) -> ToolOutput {
    if hits.is_empty() {
        return ToolOutput::text(format!("No results for \"{query}\"."));
    }
    let citations = hits
        .iter()
        .map(|hit| HubCitation {
            url: hit.url.clone(),
            title: hit.title.clone(),
            snippet: (!hit.snippet.is_empty()).then(|| hit.snippet.clone()),
            start_index: None,
            end_index: None,
        })
        .collect();
    ToolOutput {
        parts: vec![HubPart::Text {
            text: format_hits(hits),
            signature: None,
            origin: None,
            citations,
        }],
        is_error: false,
        meta: None,
        external: true,
        cap: None,
        exit_code: None,
    }
}

#[cfg(test)]
mod tests;
