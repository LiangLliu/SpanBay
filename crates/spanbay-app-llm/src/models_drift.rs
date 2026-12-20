//! "Add the new models" of a model-list refresh: the dedicated apply.
//!
//! Turn the models a refresh found (`ModelDrift::added`, ids only) into
//! stored `live` rows, switched off, and clear the drift, in ONE transaction. Before this call the
//! page wrote each model and then acknowledged the drift, so a failure in between left a drift
//! bar over half-added rows.

use serde::{Deserialize, Serialize};

use spanbay_app_state::AppState;
use spanbay_base::error::AppError;
use spanbay_base::time;
use spanbay_llm::llm::capabilities::ModelCapabilities;
use spanbay_llm::llm::events::LlmEvent;
use spanbay_llm::llm::store::{self, ListedModel};
use spanbay_store::write;

/// What the apply did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DriftApplyReport {
    /// The models stored (switched off), in the order the refresh listed them.
    pub added: Vec<String>,
    /// Requested ids the drift does not list as new (nothing was stored for them).
    pub skipped: Vec<String>,
}

/// Stores the new models of the provider's pending drift as `live`, disabled rows and clears the
/// drift. `model_ids` picks some of them; `None` takes every new model. The "no longer listed"
/// flags stay as the refresh set them.
///
/// # Errors
/// [`AppError::NotFound`] for an unknown provider, [`AppError::Conflict`] when it has no pending
/// drift (nothing was refreshed, or it was acknowledged already).
pub fn llm_models_drift_apply(
    state: &AppState,
    provider_id: &str,
    model_ids: Option<Vec<String>>,
) -> Result<DriftApplyReport, AppError> {
    let now = time::now_ms();
    let report = {
        let connection = &*state.db().conn()?;
        let book = state.llm.price_book_with(connection)?;
        write(connection, |tx| -> Result<_, AppError> {
            let provider = store::get_provider(tx, provider_id)?
                .ok_or_else(|| AppError::not_found(format!("provider {provider_id} not found")))?;
            let drift = provider.model_drift.ok_or_else(|| {
                AppError::conflict("there is no refreshed model list to apply: refresh first")
            })?;
            let (added, skipped) = match model_ids {
                None => (drift.added, Vec::new()),
                Some(wanted) => {
                    let (taken, left): (Vec<String>, Vec<String>) =
                        wanted.into_iter().partition(|id| drift.added.contains(id));
                    // Keep the refresh's order, not the caller's.
                    let ordered = drift
                        .added
                        .into_iter()
                        .filter(|id| taken.contains(id))
                        .collect();
                    (ordered, left)
                }
            };
            let index = book.catalog_index();
            let listed: Vec<(ListedModel, bool)> = added
                .iter()
                .map(|id| {
                    let mut capabilities = ModelCapabilities::default();
                    if let Some(entry) = index.lookup(id) {
                        entry.apply_to(&mut capabilities);
                    }
                    (
                        ListedModel {
                            id: id.clone(),
                            context: None,
                            max_output: None,
                            capabilities,
                        },
                        false,
                    )
                })
                .collect();
            store::insert_models_from_sniff(tx, provider_id, &listed, now)?;
            store::ack_model_drift(tx, provider_id, now)?;
            Ok(DriftApplyReport { added, skipped })
        })?
    };
    state.llm.touch();
    state.sync.notify_changed();
    state.llm.emit(LlmEvent::ModelsChanged {
        provider_id: provider_id.to_owned(),
    });
    state.llm.emit(LlmEvent::ProvidersChanged);
    Ok(report)
}
