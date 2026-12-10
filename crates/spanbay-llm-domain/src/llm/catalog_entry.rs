//! The summary DTO of one model catalog row (`CatalogEntry`).

use serde::{Deserialize, Serialize};

use spanbay_model::capabilities::{Capability, CapabilitySource, ModelCapabilities};
use spanbay_model::model_catalog::ModelRecord;

/// Metadata of one model as the catalog lookup use-cases return it; the full row is
/// [`spanbay_model::model_catalog::ModelRecord`].
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CatalogEntry {
    /// The model id.
    pub model_id: String,
    /// The catalog family (models.dev provider id) of the row.
    pub provider: String,
    /// `chat` or `embedding`.
    pub mode: String,
    /// Context window in tokens.
    pub max_input_tokens: Option<u64>,
    /// Maximum generated tokens.
    pub max_output_tokens: Option<u64>,
    /// Accepts images.
    pub vision: bool,
    /// Supports function calling.
    pub tools: bool,
    /// Supports reasoning.
    pub reasoning: bool,
    /// Supports prompt caching.
    pub prompt_caching: bool,
    /// USD per million input tokens.
    pub input_cost_per_mtok: Option<f64>,
    /// USD per million output tokens.
    pub output_cost_per_mtok: Option<f64>,
    /// USD per million cache-read input tokens.
    pub cache_read_cost_per_mtok: Option<f64>,
    /// The catalog's known input modalities (`text`, `image`, `audio`, `video`, `pdf`); left out
    /// while unknown.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub input_modalities: Vec<String>,
}

impl CatalogEntry {
    /// Fills the bits a bundled catalogue entry knows (`Catalog` strength). Only positive facts
    /// are recorded: the catalogue omits flags it does not know, so `false` means "unknown", not
    /// "unsupported".
    pub fn apply_to(&self, caps: &mut ModelCapabilities) {
        let lists = |modality: &str| self.input_modalities.iter().any(|m| m == modality);
        for (capability, flag) in [
            (Capability::Vision, self.vision),
            (Capability::Tools, self.tools),
            (Capability::Reasoning, self.reasoning),
            (Capability::PromptCaching, self.prompt_caching),
            (Capability::Embeddings, self.mode == "embedding"),
            (Capability::Document, lists("pdf")),
            (Capability::AudioIn, lists("audio")),
        ] {
            if flag {
                caps.apply(capability, true, CapabilitySource::Catalog);
            }
        }
    }
}

impl From<&ModelRecord> for CatalogEntry {
    fn from(record: &ModelRecord) -> Self {
        Self {
            model_id: record.model_id.clone(),
            provider: record.family.clone(),
            mode: record.kind.as_str().to_owned(),
            max_input_tokens: record.context_tokens,
            max_output_tokens: record.max_output_tokens,
            vision: record.vision,
            tools: record.tools,
            reasoning: record.reasoning,
            prompt_caching: record.prompt_caching,
            input_cost_per_mtok: record.input_per_mtok,
            output_cost_per_mtok: record.output_per_mtok,
            cache_read_cost_per_mtok: record.cache_read_per_mtok,
            input_modalities: record.input_modalities.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry() -> CatalogEntry {
        CatalogEntry {
            model_id: "m".into(),
            provider: "p".into(),
            mode: "chat".into(),
            max_input_tokens: None,
            max_output_tokens: None,
            vision: true,
            tools: false,
            reasoning: true,
            prompt_caching: false,
            input_cost_per_mtok: None,
            output_cost_per_mtok: None,
            cache_read_cost_per_mtok: None,
            input_modalities: Vec::new(),
        }
    }

    #[test]
    fn catalogue_records_only_positive_facts() {
        let mut caps = ModelCapabilities::default();
        entry().apply_to(&mut caps);
        assert_eq!(caps.known(Capability::Vision), Some(true));
        assert_eq!(caps.known(Capability::Reasoning), Some(true));
        // `tools: false` in the catalogue means "unknown", not "unsupported".
        assert_eq!(caps.known(Capability::Tools), None);
        assert!(!caps.known_absent(Capability::Tools));
        assert!(Capability::ALL.iter().all(|c| !caps.get(*c).is_solid()));
    }

    #[test]
    fn catalogue_pdf_and_audio_inputs_become_document_and_audio_in() {
        let mut caps = ModelCapabilities::default();
        CatalogEntry {
            input_modalities: vec!["text".into(), "audio".into(), "pdf".into()],
            ..entry()
        }
        .apply_to(&mut caps);
        assert_eq!(caps.known(Capability::Document), Some(true));
        assert_eq!(caps.known(Capability::AudioIn), Some(true));
        let mut plain = ModelCapabilities::default();
        entry().apply_to(&mut plain);
        assert_eq!(plain.known(Capability::Document), None);
    }
}
