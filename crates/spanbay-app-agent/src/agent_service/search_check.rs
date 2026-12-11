//! Web-search backend connectivity check (`ai_search_test_impl`), belonging to the agent domain.

use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use spanbay_agent::agent::search::{SearchConfig, http_client_with_ca, web_search};
use spanbay_app_state::AppState;
use spanbay_base::error::AppError;
use spanbay_base::secrets::{SEARCH_BRAVE, SEARCH_TAVILY};
use spanbay_model::settings::{AiSearchSettings, SearchBackend};

/// Longest a search test waits for the backend.
const SEARCH_TEST_TIMEOUT: Duration = Duration::from_secs(15);

/// The query a search test sends.
const SEARCH_TEST_QUERY: &str = "SpanBay";

/// How a search backend answered one test query.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchTestResultDto {
    /// The backend returned a result list (possibly empty).
    pub ok: bool,
    /// The backend that was called: the chosen one, or what `auto` resolved to.
    pub backend: SearchBackend,
    /// Results returned.
    pub results: u32,
    /// How long the call took.
    pub elapsed_ms: u64,
    /// Why the call failed; absent when `ok`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Runs one search query through `config` with the provided proxy and CA bundle path.
async fn run_search_test(
    config: &SearchConfig,
    proxy_url: &str,
    ca_bundle_path: &str,
) -> SearchTestResultDto {
    let backend = config.resolved().unwrap_or(config.backend);
    let client = match http_client_with_ca(Some(proxy_url), ca_bundle_path) {
        Ok(client) => client,
        Err(error) => {
            return SearchTestResultDto {
                ok: false,
                backend,
                results: 0,
                elapsed_ms: 0,
                error: Some(error.message().to_owned()),
            };
        }
    };
    let started = Instant::now();
    let outcome = tokio::time::timeout(
        SEARCH_TEST_TIMEOUT,
        web_search(config, &client, SEARCH_TEST_QUERY, 3, None),
    )
    .await;
    let (results, error) = match outcome {
        Ok(Ok(hits)) => (u32::try_from(hits.len()).unwrap_or(u32::MAX), None),
        Ok(Err(error)) => (0, Some(error.message().to_owned())),
        Err(_) => (
            0,
            Some("The search did not answer within 15 seconds".to_owned()),
        ),
    };
    SearchTestResultDto {
        ok: error.is_none(),
        backend,
        results,
        elapsed_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
        error,
    }
}

/// Runs one search through `backend` with the stored keys and URL: the "Test search" button.
/// `auto` tests the backend it resolves to. A missing key or URL is reported in the result,
/// naming the setting to fill in.
///
/// # Errors
/// [`AppError::Internal`] when the secret lookup is interrupted.
pub async fn ai_search_test_impl(
    state: &AppState,
    backend: SearchBackend,
) -> Result<SearchTestResultDto, AppError> {
    let settings = state.settings();
    let search = AiSearchSettings {
        backend,
        ..settings.ai.search.clone()
    };
    let secrets = std::sync::Arc::clone(state.secrets());
    let (tavily, brave) = tokio::task::spawn_blocking(move || {
        Ok::<_, AppError>((
            secrets.get(SEARCH_TAVILY)?.unwrap_or_default(),
            secrets.get(SEARCH_BRAVE)?.unwrap_or_default(),
        ))
    })
    .await
    .map_err(|_| AppError::internal("the secret lookup was interrupted"))??;
    let config = SearchConfig::from_settings(&search, tavily, brave);
    let effective_net = state.effective_llm_network();
    Ok(run_search_test(
        &config,
        &effective_net.proxy_url,
        &effective_net.ca_bundle_path,
    )
    .await)
}

#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::net::TcpListener;

    use serde_json::json;

    use spanbay_app_state::settings_service::settings_secret_set_impl;
    use spanbay_app_state::settings_update_impl;
    use spanbay_model::settings::SettingsSection;
    use spanbay_model::settings::policy::SettingsSecret;

    use super::*;

    fn serve_once(body: &'static str) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            let Ok((mut stream, _)) = listener.accept() else {
                return;
            };
            let mut request = [0_u8; 4096];
            let _ = std::io::Read::read(&mut stream, &mut request);
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        });
        format!("http://127.0.0.1:{port}")
    }

    #[tokio::test]
    async fn a_search_test_counts_the_results_of_the_backend() {
        let state = AppState::open_in_memory().unwrap();
        let url = serve_once(
            r#"{"results":[{"title":"One","url":"https://a.example/1","content":"x"},{"title":"Two","url":"https://a.example/2","content":"y"}]}"#,
        );
        settings_update_impl(
            &state,
            SettingsSection::Ai,
            &json!({ "search": { "searxng_base_url": url } }),
        )
        .unwrap();
        let result = ai_search_test_impl(&state, SearchBackend::Searxng)
            .await
            .unwrap();
        assert!(result.ok, "{result:?}");
        assert_eq!(
            (result.backend, result.results),
            (SearchBackend::Searxng, 2)
        );
        assert!(result.error.is_none());
    }

    #[tokio::test]
    async fn a_missing_key_is_reported_in_the_result_and_never_echoed() {
        let state = AppState::open_in_memory().unwrap();
        let missing = ai_search_test_impl(&state, SearchBackend::Tavily)
            .await
            .unwrap();
        assert!(!missing.ok && missing.results == 0);
        assert!(missing.error.unwrap().contains("Tavily API key"));

        settings_secret_set_impl(&state, SettingsSecret::SearchBrave, "brv-secret-key-123456")
            .unwrap();
        settings_update_impl(
            &state,
            SettingsSection::Ai,
            &json!({ "search": { "searxng_base_url": "http://127.0.0.1:9" } }),
        )
        .unwrap();
        let refused = ai_search_test_impl(&state, SearchBackend::Searxng)
            .await
            .unwrap();
        assert!(!refused.ok);
        let text = serde_json::to_string(&refused).unwrap();
        assert!(
            !text.contains("brv-secret") && !text.contains("127.0.0.1"),
            "{text}"
        );
    }
}
