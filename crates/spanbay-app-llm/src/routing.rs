//! Model routing use-cases: per-model fallback chains (the gateway rules).

use serde::{Deserialize, Serialize};

use spanbay_app_state::AppState;
use spanbay_app_state::settings_service::role_kind_of as kind_of;
use spanbay_base::error::AppError;
use spanbay_llm::llm::capabilities::Capability;
use spanbay_llm::llm::events::LlmEvent;
use spanbay_llm::llm::records;
use spanbay_llm::llm::router::{CallKind, Incompatible, check_fallback};
use spanbay_llm::llm::runtime::build_snapshot;
use spanbay_llm::llm::{records::ModelRef, store};
use spanbay_store::write;

use super::providers::ProviderModelView;

/// A capability the primary model is known to have and a fallback is known to lack.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FallbackCapability {
    /// Tool calls.
    Tools,
    /// Image input.
    Vision,
    /// Document input.
    Document,
}

/// A saved fallback that requests needing `capability` will skip (`FallbackWarningDto`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FallbackWarning {
    /// The fallback's provider id.
    pub provider_id: String,
    /// The fallback's model id.
    pub model: String,
    /// What it lacks.
    pub capability: FallbackCapability,
}

/// The result of [`llm_model_fallbacks_set_impl`] (`FallbacksSaveResultDto`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FallbacksSaveResult {
    /// The model with its new chain.
    pub model: ProviderModelView,
    /// Capability gaps of the chain (saved anyway).
    pub warnings: Vec<FallbackWarning>,
}

/// One model the fallback picker offers (`FallbackCandidateDto`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FallbackCandidate {
    /// Provider id.
    pub provider_id: String,
    /// Model id.
    pub model: String,
    /// Whether it may be a fallback of the model asked about.
    pub compatible: bool,
    /// Why not: `self`, `kind`, `embedding_model` or `decision_protocol`.
    pub reason: Option<String>,
}

fn incompatible_message(reason: Incompatible) -> &'static str {
    match reason {
        Incompatible::SelfRef => "a model cannot be its own fallback",
        Incompatible::Kind => "it answers another kind of call (chat, embedding or decision)",
        Incompatible::EmbeddingModel => {
            "an embedding model can only fall back to the same model on another provider"
        }
        Incompatible::DecisionProtocol => "it speaks another decision protocol",
    }
}

/// Replaces the fallback chain of a stored model (at most five, no self, no duplicate, each
/// compatible with the model's call kind: chat for chat, the same embedding model for an
/// embedding, the same decision protocol for a decision). A chat fallback known to lack tools,
/// vision or document input the model is known to have is saved with a warning.
///
/// An empty chain also deletes the rule of a model that is no longer stored (an orphan rule).
///
/// # Errors
/// [`AppError::NotFound`] for an unknown model, [`AppError::Validation`] for an unknown
/// fallback provider or an incompatible or malformed chain.
pub fn llm_model_fallbacks_set_impl(
    state: &AppState,
    provider_id: &str,
    model_id: &str,
    fallbacks: Vec<ModelRef>,
) -> Result<FallbacksSaveResult, AppError> {
    let primary = ModelRef {
        provider_id: provider_id.to_owned(),
        model: model_id.to_owned(),
    };
    let (view, warnings) = 'view: {
        let connection = &*state.db().conn()?;
        // From the connection, not the runtime cache: this also works on the in-memory store.
        let snapshot = build_snapshot(connection)?;
        let Some(stored) = store::get_model(connection, provider_id, model_id)? else {
            // The rule of a deleted model can still be deleted.
            if fallbacks.is_empty() && snapshot.gateway_fallbacks.contains_key(&primary) {
                write(connection, |tx| {
                    store::set_model_fallbacks(tx, &primary, &[])
                })?;
                let gone = records::ProviderModel {
                    provider_id: provider_id.to_owned(),
                    model_id: model_id.to_owned(),
                    ..records::ProviderModel::default()
                };
                let book = state.llm.price_book_with(connection)?;
                break 'view (
                    ProviderModelView::new(gone, book.catalog_index()),
                    Vec::new(),
                );
            }
            return Err(AppError::not_found(format!("model {model_id} not found")));
        };
        let book = state.llm.price_book_with(connection)?;
        let catalog = book.catalog_index();
        let primary_kind = kind_of(&snapshot, catalog, &primary)
            .ok_or_else(|| AppError::not_found(format!("provider {provider_id} not found")))?;
        let mut warnings = Vec::new();
        for fallback in &fallbacks {
            let shown = snapshot.display_ref(&fallback.provider_id, &fallback.model);
            let kind = kind_of(&snapshot, catalog, fallback).ok_or_else(|| {
                AppError::validation(format!(
                    "fallback {shown}: provider {} not found",
                    fallback.provider_id
                ))
            })?;
            check_fallback((&primary, primary_kind), (fallback, kind)).map_err(|reason| {
                AppError::validation(format!(
                    "{shown} cannot be a fallback of {}: {}",
                    snapshot.display_ref(provider_id, model_id),
                    incompatible_message(reason)
                ))
            })?;
            let Some(other) = store::get_model(connection, &fallback.provider_id, &fallback.model)?
            else {
                continue;
            };
            for (capability, flag) in [
                (Capability::Tools, FallbackCapability::Tools),
                (Capability::Vision, FallbackCapability::Vision),
                (Capability::Document, FallbackCapability::Document),
            ] {
                if primary_kind == CallKind::Chat
                    && stored.capabilities.known(capability) == Some(true)
                    && other.capabilities.known_absent(capability)
                {
                    warnings.push(FallbackWarning {
                        provider_id: fallback.provider_id.clone(),
                        model: fallback.model.clone(),
                        capability: flag,
                    });
                }
            }
        }
        write(connection, |tx| {
            store::set_model_fallbacks(tx, &primary, &fallbacks)
        })?;
        let model = store::get_model(connection, provider_id, model_id)?
            .ok_or_else(|| AppError::internal("the model vanished right after saving"))?;
        (ProviderModelView::new(model, catalog), warnings)
    };
    state.llm.touch();
    state.sync.notify_changed();
    state.llm.emit(LlmEvent::ModelsChanged {
        provider_id: provider_id.to_owned(),
    });
    Ok(FallbacksSaveResult {
        model: view,
        warnings,
    })
}

/// Every enabled model of every enabled provider, each saying whether it may be a fallback of
/// `provider_id`/`model_id` and why not.
///
/// # Errors
/// [`AppError::NotFound`] for an unknown provider, [`AppError::Database`] on failure.
pub fn llm_model_fallback_candidates_impl(
    state: &AppState,
    provider_id: &str,
    model_id: &str,
) -> Result<Vec<FallbackCandidate>, AppError> {
    let primary = ModelRef {
        provider_id: provider_id.to_owned(),
        model: model_id.to_owned(),
    };
    let (snapshot, book) = {
        let connection = &*state.db().conn()?;
        (
            build_snapshot(connection)?,
            state.llm.price_book_with(connection)?,
        )
    };
    let catalog = book.catalog_index();
    let primary_kind = kind_of(&snapshot, catalog, &primary)
        .ok_or_else(|| AppError::not_found(format!("provider {provider_id} not found")))?;
    let mut candidates: Vec<FallbackCandidate> = snapshot
        .models
        .iter()
        .filter(|model| {
            model.enabled
                && snapshot
                    .providers
                    .get(&model.provider_id)
                    .is_some_and(|provider| provider.enabled)
        })
        .filter_map(|model| {
            let candidate = ModelRef {
                provider_id: model.provider_id.clone(),
                model: model.model_id.clone(),
            };
            let kind = kind_of(&snapshot, catalog, &candidate)?;
            let verdict = check_fallback((&primary, primary_kind), (&candidate, kind));
            Some(FallbackCandidate {
                provider_id: candidate.provider_id,
                model: candidate.model,
                compatible: verdict.is_ok(),
                reason: verdict.err().map(|reason| reason.code().to_owned()),
            })
        })
        .collect();
    let position = |id: &str| snapshot.providers.get(id).map_or(i64::MAX, |p| p.position);
    candidates.sort_by(|a, b| {
        position(&a.provider_id)
            .cmp(&position(&b.provider_id))
            .then_with(|| a.provider_id.cmp(&b.provider_id))
            .then_with(|| a.model.cmp(&b.model))
    });
    Ok(candidates)
}

// ------------------------------------------------------------------ legacy names
