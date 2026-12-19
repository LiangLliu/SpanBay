use std::sync::mpsc;

use super::*;
use crate::agent::test_http::serve_once as serve_once_raw;

/// Answers one request with `status`/`body`; the raw request text arrives on the channel.
fn serve_once(status: &str, body: &str) -> (String, mpsc::Receiver<String>) {
    serve_once_raw(status, "application/json", body.as_bytes())
}

fn client() -> reqwest::Client {
    http_client(Some(spanbay_base::proxy_url::DIRECT)).unwrap()
}

fn config(backend: SearchBackend, url: &str) -> SearchConfig {
    SearchConfig {
        backend,
        tavily_api_key: "tvly-secret".to_owned(),
        brave_api_key: "brave-secret".to_owned(),
        searxng_base_url: format!("{url}/"),
        tavily_url: format!("{url}/search"),
        brave_url: format!("{url}/res/v1/web/search"),
        ddg_url: format!("{url}/html/"),
        use_duckduckgo: true,
    }
}

#[tokio::test]
async fn search_backends_send_their_wire_format_and_parse_hits() {
    for (backend, query, limit, response, request_prefix, auth, title, snippet, count) in [
        (
            SearchBackend::Tavily,
            "  rust  ",
            5,
            r#"{"results":[{"title":"A","url":"https://a.test","content":"alpha"},{"title":"B","url":"https://b.test","content":"beta"}]}"#,
            "POST /search ",
            "authorization: bearer tvly-secret",
            "A",
            "alpha",
            2,
        ),
        (
            SearchBackend::Brave,
            "rust lang",
            3,
            r#"{"web":{"results":[{"title":"<strong>Rust</strong> lang","url":"https://rust-lang.org","description":"A <strong>fast</strong> language"}]}}"#,
            "GET /res/v1/web/search?q=rust+lang&count=3 ",
            "x-subscription-token: brave-secret",
            "Rust lang",
            "A fast language",
            1,
        ),
        (
            SearchBackend::Searxng,
            "q",
            2,
            r#"{"results":[{"title":"1","url":"https://1.test","content":"one"},{"title":"2","url":"https://2.test","content":"two"},{"title":"3","url":"https://3.test","content":"three"}]}"#,
            "GET /search?q=q&format=json ",
            "host: 127.0.0.1:",
            "1",
            "one",
            2,
        ),
    ] {
        let (url, request) = serve_once("200 OK", response);
        let hits = web_search(&config(backend, &url), &client(), query, limit, None)
            .await
            .unwrap();
        assert_eq!(
            (hits.len(), hits[0].title.as_str(), hits[0].snippet.as_str()),
            (count, title, snippet)
        );
        let raw = request.recv().unwrap();
        assert!(raw.starts_with(request_prefix), "{raw}");
        assert!(raw.to_lowercase().contains(auth), "{raw}");
        if backend == SearchBackend::Tavily {
            let body: Value = serde_json::from_str(raw.split("\r\n\r\n").nth(1).unwrap()).unwrap();
            assert_eq!(
                body,
                json!({"query": "rust", "max_results": 5, "search_depth": "basic"})
            );
        }
    }
    for (limit, expected) in [(99, 10), (0, 1)] {
        let (url, request) = serve_once("200 OK", r#"{"results":[]}"#);
        web_search(
            &config(SearchBackend::Tavily, &url),
            &client(),
            "q",
            limit,
            None,
        )
        .await
        .unwrap();
        assert!(
            request
                .recv()
                .unwrap()
                .contains(&format!(r#""max_results":{expected}"#))
        );
    }
}

#[tokio::test]
async fn missing_keys_point_at_settings_and_bad_queries_are_validation_errors() {
    let mut cfg = config(SearchBackend::Tavily, "http://127.0.0.1:1");
    cfg.tavily_api_key = "  ".to_owned();
    assert!(!cfg.is_configured());
    let error = web_search(&cfg, &client(), "q", 3, None).await.unwrap_err();
    assert_eq!(
        error,
        AppError::validation(
            "web search is not configured: add the Tavily API key in Settings > AI > Agent"
        )
    );
    cfg.backend = SearchBackend::Brave;
    cfg.brave_api_key.clear();
    assert!(
        web_search(&cfg, &client(), "q", 3, None)
            .await
            .unwrap_err()
            .message()
            .contains("Brave Search API key in Settings > AI > Agent")
    );
    cfg.backend = SearchBackend::Searxng;
    cfg.searxng_base_url = " ".to_owned();
    assert!(
        web_search(&cfg, &client(), "q", 3, None)
            .await
            .unwrap_err()
            .message()
            .contains("SearXNG URL in Settings > AI > Agent")
    );
    cfg.backend = SearchBackend::Auto;
    cfg.tavily_api_key.clear();
    cfg.brave_api_key.clear();
    cfg.searxng_base_url.clear();
    assert!(
        cfg.is_configured(),
        "Auto without keys falls back to DuckDuckGo when the user turned it on"
    );
    assert_eq!(cfg.resolved(), Some(SearchBackend::DuckDuckGo));
    cfg.backend = SearchBackend::Tavily;
    cfg.tavily_api_key = "k".to_owned();
    assert!(cfg.is_configured());
    assert!(matches!(
        web_search(&cfg, &client(), "   ", 3, None).await,
        Err(AppError::Validation { .. })
    ));
    let long = "x".repeat(401);
    assert!(matches!(
        web_search(&cfg, &client(), &long, 3, None).await,
        Err(AppError::Validation { .. })
    ));
    // No backend chosen: the keyless fallback counts as configured.
    cfg.backend = SearchBackend::DuckDuckGo;
    assert!(cfg.is_configured());
}

#[tokio::test]
async fn search_errors_and_cancellation_never_echo_credentials() {
    for (status, body, expected) in [
        (
            "401 Unauthorized",
            r#"{"error":"bad key tvly-secret"}"#,
            "Tavily returned HTTP 401",
        ),
        (
            "500 Internal Server Error",
            "tvly-secret",
            "Tavily returned HTTP 500",
        ),
        (
            "200 OK",
            "<html>tvly-secret</html>",
            "Tavily returned an invalid response",
        ),
    ] {
        let (url, _) = serve_once(status, body);
        let error = web_search(
            &config(SearchBackend::Tavily, &url),
            &client(),
            "q",
            3,
            None,
        )
        .await
        .unwrap_err();
        assert_eq!(error, AppError::network(expected));
        assert!(!error.message().contains("secret"));
    }
    let mut cfg = config(SearchBackend::Brave, "http://127.0.0.1:1");
    cfg.brave_api_key = "bad\nkey-secret".to_owned();
    let error = web_search(&cfg, &client(), "q", 3, None).await.unwrap_err();
    assert!(matches!(error, AppError::Network { .. }));
    assert!(!error.message().contains("secret"));

    let token = CancelToken::new();
    token.cancel();
    for backend in [SearchBackend::Brave, SearchBackend::DuckDuckGo] {
        let error = web_search(
            &config(backend, "http://127.0.0.1:1"),
            &client(),
            "q",
            3,
            Some(&token),
        )
        .await
        .unwrap_err();
        assert!(error.is_cancelled());
    }
}

#[test]
fn from_settings_fills_production_endpoints_and_never_debug_prints_keys() {
    let search = AiSearchSettings {
        backend: SearchBackend::Brave,
        ..AiSearchSettings::default()
    };
    let cfg = SearchConfig::from_settings(&search, String::new(), "k".to_owned());
    assert!(cfg.is_configured());
    assert_eq!(cfg.tavily_url, "https://api.tavily.com/search");
    assert_eq!(
        cfg.brave_url,
        "https://api.search.brave.com/res/v1/web/search"
    );
    assert_eq!(cfg.ddg_url, "https://html.duckduckgo.com/html/");
    let debug = format!("{cfg:?}");
    assert!(!debug.contains("brave_api_key") && !debug.contains("\"k\""));
    let none =
        SearchConfig::from_settings(&AiSearchSettings::default(), String::new(), String::new());
    assert_eq!(none.backend, SearchBackend::Auto);
    assert!(
        !none.is_configured(),
        "DuckDuckGo is off unless the user switched it on"
    );
    let with_ddg = SearchConfig::from_settings(
        &AiSearchSettings {
            use_duckduckgo: true,
            ..AiSearchSettings::default()
        },
        String::new(),
        String::new(),
    );
    assert!(with_ddg.is_configured());
}

fn hit(title: &str, url: &str, snippet: &str) -> SearchHit {
    SearchHit {
        title: title.into(),
        url: url.into(),
        snippet: snippet.into(),
    }
}

#[test]
fn search_output_lists_numbered_hits_and_cites_every_source() {
    let hits = vec![
        hit("A", "https://a.test", "alpha"),
        hit("B", "https://b.test", ""),
    ];
    let output = search_output("q", &hits);
    assert!(!output.is_error);
    assert_eq!(
        output.text_content(),
        "1. A\n   https://a.test\n   alpha\n\n2. B\n   https://b.test"
    );
    let [HubPart::Text { citations, .. }] = output.parts.as_slice() else {
        panic!("one text part expected: {:?}", output.parts);
    };
    assert_eq!(
        citations,
        &vec![
            HubCitation {
                url: "https://a.test".into(),
                title: "A".into(),
                snippet: Some("alpha".into()),
                start_index: None,
                end_index: None,
            },
            HubCitation {
                url: "https://b.test".into(),
                title: "B".into(),
                snippet: None,
                start_index: None,
                end_index: None,
            },
        ]
    );
    let empty = search_output("rust", &[]);
    assert_eq!(empty.text_content(), "No results for \"rust\".");
    assert!(!empty.is_error);
}

#[test]
fn parse_hits_skips_entries_without_a_url_and_honours_the_limit() {
    let value = json!([
        {"title": "no url", "content": "x"},
        {"title": "blank", "url": "  ", "content": "x"},
        {"title": "1", "url": "https://1.test"},
        {"title": "2", "url": "https://2.test", "content": " two "},
        {"title": "3", "url": "https://3.test", "content": "three"},
    ]);
    assert_eq!(
        parse_hits(&value, "content", 2, false),
        vec![
            hit("1", "https://1.test", ""),
            hit("2", "https://2.test", "two")
        ]
    );
    assert!(parse_hits(&json!({"not": "an array"}), "content", 5, false).is_empty());
}

const DDG_PAGE: &str = r#"<html><body><div id="links" class="results">
<div class="result results_links results_links_deep web-result ">
  <div class="links_main links_deep result__body">
    <h2 class="result__title"><a rel="nofollow" class="result__a" href="//duckduckgo.com/l/?uddg=https%3A%2F%2Fwww.rust-lang.org%2Flearn%3Fa%3D1%26b%3D2&amp;rut=abc123">Rust <b>Programming</b> Language</a></h2>
    <a class="result__snippet" href="//duckduckgo.com/l/?uddg=https%3A%2F%2Fwww.rust-lang.org%2Flearn&amp;rut=abc123">A language empowering <b>everyone</b> to build &amp; ship.</a>
  </div>
</div>
<div class="result result--ad">
  <a rel="nofollow" class="result__a" href="https://duckduckgo.com/y.js?ad_domain=ads.test&amp;u3=zzz">Buy now</a>
  <a class="result__snippet" href="https://duckduckgo.com/y.js?ad_domain=ads.test">Ad copy</a>
</div>
<div class="result results_links web-result">
  <a class="result__a" href="https://direct.test/page">Direct &amp; plain</a>
</div>
<div class="result results_links web-result">
  <a href="/l/?uddg=http%3A%2F%2Fthird.test%2F&amp;rut=1" class="big result__a">Third</a>
  <a class="result__snippet" href="/l/?uddg=http%3A%2F%2Fthird.test%2F">Third snippet</a>
</div>
<div class="result"><a class="result__a" href="//duckduckgo.com/l/?uddg=javascript%3Aalert(1)">Bad scheme</a></div>
</div></body></html>"#;

#[test]
fn duckduckgo_results_are_parsed_and_redirects_decoded() {
    let hits = parse_duckduckgo(DDG_PAGE, 10).unwrap();
    assert_eq!(
        hits,
        vec![
            hit(
                "Rust Programming Language",
                "https://www.rust-lang.org/learn?a=1&b=2",
                "A language empowering everyone to build & ship."
            ),
            hit("Direct & plain", "https://direct.test/page", ""),
            hit("Third", "http://third.test/", "Third snippet"),
        ]
    );
    let two = parse_duckduckgo(DDG_PAGE, 1).unwrap();
    assert_eq!(two.len(), 1);
}

#[test]
fn duckduckgo_links_resolve_only_to_http_targets() {
    let resolve = resolve_duckduckgo_link;
    assert_eq!(
        resolve("//duckduckgo.com/l/?uddg=https%3A%2F%2Fa.test%2Fx%3Fq%3D1&rut=r").as_deref(),
        Some("https://a.test/x?q=1")
    );
    assert_eq!(
        resolve("/l/?uddg=https%3A%2F%2Fa.test%2F&amp;rut=r").as_deref(),
        Some("https://a.test/")
    );
    assert_eq!(
        resolve("https://other.test/page").as_deref(),
        Some("https://other.test/page")
    );
    assert_eq!(resolve("https://duckduckgo.com/y.js?ad_domain=x"), None);
    assert_eq!(
        resolve("//duckduckgo.com/l/?uddg=ftp%3A%2F%2Fa.test%2F"),
        None
    );
    assert_eq!(resolve("//duckduckgo.com/l/?uddg=not-a-url"), None);
    assert_eq!(resolve("javascript:alert(1)"), None);
}

#[test]
fn duckduckgo_failures_are_told_apart_and_all_say_unreliable() {
    assert!(
        parse_duckduckgo(r#"<div class="no-results">No results.</div>"#, 5)
            .unwrap()
            .is_empty()
    );
    for (html, reason) in [
        (
            "<div class=\"anomaly-modal\">Select all squares</div>",
            "bot check",
        ),
        ("<html>new layout</html>", "layout was not recognised"),
    ] {
        let error = parse_duckduckgo(html, 5).unwrap_err();
        assert!(error.message().contains(reason), "{error:?}");
        assert!(error.message().contains("keyless fallback is unreliable"));
        assert!(error.message().contains("Settings > AI > Agent"));
    }
}

#[tokio::test]
async fn no_backend_searches_duckduckgo_with_a_query_and_a_browser_like_agent() {
    let (url, request) = serve_once("200 OK", DDG_PAGE);
    let hits = web_search(
        &config(SearchBackend::DuckDuckGo, &url),
        &client(),
        " rust lang ",
        2,
        None,
    )
    .await
    .unwrap();
    assert_eq!(hits.len(), 2);
    assert_eq!(hits[0].url, "https://www.rust-lang.org/learn?a=1&b=2");
    let raw = request.recv().unwrap();
    assert!(raw.starts_with("GET /html/?q=rust+lang "), "{raw}");
    assert!(
        raw.to_lowercase()
            .contains("user-agent: mozilla/5.0 (compatible; spanbay)"),
        "{raw}"
    );
}

#[tokio::test]
async fn duckduckgo_errors_name_the_fallback_and_settings() {
    let (url, _request) = serve_once("202 Accepted", "<html>challenge</html>");
    let error = web_search(
        &config(SearchBackend::DuckDuckGo, &url),
        &client(),
        "q",
        3,
        None,
    )
    .await
    .unwrap_err();
    assert!(matches!(error, AppError::Network { .. }));
    assert!(
        error.message().contains("layout was not recognised"),
        "{error:?}"
    );
    assert!(error.message().contains("keyless fallback is unreliable"));
    assert!(error.message().contains("Settings > AI > Agent"));

    let (url, _request) = serve_once("503 Service Unavailable", "");
    let error = web_search(
        &config(SearchBackend::DuckDuckGo, &url),
        &client(),
        "q",
        3,
        None,
    )
    .await
    .unwrap_err();
    assert!(
        error.message().contains("it returned HTTP 503"),
        "{error:?}"
    );
    assert!(error.message().contains("unreliable"));

    let error = web_search(
        &config(SearchBackend::DuckDuckGo, "http://127.0.0.1:1"),
        &client(),
        "q",
        3,
        None,
    )
    .await
    .unwrap_err();
    assert!(error.message().contains("the request failed"), "{error:?}");
    assert!(error.message().contains("unreliable"));
}

#[tokio::test]
async fn duckduckgo_bodies_are_read_only_up_to_the_cap() {
    let late = r#"<a class="result__a" href="https://late.test/">Late</a>"#;
    let body = format!("{DDG_PAGE}{}{late}", " ".repeat(DDG_MAX_BODY),);
    let (url, _request) = serve_once("200 OK", &body);
    let hits = web_search(
        &config(SearchBackend::DuckDuckGo, &url),
        &client(),
        "q",
        10,
        None,
    )
    .await
    .unwrap();
    assert_eq!(hits.len(), 3);
    assert!(hits.iter().all(|hit| hit.url != "https://late.test/"));
}

#[test]
fn the_search_client_rejects_a_bad_proxy_without_echoing_it() {
    assert!(http_client(None).is_ok());
    assert!(http_client(Some("  ")).is_ok());
    assert!(http_client(Some("http://user:pw@proxy.test:8080")).is_ok());
    let error = http_client(Some("http://")).unwrap_err();
    assert!(matches!(error, AppError::Validation { .. }));
}

#[test]
fn auto_picks_the_backend_in_order_and_duckduckgo_needs_the_switch() {
    // (brave key, tavily key, searxng url, duckduckgo switch) -> resolved backend
    let table = [
        (true, true, true, false, Some(SearchBackend::Brave)),
        (false, true, true, false, Some(SearchBackend::Tavily)),
        (false, false, true, false, Some(SearchBackend::Searxng)),
        (false, false, false, true, Some(SearchBackend::DuckDuckGo)),
        (false, false, false, false, None),
        (true, false, false, true, Some(SearchBackend::Brave)),
    ];
    for (brave, tavily, searxng, ddg, expected) in table {
        let mut cfg = config(SearchBackend::Auto, "http://127.0.0.1:9");
        cfg.brave_api_key = if brave { "k" } else { "" }.to_owned();
        cfg.tavily_api_key = if tavily { "k" } else { "" }.to_owned();
        cfg.searxng_base_url = if searxng { "http://s" } else { "" }.to_owned();
        cfg.use_duckduckgo = ddg;
        assert_eq!(cfg.resolved(), expected, "{brave} {tavily} {searxng} {ddg}");
        assert_eq!(cfg.is_configured(), expected.is_some());
    }
}

#[tokio::test]
async fn with_nothing_available_no_request_is_made_and_the_tool_says_so() {
    // Port 9 (discard) is never reached: there is no request to make.
    let mut cfg = config(SearchBackend::Auto, "http://127.0.0.1:9");
    cfg.brave_api_key.clear();
    cfg.tavily_api_key.clear();
    cfg.searxng_base_url.clear();
    cfg.use_duckduckgo = false;
    let error = web_search(&cfg, &client(), "rust", 3, None)
        .await
        .unwrap_err();
    assert_eq!(error.message(), NO_BACKEND);
}

#[tokio::test]
async fn search_rejects_redirects_oversized_json_and_metadata_searxng() {
    let redirect = crate::agent::test_http::serve_redirect(None);
    let mut cfg = config(SearchBackend::Brave, &redirect);
    cfg.brave_url = redirect;
    let redirect_err = web_search(&cfg, &http_client(None).unwrap(), "q", 3, None)
        .await
        .unwrap_err();
    assert_eq!(redirect_err, AppError::network("Brave returned HTTP 302"));

    let big_body = format!(
        r#"{{"results":[{{"title":"A","url":"https://a.test","content":"{}"}}]}}"#,
        "x".repeat(DDG_MAX_BODY + 64)
    );
    let (url, _req) = serve_once("200 OK", &big_body);
    let big_err = web_search(
        &config(SearchBackend::Tavily, &url),
        &client(),
        "q",
        3,
        None,
    )
    .await
    .unwrap_err();
    assert_eq!(
        big_err,
        AppError::network("Tavily returned an invalid response")
    );

    let mut meta_cfg = config(SearchBackend::Searxng, "http://169.254.169.254");
    meta_cfg.searxng_base_url = "http://169.254.169.254".to_owned();
    let meta_err = web_search(&meta_cfg, &client(), "q", 3, None)
        .await
        .unwrap_err();
    assert!(
        matches!(meta_err, AppError::Validation { .. }),
        "{meta_err:?}"
    );

    // With an explicit proxy, SearXNG domain names that do not resolve locally are forwarded to
    // the proxy rather than failing in local DNS resolution.
    let (proxy_url, proxy_req) = serve_once(
        "200 OK",
        r#"{"results":[{"title":"P","url":"https://p.test","content":"ok"}]}"#,
    );
    let proxied_client = http_client(Some(&proxy_url)).unwrap();
    let mut proxied_cfg = config(SearchBackend::Searxng, "http://searxng.invalid");
    proxied_cfg.searxng_base_url = "http://searxng.invalid".to_owned();
    let hits = web_search(&proxied_cfg, &proxied_client, "q", 1, None)
        .await
        .unwrap();
    assert_eq!(hits.len(), 1);
    assert!(
        proxy_req
            .recv()
            .unwrap()
            .starts_with("GET http://searxng.invalid/search?q=q&format=json ")
    );
}
