//! Headless ViewModel, state reducer, form validation, price formatting, and
//! render-free unlisted-model filter cache for Settings › Models › Models & Pricing.
//!
//! Pure-Rust logic with zero UI toolkit dependencies, mirroring `state/mcp_settings.rs`.

use std::collections::BTreeMap;

use spanbay_core::llm::price_book::{EffectivePriceView, UnlistedModel};
use spanbay_core::model::model_catalog::{
    CatalogKind, CatalogSource, CatalogSyncErrorKind, DefaultBasis, MAX_PRICE_PER_MTOK,
    MAX_TOKEN_LIMIT, ModelCatalogQuery, ModelCatalogRow, ModelPricing, PriceBasis, PriceBasisKind,
    PricingFilter, PricingMode, UserModelInput, normalize_currency,
};
use spanbay_core::model::settings::Language;

use crate::i18n::Tr;

/// Default page size for both catalog and unlisted tables.
pub const DEFAULT_MODELS_PAGE_SIZE: u32 = 50;

/// Default search input debounce delay before firing a catalog list query.
pub const MODELS_SEARCH_DEBOUNCE_MS: u64 = 150;

/// Target entity opened on the in-page Detail route.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelDetailTarget {
    /// Synced or user-created catalog model identified by canonical `model_key`.
    CatalogModel(String),
    /// Enabled provider model not yet matched to any catalog row.
    UnlistedProviderModel {
        provider_id: String,
        model_id: String,
    },
}

/// Active in-page sub-route inside Settings › Models › Models & Pricing.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum ModelsRoute {
    #[default]
    List,
    Detail(ModelDetailTarget),
    NewCustomModel,
}

/// Primary scope segmented filter on the List route.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ModelsScope {
    /// Models currently enabled across configured providers (default).
    #[default]
    InUse,
    /// Unlisted / unpriced enabled provider models needing governance.
    NeedsPricing,
    /// User-created custom catalog models (`source = user`).
    Custom,
    /// Complete synced + custom catalog.
    FullCatalog,
}

impl ModelsScope {
    pub const ALL: [Self; 4] = [
        Self::InUse,
        Self::NeedsPricing,
        Self::Custom,
        Self::FullCatalog,
    ];

    #[must_use]
    pub const fn index(self) -> usize {
        match self {
            Self::InUse => 0,
            Self::NeedsPricing => 1,
            Self::Custom => 2,
            Self::FullCatalog => 3,
        }
    }

    #[must_use]
    pub const fn from_index(idx: usize) -> Self {
        match idx {
            1 => Self::NeedsPricing,
            2 => Self::Custom,
            3 => Self::FullCatalog,
            _ => Self::InUse,
        }
    }

    /// Returns `true` when the scope queries the `model_catalog` table rather than the
    /// in-memory unlisted list.
    #[must_use]
    pub const fn uses_catalog_query(self) -> bool {
        !matches!(self, Self::NeedsPricing)
    }
}

/// Pricing status sub-filter inside the `NeedsPricing` (unlisted) scope.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UnlistedPriceFilter {
    #[default]
    All,
    Unpriced,
    Priced,
}

/// Generation-based debounce state for search inputs.
///
/// The UI shell schedules a timer for `MODELS_SEARCH_DEBOUNCE_MS` carrying the returned
/// generation token; only the matching generation commits, superseding earlier keystrokes.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SearchDebounceState {
    pub raw_query: String,
    pub committed_query: String,
    pub generation: u64,
    pub pending: bool,
}

impl SearchDebounceState {
    /// Records an edited input value. Returns `Some(generation)` when the trimmed query changed
    /// and a debounced refresh should be scheduled; `None` when unchanged.
    pub fn on_input(&mut self, value: &str) -> Option<u64> {
        let trimmed = value.trim();
        if trimmed == self.raw_query {
            return None;
        }
        self.raw_query.clear();
        self.raw_query.push_str(trimmed);
        self.generation = self.generation.wrapping_add(1);
        self.pending = self.raw_query != self.committed_query;
        Some(self.generation)
    }

    /// Commits a pending debounced search if `generation` is still current.
    /// Returns `true` when `committed_query` changed and callers should reload/refilter.
    pub fn commit_if_current(&mut self, generation: u64) -> bool {
        if generation != self.generation || !self.pending {
            return false;
        }
        self.pending = false;
        if self.committed_query == self.raw_query {
            return false;
        }
        self.committed_query.clone_from(&self.raw_query);
        true
    }

    /// Immediately commits `raw_query` (e.g. on Enter), invalidating any in-flight debounce timer.
    /// Returns `true` when `committed_query` changed or a pending change was flushed.
    pub fn commit_now(&mut self) -> bool {
        let was_pending = self.pending;
        self.pending = false;
        self.generation = self.generation.wrapping_add(1);
        if self.committed_query == self.raw_query {
            return was_pending;
        }
        self.committed_query.clone_from(&self.raw_query);
        true
    }

    /// Clears both raw and committed queries. Returns `true` if either was non-empty.
    pub fn clear(&mut self) -> bool {
        if self.raw_query.is_empty() && self.committed_query.is_empty() && !self.pending {
            return false;
        }
        self.raw_query.clear();
        self.committed_query.clear();
        self.pending = false;
        self.generation = self.generation.wrapping_add(1);
        true
    }
}

/// Provider count summary derived once whenever the unlisted model list refreshes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnlistedProviderFacet {
    pub provider_id: String,
    pub provider_name: String,
    pub count: usize,
}

/// Pre-filtered index over [`UnlistedModel`] rows kept outside render paths.
///
/// Recomputes `filtered_indices` only when the backing items, provider filter, pricing filter,
/// or committed query change — render passes iterate slices with zero allocation or rescanning.
#[derive(Debug, Clone, Default)]
pub struct UnlistedFilterCache {
    items: Vec<UnlistedModel>,
    provider_id: Option<String>,
    price_filter: UnlistedPriceFilter,
    query_lower: String,
    filtered_indices: Vec<usize>,
    provider_facets: Vec<UnlistedProviderFacet>,
    unpriced_count: usize,
}

impl UnlistedFilterCache {
    /// Replaces the backing unlisted rows, updates provider facets and counts, drops a stale
    /// provider filter if that provider disappeared, and recomputes filtered indices.
    pub fn set_items(&mut self, items: Vec<UnlistedModel>) {
        self.items = items;
        self.unpriced_count = self.items.iter().filter(|u| u.effective.is_none()).count();

        let mut counts: BTreeMap<(String, String), usize> = BTreeMap::new();
        for item in &self.items {
            *counts
                .entry((item.provider_name.clone(), item.provider_id.clone()))
                .or_insert(0) += 1;
        }
        self.provider_facets = counts
            .into_iter()
            .map(
                |((provider_name, provider_id), count)| UnlistedProviderFacet {
                    provider_id,
                    provider_name,
                    count,
                },
            )
            .collect();

        if let Some(pid) = &self.provider_id
            && !self.provider_facets.iter().any(|f| &f.provider_id == pid)
        {
            self.provider_id = None;
        }
        self.rebuild_filtered();
    }

    pub fn set_provider(&mut self, provider_id: Option<String>) -> bool {
        if self.provider_id == provider_id {
            return false;
        }
        self.provider_id = provider_id;
        self.rebuild_filtered();
        true
    }

    pub fn set_price_filter(&mut self, filter: UnlistedPriceFilter) -> bool {
        if self.price_filter == filter {
            return false;
        }
        self.price_filter = filter;
        self.rebuild_filtered();
        true
    }

    pub fn set_query(&mut self, query: &str) -> bool {
        let lower = query.trim().to_lowercase();
        if self.query_lower == lower {
            return false;
        }
        self.query_lower = lower;
        self.rebuild_filtered();
        true
    }

    pub fn clear_filters(&mut self) -> bool {
        if !self.has_active_filters() {
            return false;
        }
        self.provider_id = None;
        self.price_filter = UnlistedPriceFilter::All;
        self.query_lower.clear();
        self.rebuild_filtered();
        true
    }

    #[must_use]
    pub fn has_active_filters(&self) -> bool {
        self.provider_id.is_some()
            || self.price_filter != UnlistedPriceFilter::All
            || !self.query_lower.is_empty()
    }

    #[must_use]
    pub fn provider_filter(&self) -> Option<&str> {
        self.provider_id.as_deref()
    }

    #[must_use]
    pub const fn price_filter(&self) -> UnlistedPriceFilter {
        self.price_filter
    }

    #[must_use]
    pub fn total_count(&self) -> usize {
        self.items.len()
    }

    #[must_use]
    pub const fn unpriced_count(&self) -> usize {
        self.unpriced_count
    }

    #[must_use]
    pub fn priced_count(&self) -> usize {
        self.items.len().saturating_sub(self.unpriced_count)
    }

    #[must_use]
    pub fn filtered_len(&self) -> usize {
        self.filtered_indices.len()
    }

    #[must_use]
    pub fn provider_facets(&self) -> &[UnlistedProviderFacet] {
        &self.provider_facets
    }

    #[must_use]
    pub fn items(&self) -> &[UnlistedModel] {
        &self.items
    }

    #[must_use]
    pub fn find(&self, provider_id: &str, model_id: &str) -> Option<&UnlistedModel> {
        self.items
            .iter()
            .find(|u| u.provider_id == provider_id && u.model_id == model_id)
    }

    /// Returns the bounded page slice of filtered items plus `(clamped_page, total_pages)`.
    #[must_use]
    pub fn page_items(
        &self,
        page_index: usize,
        page_size: usize,
    ) -> (Vec<&UnlistedModel>, usize, usize) {
        let size = page_size.max(1);
        let total = self.filtered_indices.len();
        let total_pages = total.div_ceil(size).max(1);
        let clamped_page = page_index.min(total_pages.saturating_sub(1));
        let start = clamped_page * size;
        let end = (start + size).min(total);
        let slice = self.filtered_indices[start..end]
            .iter()
            .filter_map(|&idx| self.items.get(idx))
            .collect();
        (slice, clamped_page, total_pages)
    }

    fn rebuild_filtered(&mut self) {
        self.filtered_indices.clear();
        for (idx, item) in self.items.iter().enumerate() {
            if let Some(pid) = &self.provider_id
                && &item.provider_id != pid
            {
                continue;
            }
            match self.price_filter {
                UnlistedPriceFilter::All => {}
                UnlistedPriceFilter::Unpriced if item.effective.is_some() => continue,
                UnlistedPriceFilter::Priced if item.effective.is_none() => continue,
                _ => {}
            }
            if !self.query_lower.is_empty()
                && !item.model_id.to_lowercase().contains(&self.query_lower)
                && !item
                    .provider_name
                    .to_lowercase()
                    .contains(&self.query_lower)
            {
                continue;
            }
            self.filtered_indices.push(idx);
        }
    }
}

/// Complete headless state for Settings › Models › Models & Pricing.
#[derive(Debug, Clone)]
pub struct ModelsSettingsState {
    pub route: ModelsRoute,
    pub scope: ModelsScope,
    pub catalog_search: SearchDebounceState,
    pub unlisted_search: SearchDebounceState,
    pub unlisted_cache: UnlistedFilterCache,
    pub publisher: Option<String>,
    pub kind: Option<CatalogKind>,
    pub pricing_filter: Option<PricingFilter>,
    pub distributor_entries: bool,
    pub page_index: usize,
    pub page_size: u32,
    pub unlisted_page: usize,
    pub unlisted_page_size: usize,
}

impl Default for ModelsSettingsState {
    fn default() -> Self {
        Self {
            route: ModelsRoute::List,
            scope: ModelsScope::InUse,
            catalog_search: SearchDebounceState::default(),
            unlisted_search: SearchDebounceState::default(),
            unlisted_cache: UnlistedFilterCache::default(),
            publisher: None,
            kind: None,
            pricing_filter: None,
            distributor_entries: false,
            page_index: 0,
            page_size: DEFAULT_MODELS_PAGE_SIZE,
            unlisted_page: 0,
            unlisted_page_size: DEFAULT_MODELS_PAGE_SIZE as usize,
        }
    }
}

impl ModelsSettingsState {
    pub fn open_list(&mut self) {
        self.route = ModelsRoute::List;
    }

    pub fn open_catalog_detail(&mut self, model_key: impl Into<String>) {
        self.route = ModelsRoute::Detail(ModelDetailTarget::CatalogModel(model_key.into()));
    }

    pub fn open_unlisted_detail(
        &mut self,
        provider_id: impl Into<String>,
        model_id: impl Into<String>,
    ) {
        self.route = ModelsRoute::Detail(ModelDetailTarget::UnlistedProviderModel {
            provider_id: provider_id.into(),
            model_id: model_id.into(),
        });
    }

    pub fn open_new_custom(&mut self) {
        self.route = ModelsRoute::NewCustomModel;
    }

    /// Switches the active list scope and returns `true` when a catalog backend reload is needed.
    pub fn set_scope(&mut self, scope: ModelsScope) -> bool {
        if self.scope == scope && self.route == ModelsRoute::List {
            return false;
        }
        self.route = ModelsRoute::List;
        self.scope = scope;
        self.page_index = 0;
        self.unlisted_page = 0;
        if scope == ModelsScope::Custom {
            self.publisher = None;
            self.pricing_filter = None;
            self.distributor_entries = false;
        }
        scope.uses_catalog_query()
    }

    /// Clears all active filters for the current scope.
    pub fn clear_active_filters(&mut self) -> bool {
        if self.scope == ModelsScope::NeedsPricing {
            let cleared_q = self.unlisted_search.clear();
            let cleared_f = self.unlisted_cache.clear_filters();
            self.unlisted_page = 0;
            cleared_q || cleared_f
        } else {
            let changed = self.catalog_search.clear()
                || self.publisher.take().is_some()
                || self.kind.take().is_some()
                || self.pricing_filter.take().is_some()
                || std::mem::take(&mut self.distributor_entries);
            self.page_index = 0;
            changed
        }
    }

    /// Commits a debounced unlisted search generation and updates `unlisted_cache`.
    pub fn commit_unlisted_search(&mut self, generation: u64) -> bool {
        if self.unlisted_search.commit_if_current(generation) {
            self.unlisted_cache
                .set_query(&self.unlisted_search.committed_query);
            self.unlisted_page = 0;
            return true;
        }
        false
    }

    /// Immediately commits `unlisted_search` (e.g. on Enter) and updates `unlisted_cache`.
    pub fn commit_unlisted_search_now(&mut self) -> bool {
        if self.unlisted_search.commit_now() {
            self.unlisted_cache
                .set_query(&self.unlisted_search.committed_query);
            self.unlisted_page = 0;
            true
        } else {
            false
        }
    }

    /// Builds the `ModelCatalogQuery` corresponding to the current scope, filters, and paging.
    #[must_use]
    pub fn build_catalog_query(&self) -> ModelCatalogQuery {
        let search = (!self.catalog_search.committed_query.is_empty())
            .then(|| self.catalog_search.committed_query.clone());
        let (in_use, source, publisher, mode, distributor_entries) = match self.scope {
            ModelsScope::InUse => (
                Some(true),
                None,
                self.publisher.clone(),
                self.pricing_filter,
                false,
            ),
            ModelsScope::Custom => (None, Some(CatalogSource::User), None, None, false),
            ModelsScope::FullCatalog => (
                None,
                None,
                self.publisher.clone(),
                self.pricing_filter,
                self.distributor_entries,
            ),
            ModelsScope::NeedsPricing => (Some(true), None, None, Some(PricingFilter::None), false),
        };
        ModelCatalogQuery {
            search,
            family: None,
            kind: self.kind,
            source,
            mode,
            publisher,
            model_key: None,
            in_use,
            distributor_entries: distributor_entries.then_some(true),
            offset: Some((self.page_index as u32).saturating_mul(self.page_size)),
            limit: Some(self.page_size),
        }
    }
}

/// Identifies a numeric price field for structured validation errors.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PriceField {
    Input,
    Output,
    CacheRead,
    CacheWrite,
    Reasoning,
    PerCall,
}

impl PriceField {
    #[must_use]
    pub fn label(self, lang: Language) -> &'static str {
        let s = Tr::new(lang).settings();
        match self {
            Self::Input => s.catalog_col_input(),
            Self::Output => s.catalog_col_output(),
            Self::CacheRead => s.catalog_offers_cache_read(),
            Self::CacheWrite => s.catalog_field_cache_write(),
            Self::Reasoning => s.drawer_forms_reasoning(),
            Self::PerCall => s.drawer_forms_price_per_successful_call(),
        }
    }
}

/// Identifies a numeric token limit field for structured validation errors.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenLimitField {
    Context,
    MaxOutput,
}

impl TokenLimitField {
    #[must_use]
    pub fn label(self, lang: Language) -> &'static str {
        let s = Tr::new(lang).settings();
        match self {
            Self::Context => s.sec_agent_context(),
            Self::MaxOutput => s.catalog_col_max_output(),
        }
    }
}

/// Validation failure returned when parsing pricing or custom-model drafts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelsValidationError {
    FamilyAndModelRequired,
    TargetCatalogModelRequired,
    InvalidCurrency(String),
    RequiredPrice(PriceField),
    InvalidNumber(PriceField),
    PriceOutOfRange(PriceField),
    InvalidPositiveInt(TokenLimitField),
    TokenLimitOutOfRange(TokenLimitField),
    CoreValidation(String),
}

impl ModelsValidationError {
    /// Localizes the validation error for inline form display.
    #[must_use]
    pub fn message(&self, lang: Language) -> String {
        let s = Tr::new(lang).settings();
        match self {
            Self::FamilyAndModelRequired => s.drawer_err_family_model_required().to_owned(),
            Self::TargetCatalogModelRequired => Tr::new(lang)
                .shared()
                .models_err_target_catalog_required()
                .to_owned(),
            Self::InvalidCurrency(msg) | Self::CoreValidation(msg) => msg.clone(),
            Self::RequiredPrice(PriceField::PerCall) => s.drawer_err_per_call_required().to_owned(),
            Self::RequiredPrice(PriceField::Input) => s.drawer_err_input_required().to_owned(),
            Self::RequiredPrice(PriceField::Output) => s.drawer_err_output_required().to_owned(),
            Self::RequiredPrice(field) => s.drawer_err_invalid_number(field.label(lang)),
            Self::InvalidNumber(field) => s.drawer_err_invalid_number(field.label(lang)),
            Self::PriceOutOfRange(field) => s.drawer_err_non_negative(field.label(lang)),
            Self::InvalidPositiveInt(field) => s.drawer_err_positive_int(field.label(lang)),
            Self::TokenLimitOutOfRange(field) => s.drawer_err_gt_zero(field.label(lang)),
        }
    }
}

/// Raw string draft for editing default model pricing or a provider-scoped price override.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PricingFormDraft {
    pub mode: PricingMode,
    pub currency: String,
    pub catalog_family: Option<String>,
    pub input: String,
    pub output: String,
    pub cache_read: String,
    pub cache_write: String,
    pub reasoning: String,
    pub per_call: String,
}

/// Raw string draft for creating or editing a user-defined custom catalog model.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CustomModelFormDraft {
    pub family: String,
    pub model_id: String,
    pub name: String,
    pub kind: CatalogKind,
    pub context: String,
    pub max_output: String,
    pub reasoning: bool,
    pub vision: bool,
    pub tools: bool,
    pub currency: String,
    pub input: String,
    pub output: String,
    pub cache_read: String,
    pub cache_write: String,
    pub reasoning_price: String,
}

/// Draft for mapping an unlisted provider model to a catalog model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnlistedMappingDraft {
    pub provider_id: String,
    pub model_id: String,
    pub target_model_key: String,
    /// When `true` (default), removes any previously saved manual override on `(provider_id, model_id)`
    /// so the mapped catalog model's pricing takes effect immediately.
    pub clear_manual_price: bool,
}

impl UnlistedMappingDraft {
    #[must_use]
    pub fn new(provider_id: impl Into<String>, model_id: impl Into<String>) -> Self {
        Self {
            provider_id: provider_id.into(),
            model_id: model_id.into(),
            target_model_key: String::new(),
            clear_manual_price: true,
        }
    }

    /// Validates that the mapping names a provider model and target catalog key.
    ///
    /// # Errors
    /// Returns [`ModelsValidationError`] if required identifiers are blank.
    pub fn validate(&self) -> Result<(), ModelsValidationError> {
        if self.provider_id.trim().is_empty() || self.model_id.trim().is_empty() {
            return Err(ModelsValidationError::FamilyAndModelRequired);
        }
        if self.target_model_key.trim().is_empty() {
            return Err(ModelsValidationError::TargetCatalogModelRequired);
        }
        Ok(())
    }
}

/// Parses an optional non-negative finite price within `0..=MAX_PRICE_PER_MTOK`.
///
/// # Errors
/// Returns [`ModelsValidationError::InvalidNumber`] or [`ModelsValidationError::PriceOutOfRange`].
pub fn parse_opt_price(raw: &str, field: PriceField) -> Result<Option<f64>, ModelsValidationError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let val: f64 = trimmed
        .parse()
        .map_err(|_| ModelsValidationError::InvalidNumber(field))?;
    if !val.is_finite() || !(0.0..=MAX_PRICE_PER_MTOK).contains(&val) {
        return Err(ModelsValidationError::PriceOutOfRange(field));
    }
    Ok(Some(val))
}

/// Parses an optional positive token limit within `1..=MAX_TOKEN_LIMIT`.
///
/// # Errors
/// Returns [`ModelsValidationError::InvalidPositiveInt`] or
/// [`ModelsValidationError::TokenLimitOutOfRange`].
pub fn parse_opt_token_limit(
    raw: &str,
    field: TokenLimitField,
) -> Result<Option<u64>, ModelsValidationError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let val: u64 = trimmed
        .parse()
        .map_err(|_| ModelsValidationError::InvalidPositiveInt(field))?;
    if val == 0 || val > MAX_TOKEN_LIMIT {
        return Err(ModelsValidationError::TokenLimitOutOfRange(field));
    }
    Ok(Some(val))
}

/// Parses and validates a [`PricingFormDraft`] into a core [`ModelPricing`].
///
/// # Errors
/// Returns [`ModelsValidationError`] on missing required fields, bad numbers, or invalid currency.
pub fn parse_pricing_draft(
    provider_id: &str,
    model_id: &str,
    draft: &PricingFormDraft,
) -> Result<ModelPricing, ModelsValidationError> {
    let mut pricing = ModelPricing::dynamic(provider_id, model_id);
    pricing.mode = draft.mode;
    pricing.currency = normalize_currency(&draft.currency)
        .map_err(|e| ModelsValidationError::InvalidCurrency(e.message().to_owned()))?;
    match draft.mode {
        PricingMode::Dynamic => {
            pricing.catalog_family = draft
                .catalog_family
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
        }
        PricingMode::Fixed => {
            let per_call = parse_opt_price(&draft.per_call, PriceField::PerCall)?
                .ok_or(ModelsValidationError::RequiredPrice(PriceField::PerCall))?;
            pricing.per_call = Some(per_call);
        }
        PricingMode::Custom => {
            pricing.input_per_mtok = Some(
                parse_opt_price(&draft.input, PriceField::Input)?
                    .ok_or(ModelsValidationError::RequiredPrice(PriceField::Input))?,
            );
            pricing.output_per_mtok = Some(
                parse_opt_price(&draft.output, PriceField::Output)?
                    .ok_or(ModelsValidationError::RequiredPrice(PriceField::Output))?,
            );
            pricing.cache_read_per_mtok =
                parse_opt_price(&draft.cache_read, PriceField::CacheRead)?;
            pricing.cache_write_per_mtok =
                parse_opt_price(&draft.cache_write, PriceField::CacheWrite)?;
            pricing.reasoning_per_mtok = parse_opt_price(&draft.reasoning, PriceField::Reasoning)?;
        }
    }
    pricing
        .validated()
        .map_err(|e| ModelsValidationError::CoreValidation(e.message().to_owned()))
}

/// Parses and validates a [`CustomModelFormDraft`] into a core [`UserModelInput`].
///
/// - [`PricingMode::Dynamic`] ("No price"): ignores any stale price strings and sets all token
///   rates to `None`.
/// - [`PricingMode::Fixed`] ("Per-request"): preserves `existing_row`'s token rates when editing
///   an existing custom model (or sets all token rates to `None` when creating a new one).
/// - [`PricingMode::Custom`] ("Custom token rates"): requires both `input` and `output` prices and
///   validates optional cache/reasoning rates.
///
/// # Errors
/// Returns [`ModelsValidationError`] when publisher/id, token limits, currency, or prices fail validation.
pub fn parse_custom_model_draft(
    draft: &CustomModelFormDraft,
    existing_row: Option<&ModelCatalogRow>,
    active_pricing_mode: PricingMode,
) -> Result<UserModelInput, ModelsValidationError> {
    let family = draft.family.trim().to_owned();
    let model_id = draft.model_id.trim().to_owned();
    if family.is_empty() || model_id.is_empty() {
        return Err(ModelsValidationError::FamilyAndModelRequired);
    }
    let currency = normalize_currency(&draft.currency)
        .map_err(|e| ModelsValidationError::InvalidCurrency(e.message().to_owned()))?;
    let (in_p, out_p, cr_p, cw_p, r_p) = match active_pricing_mode {
        PricingMode::Dynamic => (None, None, None, None, None),
        PricingMode::Fixed => match existing_row {
            Some(row) => (
                row.input_per_mtok,
                row.output_per_mtok,
                row.cache_read_per_mtok,
                row.cache_write_per_mtok,
                row.reasoning_per_mtok,
            ),
            None => (None, None, None, None, None),
        },
        PricingMode::Custom => (
            Some(
                parse_opt_price(&draft.input, PriceField::Input)?
                    .ok_or(ModelsValidationError::RequiredPrice(PriceField::Input))?,
            ),
            Some(
                parse_opt_price(&draft.output, PriceField::Output)?
                    .ok_or(ModelsValidationError::RequiredPrice(PriceField::Output))?,
            ),
            parse_opt_price(&draft.cache_read, PriceField::CacheRead)?,
            parse_opt_price(&draft.cache_write, PriceField::CacheWrite)?,
            parse_opt_price(&draft.reasoning_price, PriceField::Reasoning)?,
        ),
    };
    Ok(UserModelInput {
        family,
        model_id,
        name: draft.name.trim().to_owned(),
        kind: draft.kind,
        context_tokens: parse_opt_token_limit(&draft.context, TokenLimitField::Context)?,
        max_output_tokens: parse_opt_token_limit(&draft.max_output, TokenLimitField::MaxOutput)?,
        reasoning: draft.reasoning,
        vision: draft.vision,
        tools: draft.tools,
        input_per_mtok: in_p,
        output_per_mtok: out_p,
        cache_read_per_mtok: cr_p,
        cache_write_per_mtok: cw_p,
        reasoning_per_mtok: r_p,
        currency,
    })
}

/// UI-agnostic semantic badge tone for price source tags.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PriceBadgeTone {
    Neutral,
    Accent,
    Success,
    Warning,
}

/// Formatted price columns + effective source label for one catalog row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RowPriceSummary {
    pub input: String,
    pub output: String,
    pub cache: String,
    pub source_label: String,
    pub tone: PriceBadgeTone,
}

/// Maps ISO 4217 currency codes (case-insensitive) to their short display symbol.
#[must_use]
pub fn currency_symbol(code: &str) -> &'static str {
    match code.trim().to_ascii_uppercase().as_str() {
        "CNY" | "RMB" | "JPY" => "¥",
        "EUR" => "€",
        "GBP" => "£",
        "HKD" => "HK$",
        _ => "$",
    }
}

/// Formats a non-negative price cleanly (2 decimals for normal prices, up to 4 for small fractions).
#[must_use]
pub fn format_money(amount: f64, currency: &str) -> String {
    let sym = currency_symbol(currency);
    if !amount.is_finite() {
        return "—".into();
    }
    if amount == 0.0 {
        return format!("{sym}0.00");
    }
    if amount >= 0.01 {
        let two = format!("{amount:.2}");
        if (amount - two.parse::<f64>().unwrap_or(amount)).abs() < 1e-6 {
            return format!("{sym}{two}");
        }
    }
    let s = format!("{amount:.4}");
    let trimmed = s.trim_end_matches('0').trim_end_matches('.');
    format!("{sym}{trimmed}")
}

/// Formats token counts compactly (`128K`, `64K`, `1M`, `16.4K`), supporting exact decimal and
/// power-of-two window sizes cleanly.
#[must_use]
pub fn format_tokens_compact(tokens: Option<u64>) -> String {
    let Some(n) = tokens else {
        return "—".into();
    };
    if n >= 1_000_000 {
        let m = n as f64 / 1_000_000.0;
        if (m - m.round()).abs() < 0.05 {
            format!("{}M", m.round() as u64)
        } else {
            format!("{m:.1}M")
        }
    } else if n >= 1_000 && n.is_multiple_of(1_000) {
        format!("{}K", n / 1_000)
    } else if n >= 1_024 && n.is_multiple_of(1_024) {
        format!("{}K", n / 1_024)
    } else if n >= 1_000 {
        let k = n as f64 / 1_000.0;
        if (k - k.round()).abs() < 0.05 {
            format!("{}K", k.round() as u64)
        } else {
            format!("{k:.1}K")
        }
    } else {
        n.to_string()
    }
}

/// Compact plain float representation for editable form fields (`2.0 -> "2"`).
#[must_use]
pub fn format_opt_price_input(v: Option<f64>) -> String {
    v.map_or_else(String::new, |n| format!("{n}"))
}

/// Formats an [`EffectivePriceView`] for inline price badges and tables.
#[must_use]
pub fn format_effective_price(view: &EffectivePriceView, lang: Language) -> String {
    let p = &view.price;
    if let Some(per_call) = p.per_call {
        let amt = format_money(per_call, &p.currency);
        return Tr::new(lang).settings().format_call(amt);
    }
    let inp = format_money(p.input_per_mtok, &p.currency);
    let out = format_money(p.output_per_mtok, &p.currency);
    format!("{inp} / {out}")
}

/// Describes the pricing rule (`PriceBasis`) that produced an effective price.
#[must_use]
pub fn format_effective_source(basis: &PriceBasis, lang: Language) -> String {
    let s = Tr::new(lang).settings();
    let fam = basis
        .family_name
        .as_deref()
        .or(basis.family.as_deref())
        .unwrap_or("");
    let base: String = match basis.kind {
        PriceBasisKind::ProviderModel => s.format_provider_override().into(),
        PriceBasisKind::Provider => s.format_provider_catalog(fam),
        PriceBasisKind::Model => s.format_model_default_override().into(),
        PriceBasisKind::Official => {
            if fam.is_empty() {
                s.format_official().into()
            } else {
                s.format_official_2(fam)
            }
        }
        PriceBasisKind::Reference => {
            if fam.is_empty() {
                s.format_reference().into()
            } else {
                s.format_reference_2(fam)
            }
        }
    };
    if let Some(relay) = &basis.relay {
        format!("{base} ×{}", relay.multiplier)
    } else {
        base
    }
}

/// Formats cache read/write price pairs (`"$0.30 / $3.75"`, `"$0.10"`, `"—"`).
#[must_use]
pub fn format_cache_pair(read: Option<f64>, write: Option<f64>, currency: &str) -> String {
    match (read, write) {
        (None, None) => "—".into(),
        (Some(r), None) => format_money(r, currency),
        (None, Some(w)) => format!("— / {}", format_money(w, currency)),
        (Some(r), Some(w)) => format!(
            "{} / {}",
            format_money(r, currency),
            format_money(w, currency)
        ),
    }
}

/// Formats display prices, source label, and badge tone for one [`ModelCatalogRow`].
#[must_use]
pub fn format_row_price_summary(row: &ModelCatalogRow, lang: Language) -> RowPriceSummary {
    let s = Tr::new(lang).settings();
    match row.pricing.mode {
        PricingMode::Fixed => {
            let cur = &row.pricing.currency;
            let amt = row
                .pricing
                .per_call
                .map_or_else(|| "—".into(), |v| format_money(v, cur));
            RowPriceSummary {
                input: s.format_call(amt),
                output: "—".into(),
                cache: "—".into(),
                source_label: s.catalog_mode_fixed().into(),
                tone: PriceBadgeTone::Accent,
            }
        }
        PricingMode::Custom => {
            let cur = &row.pricing.currency;
            RowPriceSummary {
                input: row
                    .pricing
                    .input_per_mtok
                    .map_or_else(|| "—".into(), |v| format_money(v, cur)),
                output: row
                    .pricing
                    .output_per_mtok
                    .map_or_else(|| "—".into(), |v| format_money(v, cur)),
                cache: format_cache_pair(
                    row.pricing.cache_read_per_mtok,
                    row.pricing.cache_write_per_mtok,
                    cur,
                ),
                source_label: s.network_mode_custom().into(),
                tone: PriceBadgeTone::Accent,
            }
        }
        PricingMode::Dynamic => {
            let cur = &row.currency;
            let has_price = row.input_per_mtok.is_some() && row.output_per_mtok.is_some();
            let input = row
                .input_per_mtok
                .map_or_else(|| "—".into(), |v| format_money(v, cur));
            let output = row
                .output_per_mtok
                .map_or_else(|| "—".into(), |v| format_money(v, cur));
            let cache = format_cache_pair(row.cache_read_per_mtok, row.cache_write_per_mtok, cur);
            if let Some(fam) = &row.pricing.catalog_family {
                RowPriceSummary {
                    input,
                    output,
                    cache,
                    source_label: s.format_catalog(fam),
                    tone: PriceBadgeTone::Accent,
                }
            } else if !has_price {
                RowPriceSummary {
                    input: "—".into(),
                    output: "—".into(),
                    cache: "—".into(),
                    source_label: s.catalog_mode_none().into(),
                    tone: PriceBadgeTone::Warning,
                }
            } else {
                let source_label = match row.price_basis {
                    Some(DefaultBasis::Reference) => s.format_reference(),
                    _ => s.drawer_forms_catalog(),
                };
                RowPriceSummary {
                    input,
                    output,
                    cache,
                    source_label: source_label.into(),
                    tone: PriceBadgeTone::Neutral,
                }
            }
        }
    }
}

/// Formats a Unix millisecond timestamp as `YYYY-MM-DD` (UTC).
#[must_use]
pub fn format_ymd(ts_ms: i64) -> String {
    let days = ts_ms.div_euclid(86_400_000);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    format!("{year:04}-{m:02}-{d:02}")
}

/// Formats a relative duration string (`just now`, `3m ago`, `2h ago`, `5d ago`).
#[must_use]
pub fn format_ago(ts_ms: i64, now_ms: i64, lang: Language) -> String {
    let diff_s = ((now_ms - ts_ms).max(0)) / 1000;
    if diff_s < 60 {
        Tr::new(lang).common().time_just_now().into()
    } else if diff_s < 3600 {
        Tr::new(lang).settings().widgets_m_ago(diff_s / 60)
    } else if diff_s < 86_400 {
        Tr::new(lang).settings().widgets_h_ago(diff_s / 3600)
    } else {
        Tr::new(lang).settings().widgets_d_ago(diff_s / 86_400)
    }
}

/// Formats a future due timestamp for automatic catalog sync.
#[must_use]
pub fn format_next_due(next_due_ms: i64, now_ms: i64, lang: Language) -> String {
    let rem_s = (next_due_ms - now_ms) / 1000;
    let s = Tr::new(lang).settings();
    if rem_s <= 60 {
        s.format_next_check_due_soon().into()
    } else if rem_s < 3600 {
        s.format_next_check_in_m(rem_s / 60)
    } else if rem_s < 86_400 {
        s.format_next_check_in_h(rem_s / 3600)
    } else {
        s.format_next_check(format_ymd(next_due_ms))
    }
}

/// Localizes a catalog sync failure using [`CatalogSyncErrorKind`] and optional HTTP status.
#[must_use]
pub fn format_sync_error(
    kind: Option<CatalogSyncErrorKind>,
    status: Option<u16>,
    raw: Option<&str>,
    lang: Language,
) -> String {
    let s = Tr::new(lang).settings();
    match kind {
        Some(CatalogSyncErrorKind::Network) => s.format_could_not_reach_models_dev().into(),
        Some(CatalogSyncErrorKind::Timeout) => s.format_models_dev_did_not_respond().into(),
        Some(CatalogSyncErrorKind::Http) => {
            let code = status.unwrap_or(0);
            if code >= 500 {
                s.format_models_dev_temporarily_unavailable_http(code)
            } else {
                s.format_models_dev_rejected_the_request(code)
            }
        }
        Some(CatalogSyncErrorKind::TooLarge) => s.format_catalog_download_exceeded_16_mib().into(),
        Some(CatalogSyncErrorKind::Invalid) => s.format_models_dev_returned_an_invalid().into(),
        Some(CatalogSyncErrorKind::TooFew) => s.format_catalog_had_too_few_models().into(),
        _ => raw.unwrap_or("Sync failed").to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use spanbay_core::llm::usage::{Price, PriceSource};
    use spanbay_core::model::model_catalog::RelayPricing;

    fn sample_unlisted(pid: &str, pname: &str, mid: &str, priced: bool) -> UnlistedModel {
        UnlistedModel {
            provider_id: pid.into(),
            provider_name: pname.into(),
            model_id: mid.into(),
            model_key: format!("id:{mid}"),
            pricing: None,
            effective: priced.then(|| EffectivePriceView {
                price: Price {
                    input_per_mtok: 1.0,
                    output_per_mtok: 4.0,
                    cache_read_per_mtok: None,
                    cache_write_per_mtok: None,
                    reasoning_per_mtok: None,
                    per_call: None,
                    currency: "CNY".into(),
                    source: PriceSource::Override,
                },
                basis: PriceBasis {
                    kind: PriceBasisKind::ProviderModel,
                    family: None,
                    family_name: None,
                    reference_from: Vec::new(),
                    fallback: false,
                    relay: None,
                },
            }),
        }
    }

    fn sample_catalog_row(mode: PricingMode) -> ModelCatalogRow {
        let mut pricing = ModelPricing::dynamic("", "deepseek-v4-pro");
        pricing.mode = mode;
        pricing.currency = "CNY".into();
        if mode == PricingMode::Custom {
            pricing.input_per_mtok = Some(2.0);
            pricing.output_per_mtok = Some(8.0);
            pricing.cache_read_per_mtok = Some(0.5);
        } else if mode == PricingMode::Fixed {
            pricing.per_call = Some(0.005);
        }
        ModelCatalogRow {
            family: "deepseek".into(),
            family_name: "DeepSeek".into(),
            model_id: "deepseek-v4-pro".into(),
            name: "DeepSeek V4 Pro".into(),
            release_date: Some("2026-09-12".into()),
            model_key: "deepseek/deepseek-v4-pro".into(),
            publisher: "deepseek".into(),
            publisher_name: "DeepSeek".into(),
            provider_count: 2,
            kind: CatalogKind::Chat,
            context_tokens: Some(128_000),
            max_output_tokens: Some(16_384),
            reasoning: true,
            vision: false,
            tools: true,
            input_per_mtok: Some(2.0),
            output_per_mtok: Some(8.0),
            cache_read_per_mtok: Some(0.5),
            cache_write_per_mtok: None,
            reasoning_per_mtok: Some(8.0),
            currency: "CNY".into(),
            source: CatalogSource::ModelsDev,
            synced_at_ms: 0,
            pricing,
            provider_overrides: 0,
            price_basis: Some(DefaultBasis::Official),
            basis_family: Some("deepseek".into()),
            basis_family_name: Some("DeepSeek".into()),
            reference_from: Vec::new(),
            in_use: Some(1),
        }
    }

    #[test]
    fn search_debounce_supersedes_stale_generations_and_supports_immediate_commit() {
        let mut s = SearchDebounceState::default();
        assert_eq!(s.on_input("  "), None);
        let g1 = s.on_input("deep").expect("first input schedules debounce");
        let g2 = s
            .on_input("deepseek")
            .expect("second input supersedes first");
        assert!(g2 > g1);
        assert!(!s.commit_if_current(g1), "stale timer must not commit");
        assert_eq!(s.committed_query, "");
        assert!(s.commit_if_current(g2), "current timer commits");
        assert_eq!(s.committed_query, "deepseek");
        assert!(!s.commit_if_current(g2), "double commit is a no-op");

        let g3 = s.on_input("claude").expect("new input");
        assert!(s.commit_now(), "Enter commits immediately");
        assert_eq!(s.committed_query, "claude");
        assert!(
            !s.commit_if_current(g3),
            "in-flight timer invalidated by Enter"
        );
        assert!(s.clear());
        assert!(s.committed_query.is_empty());
        assert!(!s.clear());
    }

    #[test]
    fn unlisted_cache_filters_paginates_and_drops_removed_provider_filter() {
        let mut cache = UnlistedFilterCache::default();
        cache.set_items(vec![
            sample_unlisted("p_relay", "relay.acme.dev", "gemini-4-neon", false),
            sample_unlisted("p_relay", "relay.acme.dev", "deepseek-v4-exp", true),
            sample_unlisted("p_corp", "Company Gateway", "internal-coder-32b", false),
        ]);
        assert_eq!(cache.total_count(), 3);
        assert_eq!(cache.unpriced_count(), 2);
        assert_eq!(cache.priced_count(), 1);
        assert_eq!(cache.provider_facets().len(), 2);
        assert_eq!(cache.provider_facets()[0].provider_name, "Company Gateway");

        assert!(cache.set_provider(Some("p_relay".into())));
        assert_eq!(cache.filtered_len(), 2);
        assert!(cache.set_price_filter(UnlistedPriceFilter::Unpriced));
        assert_eq!(cache.filtered_len(), 1);
        assert!(cache.set_query("NEON"));
        let (page, clamped, total_pages) = cache.page_items(5, 50);
        assert_eq!((clamped, total_pages, page.len()), (0, 1, 1));
        assert_eq!(page[0].model_id, "gemini-4-neon");

        // Reload without p_relay drops stale provider filter automatically.
        cache.set_items(vec![sample_unlisted(
            "p_corp",
            "Company Gateway",
            "internal-neon",
            false,
        )]);
        assert_eq!(cache.provider_filter(), None);
        assert_eq!(cache.filtered_len(), 1);
    }

    #[test]
    fn pricing_and_custom_model_validation_enforces_bounds_and_preserves_hidden_rates() {
        // Custom pricing requires input + output and rejects negatives/NaN.
        let bad = PricingFormDraft {
            mode: PricingMode::Custom,
            currency: "usd".into(),
            input: "-1".into(),
            output: "2".into(),
            ..Default::default()
        };
        assert_eq!(
            parse_pricing_draft("p1", "m1", &bad),
            Err(ModelsValidationError::PriceOutOfRange(PriceField::Input))
        );

        let good = PricingFormDraft {
            mode: PricingMode::Custom,
            currency: " cny ".into(),
            input: "2".into(),
            output: "8".into(),
            cache_read: "0.5".into(),
            reasoning: "10".into(),
            ..Default::default()
        };
        let parsed = parse_pricing_draft("", "deepseek-v4-pro", &good).expect("valid pricing");
        assert_eq!(parsed.currency, "CNY");
        assert_eq!(parsed.reasoning_per_mtok, Some(10.0));

        // Fixed pricing requires per_call.
        let fixed_missing = PricingFormDraft {
            mode: PricingMode::Fixed,
            currency: "USD".into(),
            ..Default::default()
        };
        assert_eq!(
            parse_pricing_draft("p1", "m1", &fixed_missing),
            Err(ModelsValidationError::RequiredPrice(PriceField::PerCall))
        );

        // Editing an existing custom model in Fixed mode preserves hidden token rates.
        let existing = sample_catalog_row(PricingMode::Fixed);
        let edit_draft = CustomModelFormDraft {
            family: "user".into(),
            model_id: "acme-coder".into(),
            name: "Acme Coder".into(),
            kind: CatalogKind::Chat,
            context: "65536".into(),
            max_output: "8192".into(),
            reasoning: true,
            vision: false,
            tools: true,
            currency: "CNY".into(),
            input: "not-a-number-hidden".into(),
            ..Default::default()
        };
        let user_in = parse_custom_model_draft(&edit_draft, Some(&existing), PricingMode::Fixed)
            .expect("hidden rates preserved");
        assert_eq!(user_in.input_per_mtok, Some(2.0));
        assert_eq!(user_in.reasoning_per_mtok, Some(8.0));
        assert_eq!(user_in.context_tokens, Some(65_536));

        // New custom model in Custom mode requires input + output prices.
        let custom_missing_out = CustomModelFormDraft {
            family: "user".into(),
            model_id: "acme-coder-v2".into(),
            currency: "USD".into(),
            input: "1.5".into(),
            output: "".into(),
            ..Default::default()
        };
        assert_eq!(
            parse_custom_model_draft(&custom_missing_out, None, PricingMode::Custom),
            Err(ModelsValidationError::RequiredPrice(PriceField::Output))
        );

        // New custom model in Dynamic ("No price") mode ignores stale price inputs.
        let dynamic_with_stale = CustomModelFormDraft {
            family: "user".into(),
            model_id: "acme-coder-v2".into(),
            currency: "USD".into(),
            input: "not-a-number".into(),
            output: "99.0".into(),
            reasoning_price: "50.0".into(),
            ..Default::default()
        };
        let dynamic_out = parse_custom_model_draft(&dynamic_with_stale, None, PricingMode::Dynamic)
            .expect("dynamic ignores stale price inputs");
        assert_eq!(dynamic_out.input_per_mtok, None);
        assert_eq!(dynamic_out.output_per_mtok, None);
        assert_eq!(dynamic_out.reasoning_per_mtok, None);

        // Zero token limit rejected.
        assert_eq!(
            parse_opt_token_limit("0", TokenLimitField::Context),
            Err(ModelsValidationError::TokenLimitOutOfRange(
                TokenLimitField::Context
            ))
        );
    }

    #[test]
    fn route_scope_transitions_build_expected_queries_and_formatting_handles_relays() {
        let mut state = ModelsSettingsState::default();
        assert_eq!(state.scope, ModelsScope::InUse);
        assert_eq!(state.build_catalog_query().in_use, Some(true));

        assert!(state.set_scope(ModelsScope::Custom));
        assert_eq!(
            state.build_catalog_query().source,
            Some(CatalogSource::User)
        );
        assert!(!state.set_scope(ModelsScope::NeedsPricing));

        state.open_catalog_detail("deepseek/deepseek-v4-pro");
        assert_eq!(
            state.route,
            ModelsRoute::Detail(ModelDetailTarget::CatalogModel(
                "deepseek/deepseek-v4-pro".into()
            ))
        );

        assert_eq!(format_tokens_compact(Some(128_000)), "128K");
        assert_eq!(format_tokens_compact(Some(65_536)), "64K");
        assert_eq!(format_tokens_compact(Some(1_000_000)), "1M");
        assert_eq!(format_money(0.0005, "USD"), "$0.0005");
        assert_eq!(format_money(2.0, "CNY"), "¥2.00");

        let basis = PriceBasis {
            kind: PriceBasisKind::Official,
            family: Some("deepseek".into()),
            family_name: Some("DeepSeek".into()),
            reference_from: Vec::new(),
            fallback: false,
            relay: Some(Box::new(RelayPricing {
                multiplier: 0.5,
                currency: Some("CNY".into()),
            })),
        };
        assert!(format_effective_source(&basis, Language::En).contains("×0.5"));

        let summary =
            format_row_price_summary(&sample_catalog_row(PricingMode::Custom), Language::En);
        assert_eq!(summary.input, "¥2.00");
        assert_eq!(summary.output, "¥8.00");
        assert_eq!(summary.tone, PriceBadgeTone::Accent);
    }

    #[test]
    fn commit_unlisted_search_now_flushes_pending_input_and_resets_page() {
        let mut state = ModelsSettingsState::default();
        state.unlisted_cache.set_items(vec![
            sample_unlisted("p1", "OpenAI", "gpt-5", false),
            sample_unlisted("p1", "OpenAI", "claude-4", false),
        ]);
        state.unlisted_page = 2;

        // Simulate InputEvent::Change followed by InputEvent::PressEnter with identical raw text.
        assert!(state.unlisted_search.on_input("gpt").is_some());
        assert_eq!(state.unlisted_search.on_input("gpt"), None);
        assert!(state.commit_unlisted_search_now());
        assert_eq!(state.unlisted_search.committed_query, "gpt");
        assert_eq!(state.unlisted_cache.filtered_len(), 1);
        assert_eq!(state.unlisted_page, 0);
        assert!(!state.commit_unlisted_search_now());
    }
}
