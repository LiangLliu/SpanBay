//! Model prices: the effective [`Price`] of a model and where it came from.
//!
//! Prices are per million tokens in a named currency, or per successful call. What a price costs
//! is in `cost`; which price applies is in `basis`.

use serde::{Deserialize, Serialize};

#[cfg(test)]
use spanbay_model::model_catalog::ModelRecord;
use spanbay_model::model_catalog::{DEFAULT_CURRENCY, ModelPricing, PricingMode};
/// Where an effective price came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PriceSource {
    /// A `custom` per-token price of `model_pricing`.
    Override,
    /// The model catalog (models.dev, or a model the user added).
    Catalog,
    /// A `fixed` per-call price of `model_pricing`.
    Fixed,
}

impl PriceSource {
    /// The identifier stored in `llm_request_log.price_source`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Override => "override",
            Self::Catalog => "catalog",
            Self::Fixed => "fixed",
        }
    }
}

/// An effective price in one currency: per million tokens, or per successful call.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Price {
    /// Per million uncached input tokens; 0 when the price is per call.
    pub input_per_mtok: f64,
    /// Per million output tokens; 0 when the price is per call.
    pub output_per_mtok: f64,
    /// Per million cache-read input tokens; `None` bills them at the input price.
    #[serde(default)]
    pub cache_read_per_mtok: Option<f64>,
    /// Per million cache-write input tokens; `None` bills them at the input price.
    #[serde(default)]
    pub cache_write_per_mtok: Option<f64>,
    /// Per million reasoning tokens; `None` bills them at the output price.
    #[serde(default)]
    pub reasoning_per_mtok: Option<f64>,
    /// ISO 4217 code, three upper-case letters.
    pub currency: String,
    /// Where the price came from.
    pub source: PriceSource,
    /// Currency units per successful request ([`PriceSource::Fixed`]): token counts then do not
    /// matter and the per-token fields are 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub per_call: Option<f64>,
}

impl Price {
    /// The catalog price of `record`; `None` unless both input and output are known.
    #[cfg(test)]
    #[must_use]
    pub fn from_catalog(record: &ModelRecord) -> Option<Self> {
        Some(Self {
            input_per_mtok: record.input_per_mtok?,
            output_per_mtok: record.output_per_mtok?,
            cache_read_per_mtok: record.cache_read_per_mtok,
            cache_write_per_mtok: record.cache_write_per_mtok,
            reasoning_per_mtok: record.reasoning_per_mtok,
            currency: record.currency.clone(),
            source: PriceSource::Catalog,
            per_call: None,
        })
    }

    /// The price a stored `custom` or `fixed` row states; `None` for a `dynamic` row and for a
    /// corrupt one (a missing or out-of-range price), which the resolver then skips.
    #[must_use]
    pub fn from_pricing(pricing: &ModelPricing) -> Option<Self> {
        let valid = pricing.clone().validated().ok()?;
        match valid.mode {
            PricingMode::Dynamic => None,
            PricingMode::Fixed => Some(Self {
                input_per_mtok: 0.0,
                output_per_mtok: 0.0,
                cache_read_per_mtok: None,
                cache_write_per_mtok: None,
                reasoning_per_mtok: None,
                currency: valid.currency,
                source: PriceSource::Fixed,
                per_call: valid.per_call,
            }),
            PricingMode::Custom => Some(Self {
                input_per_mtok: valid.input_per_mtok?,
                output_per_mtok: valid.output_per_mtok?,
                cache_read_per_mtok: valid.cache_read_per_mtok,
                cache_write_per_mtok: valid.cache_write_per_mtok,
                reasoning_per_mtok: valid.reasoning_per_mtok,
                currency: valid.currency,
                source: PriceSource::Override,
                per_call: None,
            }),
        }
    }
}

/// The serde default of a currency field: [`DEFAULT_CURRENCY`].
pub(crate) fn default_currency() -> String {
    DEFAULT_CURRENCY.to_owned()
}
