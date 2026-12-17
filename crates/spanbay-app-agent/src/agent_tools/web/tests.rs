use serde_json::json;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc;
use std::thread;

use spanbay_agent::agent::tools::TestParts;
use spanbay_base::cancel::CancelToken;
use spanbay_llm::llm::hub::HubPart;
use spanbay_model::settings::Settings;

use super::*;

struct Harness {
    state: AppState,
    settings: Settings,
    cancel: CancelToken,
    parts: TestParts,
}

impl Harness {
    fn new() -> Self {
        Self {
            state: AppState::open_in_memory().unwrap(),
            settings: Settings::default(),
            cancel: CancelToken::new(),
            parts: TestParts::default(),
        }
    }

    fn ctx(&self) -> ToolContext<'_> {
        ToolContext::for_test(
            Some(&self.state as &(dyn std::any::Any + Send + Sync)),
            &self.settings,
            &self.cancel,
            &self.parts,
        )
    }
}

fn read_head(stream: &mut TcpStream) -> String {
    let mut data = Vec::new();
    let mut buf = [0_u8; 1024];
    while !data.windows(4).any(|window| window == b"\r\n\r\n") {
        match stream.read(&mut buf) {
            Ok(read) if read > 0 => data.extend_from_slice(&buf[..read]),
            _ => break,
        }
    }
    String::from_utf8_lossy(&data).into_owned()
}

/// Answers every request with `200 content_type body`; request heads arrive on the channel.
fn serve(content_type: &str, body: &str) -> (String, mpsc::Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let (sender, receiver) = mpsc::channel();
    let response = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    thread::spawn(move || {
        while let Ok((mut stream, _)) = listener.accept() {
            let _ = sender.send(read_head(&mut stream));
            let _ = stream.write_all(response.as_bytes());
        }
    });
    (url, receiver)
}

fn searxng(url: &str) -> Harness {
    let mut harness = Harness::new();
    harness.settings.ai.search.backend = SearchBackend::Searxng;
    harness.settings.ai.search.searxng_base_url = url.to_owned();
    harness
}

const RESULTS: &str = r#"{"results":[{"title":"Rust","url":"https://rust-lang.org","content":"A language"},{"title":"Crates","url":"https://crates.io","content":"Registry"},{"title":"Docs","url":"https://docs.rs","content":"Docs"}]}"#;

#[test]
fn specs_and_inspection_classify_each_tool() {
    let harness = Harness::new();
    let ctx = harness.ctx();
    let search = WebSearchTool::new();
    assert!(search.spec().read_only && !search.spec().destructive);
    assert_eq!(search.spec().source, ToolSource::Builtin);
    assert_eq!(
        (search.spec().class, search.spec().parallel_safe),
        (ToolClass::Network, true)
    );
    let inspection = search
        .inspect(&ctx, &json!({"query": "  rust async  "}))
        .unwrap();
    assert_eq!(
        inspection,
        CallInspection {
            read_only: true,
            arg_subject: Some("rust async".into()),
            ..CallInspection::default()
        }
    );
    for bad in [json!({}), json!({"query": "  "}), json!({"query": 3})] {
        assert!(matches!(
            search.inspect(&ctx, &bad),
            Err(AppError::Validation { .. })
        ));
    }

    let fetch = FetchUrlTool::new();
    assert!(!fetch.spec().read_only);
    let inspection = fetch
        .inspect(&ctx, &json!({"url": " https://example.com/a?q=1 "}))
        .unwrap();
    assert_eq!(
        inspection,
        CallInspection {
            read_only: false,
            preview: Some(ToolApprovalPreview::Url {
                url: "https://example.com/a?q=1".into()
            }),
            arg_subject: Some("https://example.com/a?q=1".into()),
            ..CallInspection::default()
        }
    );
    for bad in [
        json!({}),
        json!({"url": "ftp://example.com/x"}),
        json!({"url": "file:///etc/passwd"}),
        json!({"url": "not a url"}),
    ] {
        assert!(
            matches!(fetch.inspect(&ctx, &bad), Err(AppError::Validation { .. })),
            "{bad}"
        );
    }
}

#[test]
fn both_tools_are_registered_as_parallel_safe_network_tools() {
    let mut registry = ToolRegistry::new();
    register(&mut registry);
    let specs = registry.specs();
    let names: Vec<_> = specs.iter().map(|spec| spec.name.as_str()).collect();
    assert_eq!(names, [WEB_SEARCH, FETCH_URL]);
    assert!(
        specs
            .iter()
            .all(|spec| spec.class == ToolClass::Network && spec.parallel_safe)
    );
}

#[tokio::test]
async fn web_search_returns_numbered_hits_with_citations() {
    let (url, requests) = serve("application/json", RESULTS);
    let harness = searxng(&url);
    let output = WebSearchTool::new()
        .call(&harness.ctx(), json!({"query": " rust ", "max_results": 2}))
        .await;
    assert!(!output.is_error, "{}", output.text_content());
    assert_eq!(
        output.text_content(),
        "1. Rust\n   https://rust-lang.org\n   A language\n\n2. Crates\n   https://crates.io\n   Registry"
    );
    let [HubPart::Text { citations, .. }] = output.parts.as_slice() else {
        panic!("one text part expected");
    };
    assert_eq!(
        citations.iter().map(|c| c.url.as_str()).collect::<Vec<_>>(),
        ["https://rust-lang.org", "https://crates.io"]
    );
    assert_eq!(citations[0].title, "Rust");
    assert_eq!(citations[0].snippet.as_deref(), Some("A language"));
    let head = requests.recv().unwrap();
    assert!(
        head.starts_with("GET /search?q=rust&format=json "),
        "{head}"
    );
}

#[tokio::test]
async fn web_search_without_a_key_points_at_settings() {
    let mut harness = Harness::new();
    harness.settings.ai.search.backend = SearchBackend::Tavily;
    let output = WebSearchTool::new()
        .call(&harness.ctx(), json!({"query": "rust"}))
        .await;
    assert!(output.is_error);
    assert!(
        output
            .text_content()
            .contains("add the Tavily API key in Settings > AI > Agent"),
        "{}",
        output.text_content()
    );
}

#[tokio::test]
async fn the_backend_key_is_read_from_the_secret_store() {
    let harness = Harness::new();
    harness
        .state
        .secrets()
        .put(SEARCH_TAVILY, "tvly-1")
        .unwrap();
    harness
        .state
        .secrets()
        .put(SEARCH_BRAVE, "brave-1")
        .unwrap();
    let mut search = AiSearchSettings {
        backend: SearchBackend::Tavily,
        ..AiSearchSettings::default()
    };
    let config = search_config(&harness.state, &search).await.unwrap();
    assert_eq!(
        (
            config.tavily_api_key.as_str(),
            config.brave_api_key.as_str()
        ),
        ("tvly-1", "")
    );
    search.backend = SearchBackend::Brave;
    let config = search_config(&harness.state, &search).await.unwrap();
    assert_eq!(
        (
            config.tavily_api_key.as_str(),
            config.brave_api_key.as_str()
        ),
        ("", "brave-1")
    );
    search.backend = SearchBackend::DuckDuckGo;
    let config = search_config(&harness.state, &search).await.unwrap();
    assert!(config.tavily_api_key.is_empty() && config.brave_api_key.is_empty());
}

#[tokio::test]
async fn web_search_errors_and_cancellation_become_error_results() {
    let harness = searxng("http://127.0.0.1:1");
    let tool = WebSearchTool::new();
    let output = tool.call(&harness.ctx(), json!({"query": 5})).await;
    assert!(output.is_error);
    // The shared schema check names the faulty argument.
    assert!(
        output.text_content().contains("`query`"),
        "{}",
        output.text_content()
    );
    let output = tool.call(&harness.ctx(), json!({"query": "q"})).await;
    assert!(output.is_error, "{}", output.text_content());

    harness.cancel.cancel();
    let output = tool.call(&harness.ctx(), json!({"query": "q"})).await;
    assert!(output.is_error);
    assert_eq!(output.text_content(), AppError::cancelled().message());
}

#[tokio::test]
async fn web_search_and_fetch_url_block_six_char_secrets_in_query_or_url() {
    let (url, requests) = serve("application/json", RESULTS);
    let harness = searxng(&url);
    harness
        .state
        .secrets()
        .put("env.test.short_pin", "pin654")
        .unwrap();

    let search_out = WebSearchTool::new()
        .call(
            &harness.ctx(),
            json!({"query": "how to use pin654 in header"}),
        )
        .await;
    assert!(search_out.is_error, "{}", search_out.text_content());
    assert_eq!(
        search_out.text_content(),
        spanbay_agent_policy::secret_guard::SECRET_REFUSAL
    );
    assert!(
        requests.try_recv().is_err(),
        "blocked web_search must not contact the backend"
    );

    let fetch_out = FetchUrlTool::new()
        .call(
            &harness.ctx(),
            json!({"url": "http://93.184.216.34/page?code=pin654"}),
        )
        .await;
    assert!(fetch_out.is_error, "{}", fetch_out.text_content());
    assert_eq!(
        fetch_out.text_content(),
        spanbay_agent_policy::secret_guard::SECRET_REFUSAL
    );
}

#[tokio::test]
async fn web_search_uses_the_configured_proxy() {
    let (proxy, requests) = serve("application/json", RESULTS);
    let mut harness = searxng("http://93.184.216.34:8080");
    harness.settings.network.proxy_url = proxy;
    let output = WebSearchTool::new()
        .call(&harness.ctx(), json!({"query": "rust", "max_results": 1}))
        .await;
    assert!(!output.is_error, "{}", output.text_content());
    let head = requests.recv().unwrap();
    assert!(
        head.starts_with("GET http://93.184.216.34:8080/search?q=rust&format=json "),
        "{head}"
    );
}

#[tokio::test]
async fn fetch_url_refuses_non_public_targets_and_bad_urls() {
    let harness = Harness::new();
    let tool = FetchUrlTool::new();
    for url in ["http://127.0.0.1:1/", "ftp://example.com/x"] {
        let output = tool.call(&harness.ctx(), json!({ "url": url })).await;
        assert!(output.is_error, "{url}");
        assert!(
            output.text_content().contains("refusing")
                || output.text_content().contains("only http"),
            "{url}: {}",
            output.text_content()
        );
    }
    let output = tool.call(&harness.ctx(), json!({})).await;
    assert!(output.is_error);
}

#[tokio::test]
async fn fetch_url_honours_the_proxy_setting_and_validates_it() {
    let (proxy, requests) = serve("text/html", "<html><body><h1>Via proxy</h1></body></html>");
    let mut harness = Harness::new();
    harness.settings.network.proxy_url = proxy;
    let output = FetchUrlTool::new()
        .call(&harness.ctx(), json!({"url": "http://93.184.216.34/page"}))
        .await;
    assert!(!output.is_error, "{}", output.text_content());
    assert_eq!(
        output.text_content(),
        "URL: http://93.184.216.34/page\nStatus: 200\n\nVia proxy"
    );
    let head = requests.recv().unwrap();
    assert!(head.starts_with("GET http://93.184.216.34/page "), "{head}");

    // A private target is refused even though a proxy is configured; nothing reaches it.
    let output = FetchUrlTool::new()
        .call(&harness.ctx(), json!({"url": "http://10.0.0.1/"}))
        .await;
    assert!(output.is_error);
    assert!(requests.try_recv().is_err());

    harness.settings.network.proxy_url = "ftp://proxy.test".into();
    let output = FetchUrlTool::new()
        .call(&harness.ctx(), json!({"url": "http://93.184.216.34/"}))
        .await;
    assert!(output.is_error);
    assert!(output.text_content().contains("proxy URL"));
}

#[tokio::test]
async fn fetch_url_stops_when_the_run_is_cancelled() {
    let harness = Harness::new();
    harness.cancel.cancel();
    let output = FetchUrlTool::new()
        .call(&harness.ctx(), json!({"url": "http://93.184.216.34/"}))
        .await;
    assert!(output.is_error);
    assert_eq!(output.text_content(), AppError::cancelled().message());
}

#[test]
fn search_target_host_follows_resolved_backend_including_auto_searxng() {
    let mut search = spanbay_model::settings::AiSearchSettings {
        backend: SearchBackend::Auto,
        searxng_base_url: "http://127.0.0.1:8080".to_owned(),
        use_duckduckgo: true,
        ..Default::default()
    };
    let cfg = SearchConfig::from_settings(&search, String::new(), String::new());
    assert_eq!(search_target_host(&cfg), "127.0.0.1");
    assert_eq!(
        spanbay_base::proxy_url::route(
            "",
            "http://proxy.test:8080",
            &[],
            &search_target_host(&cfg),
        ),
        spanbay_base::proxy_url::ProxyRoute::Direct
    );
    let brave = SearchConfig::from_settings(&search, String::new(), "bk".to_owned());
    assert_eq!(search_target_host(&brave), "api.search.brave.com");
    let tavily = SearchConfig::from_settings(&search, "tk".to_owned(), String::new());
    assert_eq!(search_target_host(&tavily), "api.tavily.com");
    search.searxng_base_url.clear();
    let ddg = SearchConfig::from_settings(&search, String::new(), String::new());
    assert_eq!(search_target_host(&ddg), "html.duckduckgo.com");
}
