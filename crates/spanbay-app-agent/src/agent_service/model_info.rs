//! What a run needs to know about its model: context window, price, capabilities.
//!
//! Single responsibility: resolve a chat's [`AgentTarget`] to the provider model it will call (a
//! model reference takes its first routable target) and read that model's facts
//! from the store and the catalog: a value the provider model row holds beats the catalog row,
//! which beats unknown. Anything unknown stays unknown: no price means no cost cap, no
//! capabilities mean no native web search and PDFs sent as text.

use spanbay_agent::agent::model::AgentTarget;
use spanbay_agent::agent::runner::ModelInfo;
use spanbay_app::app::AppState;
use spanbay_llm::llm::key_book::KeyBook;
use spanbay_llm::llm::router::RequestNeeds;
use spanbay_llm::llm::store;

/// The provider model `target` calls first, if it can be resolved.
async fn first_model(state: &AppState, target: &AgentTarget) -> Option<(String, String)> {
    match target {
        AgentTarget::Pinned {
            provider_id, model, ..
        } => Some((provider_id.clone(), model.clone())),
        AgentTarget::Named { name } => {
            let snapshot = state.llm().snapshot().await.ok()?;
            // A throwaway key book: only the first provider model matters, so no round-robin
            // cursor moves for a lookup.
            let plan = snapshot
                .plan(
                    name,
                    &RequestNeeds::default(),
                    None,
                    &state.llm().health,
                    &KeyBook::new(),
                )
                .ok()?;
            plan.groups
                .into_iter()
                .next()
                .map(|group| (group.provider_id, group.model))
        }
    }
}

/// The facts about the model `target` calls; every field falls back to unknown.
pub(super) async fn resolve_model(state: &AppState, target: &AgentTarget) -> ModelInfo {
    let Some((provider_id, model)) = first_model(state, target).await else {
        return ModelInfo::default();
    };
    model_facts(state, provider_id, model).await
}

/// The facts about `provider_id`/`model` (also a fallback that answered instead of the run's
/// model); every field falls back to unknown.
pub(super) async fn model_facts(state: &AppState, provider_id: String, model: String) -> ModelInfo {
    let state = state.clone();
    tokio::task::spawn_blocking(move || {
        let connection = match state.db().conn() {
            Ok(connection) => connection,
            Err(error) => {
                spanbay_base::logging::log_line(
                    spanbay_base::logging::LogLevel::Warn,
                    "agent.model",
                    &format!(
                        "could not borrow database for model facts {provider_id}/{model}: {error}"
                    ),
                );
                return ModelInfo::default();
            }
        };
        let stored = store::get_model(&connection, &provider_id, &model)
            .ok()
            .flatten();
        let book = state.llm().price_book_with(&connection).ok();
        let listed = book
            .as_deref()
            .and_then(|book| book.catalog_index().lookup(&model));
        let price = book
            .as_deref()
            .map(|book| book.resolve_price(&provider_id, &model))
            .unwrap_or_default();
        ModelInfo {
            context_limit: stored
                .as_ref()
                .and_then(|stored| stored.context)
                .or_else(|| listed.and_then(|entry| entry.max_input_tokens)),
            price,
            capabilities: stored.map(|stored| stored.capabilities).unwrap_or_default(),
        }
    })
    .await
    .unwrap_or_default()
}
