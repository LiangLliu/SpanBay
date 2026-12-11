use super::*;
use crate::uc_support::Fx;

const ADDRESS: &str = "http://127.0.0.1:4141/";

fn values(facts: Facts) -> Values<'static> {
    Values {
        gateway: "http://127.0.0.1:4141",
        model: "Relay/fast",
        fast: "Relay/small",
        facts,
    }
}

fn blocks(client: SnippetClient, facts: Facts) -> Vec<SnippetBlockView> {
    render(client, &values(facts)).1
}

fn json_of(block: &SnippetBlockView) -> serde_json::Value {
    assert_eq!(block.language, "json", "{}", block.title);
    serde_json::from_str(&block.text).unwrap()
}

#[test]
fn ids_are_the_lowercase_title_with_dashes() {
    assert_eq!(id_of("settings.json"), "settings-json");
    assert_eq!(id_of(".env"), "env");
    assert_eq!(id_of("Environment variable"), "environment-variable");
}

#[test]
fn every_block_uses_the_placeholder_and_never_a_token_shape() {
    for client in SnippetClient::ALL {
        let text: String = blocks(client, Facts::default())
            .iter()
            .map(|block| block.text.as_str())
            .collect();
        assert!(text.contains(TOKEN_PLACEHOLDER), "{client:?}");
        assert!(!text.contains("pd_") && !text.contains("sk-"), "{client:?}");
        assert!(text.contains("Relay/fast"), "{client:?}");
        assert!(text.contains("http://127.0.0.1:4141"), "{client:?}");
    }
}

#[test]
fn claude_code_sets_the_env_block_with_the_root_address_and_the_fast_tier() {
    let blocks = blocks(SnippetClient::ClaudeCode, Facts::default());
    assert_eq!(blocks.len(), 1);
    let env = &json_of(&blocks[0])["env"];
    assert_eq!(env["ANTHROPIC_BASE_URL"], "http://127.0.0.1:4141");
    assert_eq!(env["ANTHROPIC_AUTH_TOKEN"], TOKEN_PLACEHOLDER);
    for key in [
        "ANTHROPIC_MODEL",
        "ANTHROPIC_DEFAULT_OPUS_MODEL",
        "ANTHROPIC_DEFAULT_SONNET_MODEL",
    ] {
        assert_eq!(env[key], "Relay/fast", "{key}");
    }
    assert_eq!(env["ANTHROPIC_DEFAULT_HAIKU_MODEL"], "Relay/small");
    assert!(env.get("ANTHROPIC_SMALL_FAST_MODEL").is_none());
}

#[test]
fn codex_reads_the_token_from_the_environment_and_never_from_the_toml() {
    let facts = Facts {
        context: Some(200_000),
        reasoning: Some(true),
        ..Facts::default()
    };
    let blocks = blocks(SnippetClient::Codex, facts);
    let doc: toml_edit::DocumentMut = blocks[0].text.parse().unwrap();
    assert_eq!(doc["model_provider"].as_str(), Some("spanbay"));
    assert_eq!(doc["model"].as_str(), Some("Relay/fast"));
    assert_eq!(doc["model_context_window"].as_integer(), Some(200_000));
    assert_eq!(
        doc["model_supports_reasoning_summaries"].as_bool(),
        Some(true)
    );
    assert!(doc.get("model_max_output_tokens").is_none(), "unknown fact");
    let provider = &doc["model_providers"]["spanbay"];
    assert_eq!(provider["name"].as_str(), Some("SpanBay"));
    assert_eq!(
        provider["base_url"].as_str(),
        Some("http://127.0.0.1:4141/v1")
    );
    assert_eq!(provider["wire_api"].as_str(), Some("responses"));
    assert_eq!(provider["env_key"].as_str(), Some("SPANBAY_API_KEY"));
    assert!(provider.get("experimental_bearer_token").is_none());
    assert!(!blocks[0].text.contains(TOKEN_PLACEHOLDER));
    assert_eq!(
        blocks[1].text,
        format!("export SPANBAY_API_KEY={TOKEN_PLACEHOLDER}")
    );
}

#[test]
fn opencode_adds_the_openai_compatible_provider_with_the_known_facts() {
    let facts = Facts {
        context: Some(64_000),
        max_output: Some(8_000),
        tool_call: Some(true),
        ..Facts::default()
    };
    let config = json_of(&blocks(SnippetClient::OpenCode, facts)[0]);
    assert_eq!(config["model"], "spanbay/Relay/fast");
    let provider = &config["provider"]["spanbay"];
    assert_eq!(provider["npm"], "@ai-sdk/openai-compatible");
    assert_eq!(provider["options"]["baseURL"], "http://127.0.0.1:4141/v1");
    assert_eq!(provider["options"]["apiKey"], TOKEN_PLACEHOLDER);
    let entry = &provider["models"]["Relay/fast"];
    assert_eq!(entry["name"], "Relay/fast");
    assert_eq!(entry["limit"]["context"], 64_000);
    assert_eq!(entry["limit"]["output"], 8_000);
    assert_eq!(entry["tool_call"], true);
    assert!(entry.get("reasoning").is_none(), "unknown fact");
}

#[test]
fn gemini_cli_gets_the_dotenv_pair_and_the_api_key_auth() {
    let blocks = blocks(SnippetClient::GeminiCli, Facts::default());
    assert_eq!(
        blocks[0].text,
        format!("GEMINI_API_KEY={TOKEN_PLACEHOLDER}\nGOOGLE_GEMINI_BASE_URL=http://127.0.0.1:4141")
    );
    let settings = json_of(&blocks[1]);
    assert_eq!(
        settings["security"]["auth"]["selectedType"],
        "gemini-api-key"
    );
    assert_eq!(settings["model"]["name"], "Relay/fast");
}

#[test]
fn file_clients_name_the_files_to_edit_and_ui_clients_none() {
    let fx = Fx::new();
    let set = |client| llm_client_snippets_impl(&fx.state, client, ADDRESS, None, None).unwrap();
    assert_eq!(set(SnippetClient::Codex).files, ["~/.codex/config.toml"]);
    assert_eq!(set(SnippetClient::GeminiCli).files.len(), 2);
    assert!(set(SnippetClient::CherryStudio).files.is_empty());
    let cursor = set(SnippetClient::Cursor);
    assert_eq!(cursor.notes[0].code, "cursor_public_https");
    assert_eq!(cursor.notes[0].tone, SnippetTone::Warn);
}

#[test]
fn a_missing_model_shows_the_placeholder_and_bad_input_is_refused() {
    let fx = Fx::new();
    let generic =
        llm_client_snippets_impl(&fx.state, SnippetClient::GenericEnv, ADDRESS, None, None)
            .unwrap();
    assert_eq!(generic.notes[0].code, "generic_docker");
    assert_eq!(generic.blocks[1].text, MODEL_PLACEHOLDER);
    for (address, model) in [("ftp://x", Some("a/b")), (ADDRESS, Some("a\"b"))] {
        assert!(
            llm_client_snippets_impl(&fx.state, SnippetClient::Zed, address, model, None).is_err(),
            "{address} {model:?}"
        );
    }
}

#[test]
fn a_model_reference_resolves_to_its_name_form_with_its_context() {
    let fx = Fx::new();
    let wired = fx.wire_without_upstream();
    let mut model = crate::llm_model_list_impl(&fx.state, Some(&wired.provider_id))
        .unwrap()
        .into_iter()
        .find(|model| model.model_id == "m")
        .unwrap();
    model.context = Some(200_000);
    crate::llm_model_save_impl(&fx.state, model).unwrap();
    let by_id = format!("{}/m", wired.provider_id);
    let zed = llm_client_snippets_impl(&fx.state, SnippetClient::Zed, ADDRESS, Some(&by_id), None)
        .unwrap();
    let settings: serde_json::Value = serde_json::from_str(&zed.blocks[0].text).unwrap();
    let entry = &settings["language_models"]["openai_compatible"]["spanbay"]["available_models"][0];
    assert_eq!(entry["name"], "Relay/m");
    assert_eq!(entry["max_tokens"], 200_000);
}
