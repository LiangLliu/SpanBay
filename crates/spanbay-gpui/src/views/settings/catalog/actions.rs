//! Data loading, debounced search, navigation, and persistence actions for `CatalogSettingsView`.

use std::time::Duration;

use gpui_kit::{Context, Entity, WeakEntity, Window};
use spanbay_desktop::core::model::model_catalog::{
    CatalogKind, ModelCatalogQuery, ModelCatalogRow, PricingMode,
};
use spanbay_desktop::core::{
    app::{
        llm_model_catalog_list, llm_model_catalog_status, llm_model_price_detail,
        llm_model_unlisted,
    },
    llm::price_book::UnlistedModel,
};
use spanbay_desktop::state::models_settings::{
    CustomModelFormDraft, ModelDetailTarget, ModelsRoute, ModelsScope, PricingFormDraft,
    UnlistedMappingDraft, format_opt_price_input,
};

use crate::bridge::{spawn_async_into, spawn_blocking_into};
use crate::ui::InputState;

use super::{CatalogSettingsView, CatalogTab, UnlistedDirectTab};

pub(super) fn set_input(
    ent: &Entity<InputState>,
    value: String,
    window: &mut Window,
    cx: &mut Context<CatalogSettingsView>,
) {
    ent.update(cx, |s, cx| s.set_value(value, window, cx));
}

pub(super) fn price_inputs(draft: &PricingFormDraft) -> [String; 6] {
    [
        draft.input.clone(),
        draft.output.clone(),
        draft.cache_read.clone(),
        draft.cache_write.clone(),
        draft.reasoning.clone(),
        draft.per_call.clone(),
    ]
}

pub(super) fn pricing_draft_from_row(row: &ModelCatalogRow) -> PricingFormDraft {
    if row.source == spanbay_desktop::core::model::model_catalog::CatalogSource::User {
        let p = &row.pricing;
        return PricingFormDraft {
            mode: if p.mode == PricingMode::Fixed {
                PricingMode::Fixed
            } else {
                PricingMode::Custom
            },
            currency: if row.currency.is_empty() {
                p.currency.clone()
            } else {
                row.currency.clone()
            },
            catalog_family: None,
            input: format_opt_price_input(row.input_per_mtok),
            output: format_opt_price_input(row.output_per_mtok),
            cache_read: format_opt_price_input(row.cache_read_per_mtok),
            cache_write: format_opt_price_input(row.cache_write_per_mtok),
            reasoning: format_opt_price_input(row.reasoning_per_mtok),
            per_call: format_opt_price_input(p.per_call),
        };
    }
    let p = &row.pricing;
    PricingFormDraft {
        mode: p.mode,
        currency: p.currency.clone(),
        catalog_family: p
            .catalog_family
            .clone()
            .or_else(|| row.basis_family.clone()),
        input: format_opt_price_input(p.input_per_mtok),
        output: format_opt_price_input(p.output_per_mtok),
        cache_read: format_opt_price_input(p.cache_read_per_mtok),
        cache_write: format_opt_price_input(p.cache_write_per_mtok),
        reasoning: format_opt_price_input(p.reasoning_per_mtok),
        per_call: format_opt_price_input(p.per_call),
    }
}

pub(super) fn custom_draft_from_row(row: &ModelCatalogRow) -> CustomModelFormDraft {
    CustomModelFormDraft {
        family: row.family.clone(),
        model_id: row.model_id.clone(),
        name: row.name.clone(),
        kind: row.kind,
        context: row
            .context_tokens
            .map(|v| v.to_string())
            .unwrap_or_default(),
        max_output: row
            .max_output_tokens
            .map(|v| v.to_string())
            .unwrap_or_default(),
        reasoning: row.reasoning,
        vision: row.vision,
        tools: row.tools,
        currency: if row.currency.is_empty() {
            row.pricing.currency.clone()
        } else {
            row.currency.clone()
        },
        input: format_opt_price_input(row.input_per_mtok),
        output: format_opt_price_input(row.output_per_mtok),
        cache_read: format_opt_price_input(row.cache_read_per_mtok),
        cache_write: format_opt_price_input(row.cache_write_per_mtok),
        reasoning_price: format_opt_price_input(row.reasoning_per_mtok),
    }
}

pub(super) fn hydrate_price_inputs(
    view: &CatalogSettingsView,
    draft: &PricingFormDraft,
    window: &mut Window,
    cx: &mut Context<CatalogSettingsView>,
) {
    let vals = price_inputs(draft);
    for (ent, val) in [
        (&view.inp_price_in, &vals[0]),
        (&view.inp_price_out, &vals[1]),
        (&view.inp_price_cr, &vals[2]),
        (&view.inp_price_cw, &vals[3]),
        (&view.inp_price_reasoning, &vals[4]),
        (&view.inp_price_per_call, &vals[5]),
    ] {
        set_input(ent, val.clone(), window, cx);
    }
}

impl CatalogSettingsView {
    pub fn hydrate_detail_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let p_draft = self.pricing_draft.clone();
        let c_draft = self.custom_draft.clone();
        hydrate_price_inputs(self, &p_draft, window, cx);
        set_input(&self.inp_family, c_draft.family, window, cx);
        set_input(&self.inp_model_id, c_draft.model_id, window, cx);
        set_input(&self.inp_name, c_draft.name, window, cx);
        set_input(&self.inp_context, c_draft.context, window, cx);
        set_input(&self.inp_max_output, c_draft.max_output, window, cx);
    }

    fn is_bare_in_use_query(&self) -> bool {
        self.state.scope == ModelsScope::InUse
            && self.state.page_index == 0
            && self.state.catalog_search.committed_query.is_empty()
            && self.state.publisher.is_none()
            && self.state.kind.is_none()
            && self.state.pricing_filter.is_none()
            && !self.state.distributor_entries
    }

    pub fn reload_all(&mut self, cx: &mut Context<Self>) {
        self.reload_seq = self.reload_seq.wrapping_add(1);
        self.load_status(cx);
        if !self.is_bare_in_use_query() {
            self.load_in_use_count(cx);
        }
        self.load_unlisted(cx);
        self.load_page(cx);
        self.reload_detail_if_sub(cx);
    }

    pub fn load_status(&mut self, cx: &mut Context<Self>) {
        let seq = self.reload_seq;
        let task = spawn_blocking_into(
            cx,
            |state| llm_model_catalog_status(state).ok(),
            move |this, status, cx| {
                if seq == this.reload_seq {
                    if let Some(st) = &status {
                        if this.sync_error.as_ref().is_some_and(|e| e.is_conflict) {
                            let prev_attempt =
                                this.status.as_ref().and_then(|prev| prev.last_attempt_ms);
                            if this.status.is_some() && st.last_attempt_ms != prev_attempt {
                                this.sync_error = None;
                            }
                        } else if !this.syncing
                            && (st.last_error.is_some()
                                || st.last_error_kind.is_some()
                                || st.last_success_ms.is_some())
                        {
                            this.sync_error = None;
                        }
                    }
                    this.status = status;
                    cx.notify();
                }
            },
        );
        self.status_task = Some(task);
    }

    pub fn load_in_use_count(&mut self, cx: &mut Context<Self>) {
        let seq = self.reload_seq;
        let query = ModelCatalogQuery {
            in_use: Some(true),
            limit: Some(1),
            ..ModelCatalogQuery::default()
        };
        let task = spawn_async_into(
            cx,
            move |state| async move { llm_model_catalog_list(&state, query).await.ok() },
            move |this, page, cx| {
                if seq == this.reload_seq
                    && let Some(page) = page
                {
                    this.in_use_total = Some(page.total);
                    cx.notify();
                }
            },
        );
        self.in_use_count_task = Some(task);
    }

    pub fn load_unlisted(&mut self, cx: &mut Context<Self>) {
        let seq = self.reload_seq;
        let task = spawn_async_into(
            cx,
            |state| async move { llm_model_unlisted(&state).await.ok() },
            move |this, unlisted, cx| {
                if seq == this.reload_seq
                    && let Some(items) = unlisted
                {
                    this.state.unlisted_cache.set_items(items);
                    cx.notify();
                }
            },
        );
        self.unlisted_task = Some(task);
    }

    pub fn load_page(&mut self, cx: &mut Context<Self>) {
        if self.state.scope == ModelsScope::NeedsPricing {
            self.load_unlisted(cx);
            return;
        }
        self.page_seq = self.page_seq.wrapping_add(1);
        let seq = self.page_seq;
        let query = self.state.build_catalog_query();
        let bare = query.search.is_none()
            && query.publisher.is_none()
            && query.kind.is_none()
            && query.mode.is_none()
            && query.in_use == Some(true);
        self.loading_page = true;
        cx.notify();
        let task = spawn_async_into(
            cx,
            move |state| async move { llm_model_catalog_list(&state, query).await.ok() },
            move |this, page, cx| {
                if seq != this.page_seq {
                    return;
                }
                this.loading_page = false;
                if let Some(page) = page {
                    if bare && this.state.page_index == 0 {
                        this.in_use_total = Some(page.total);
                    }
                    this.page = Some(page);
                }
                cx.notify();
            },
        );
        self.page_task = Some(task);
    }

    fn detail_key(&self) -> Option<String> {
        match &self.state.route {
            ModelsRoute::Detail(ModelDetailTarget::CatalogModel(key)) => Some(key.clone()),
            ModelsRoute::Detail(ModelDetailTarget::UnlistedProviderModel { .. })
            | ModelsRoute::List
            | ModelsRoute::NewCustomModel => self.detail.as_ref().map(|d| d.model_key.clone()),
        }
    }

    fn reload_detail_if_sub(&mut self, cx: &mut Context<Self>) {
        if self.state.route == ModelsRoute::List {
            return;
        }
        if let Some(key) = self.detail_key() {
            self.load_detail(key, cx);
        }
    }

    pub fn load_detail(&mut self, key: String, cx: &mut Context<Self>) {
        self.detail_seq = self.detail_seq.wrapping_add(1);
        let seq = self.detail_seq;
        self.loading_detail = true;
        cx.notify();
        let task = spawn_async_into(
            cx,
            move |state| async move { llm_model_price_detail(&state, key).await.ok() },
            move |this, detail, cx| {
                if seq != this.detail_seq {
                    return;
                }
                this.loading_detail = false;
                if let Some(detail) = detail {
                    this.detail = Some(detail);
                }
                cx.notify();
            },
        );
        self.detail_task = Some(task);
    }

    pub fn apply_target(
        &mut self,
        tab: CatalogTab,
        query: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.configure_target(tab, query, window, cx);
        self.reload_all(cx);
    }

    pub fn configure_target(
        &mut self,
        tab: CatalogTab,
        query: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.state.open_list();
        self.state.set_scope(tab.to_scope());
        self.state.page_index = 0;
        self.state.unlisted_page = 0;
        let q = query.unwrap_or_default();
        self.state.catalog_search.raw_query = q.trim().to_owned();
        self.state.catalog_search.commit_now();
        self.state.unlisted_search.raw_query = q.trim().to_owned();
        self.state.unlisted_search.commit_now();
        self.state
            .unlisted_cache
            .set_query(&self.state.unlisted_search.committed_query);
        set_input(&self.search_input, q.clone(), window, cx);
        set_input(&self.unlisted_search_input, q, window, cx);
    }

    pub fn select_scope(
        &mut self,
        scope: ModelsScope,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.state.set_scope(scope) {
            return;
        }
        if scope == ModelsScope::NeedsPricing {
            self.state
                .unlisted_cache
                .set_query(&self.state.unlisted_search.committed_query);
            self.load_unlisted(cx);
        } else {
            self.load_page(cx);
        }
        cx.notify();
    }

    pub fn clear_all_filters(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.state.clear_active_filters() {
            return;
        }
        set_input(&self.search_input, String::new(), window, cx);
        set_input(&self.unlisted_search_input, String::new(), window, cx);
        self.state
            .unlisted_cache
            .set_query(&self.state.unlisted_search.committed_query);
        if self.state.scope == ModelsScope::NeedsPricing {
            self.load_unlisted(cx);
        } else {
            self.load_page(cx);
        }
        cx.notify();
    }

    pub fn on_catalog_search_edited(&mut self, immediate: bool, cx: &mut Context<Self>) {
        let raw = self.search_input.read(cx).value().to_string();
        if immediate {
            let _ = self.state.catalog_search.on_input(&raw);
            self.catalog_debounce_task = None;
            if self.state.catalog_search.commit_now() || self.state.page_index != 0 {
                self.state.page_index = 0;
                self.load_page(cx);
            }
            return;
        }
        let Some(generation) = self.state.catalog_search.on_input(&raw) else {
            return;
        };
        self.catalog_debounce_task = Some(cx.spawn(async move |this: WeakEntity<Self>, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(150))
                .await;
            let _ = this.update(cx, |view, cx| {
                if view.state.catalog_search.commit_if_current(generation) {
                    view.state.page_index = 0;
                    view.load_page(cx);
                }
            });
        }));
    }

    pub fn on_unlisted_search_edited(&mut self, immediate: bool, cx: &mut Context<Self>) {
        let raw = self.unlisted_search_input.read(cx).value().to_string();
        if immediate {
            let _ = self.state.unlisted_search.on_input(&raw);
            self.unlisted_debounce_task = None;
            if self.state.commit_unlisted_search_now() {
                cx.notify();
            }
            return;
        }
        let Some(generation) = self.state.unlisted_search.on_input(&raw) else {
            return;
        };
        self.unlisted_debounce_task = Some(cx.spawn(async move |this: WeakEntity<Self>, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(150))
                .await;
            let _ = this.update(cx, |view, cx| {
                if view.state.commit_unlisted_search(generation) {
                    cx.notify();
                }
            });
        }));
    }

    pub fn open_catalog_model_detail(
        &mut self,
        row: &ModelCatalogRow,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.state.open_catalog_detail(row.model_key.clone());
        self.confirm_delete_user_model = false;
        self.editing_provider_override = None;
        self.detail = None;
        self.pricing_draft = pricing_draft_from_row(row);
        self.custom_draft = custom_draft_from_row(row);
        self.pending_hydrate_inputs = false;
        self.hydrate_detail_inputs(window, cx);
        self.load_detail(row.model_key.clone(), cx);
        cx.notify();
    }

    pub fn open_unlisted_model_detail(
        &mut self,
        item: &UnlistedModel,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.state
            .open_unlisted_detail(item.provider_id.clone(), item.model_id.clone());
        self.unlisted_mapping_draft =
            UnlistedMappingDraft::new(item.provider_id.clone(), item.model_id.clone());
        self.unlisted_direct_tab = UnlistedDirectTab::ProviderPrice;
        self.pricing_draft = item.pricing.as_ref().map_or_else(
            || PricingFormDraft {
                mode: PricingMode::Custom,
                currency: "USD".into(),
                input: String::new(),
                output: String::new(),
                ..PricingFormDraft::default()
            },
            |p| PricingFormDraft {
                mode: if p.mode == PricingMode::Fixed {
                    PricingMode::Fixed
                } else {
                    PricingMode::Custom
                },
                currency: p.currency.clone(),
                catalog_family: None,
                input: format_opt_price_input(p.input_per_mtok),
                output: format_opt_price_input(p.output_per_mtok),
                cache_read: format_opt_price_input(p.cache_read_per_mtok),
                cache_write: format_opt_price_input(p.cache_write_per_mtok),
                reasoning: format_opt_price_input(p.reasoning_per_mtok),
                per_call: format_opt_price_input(p.per_call),
            },
        );
        hydrate_price_inputs(self, &self.pricing_draft.clone(), window, cx);
        set_input(&self.alias_search_input, String::new(), window, cx);
        self.alias_candidates.clear();
        cx.notify();
    }

    pub fn open_new_custom(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.state.open_new_custom();
        self.custom_draft = CustomModelFormDraft {
            kind: CatalogKind::Chat,
            tools: true,
            currency: "USD".into(),
            ..CustomModelFormDraft::default()
        };
        self.pricing_draft = PricingFormDraft {
            mode: PricingMode::Dynamic,
            currency: "USD".into(),
            ..PricingFormDraft::default()
        };
        for ent in [
            &self.inp_family,
            &self.inp_model_id,
            &self.inp_name,
            &self.inp_context,
            &self.inp_max_output,
            &self.inp_price_in,
            &self.inp_price_out,
            &self.inp_price_cr,
            &self.inp_price_cw,
            &self.inp_price_reasoning,
            &self.inp_price_per_call,
        ] {
            set_input(ent, String::new(), window, cx);
        }
        cx.notify();
    }

    pub fn back_to_list(&mut self, cx: &mut Context<Self>) {
        self.state.open_list();
        self.detail = None;
        self.confirm_delete_user_model = false;
        self.editing_provider_override = None;
        self.reload_all(cx);
    }

    pub fn search_alias_candidates(&mut self, cx: &mut Context<Self>) {
        let q = self.alias_search_input.read(cx).value().trim().to_owned();
        self.alias_seq = self.alias_seq.wrapping_add(1);
        let seq = self.alias_seq;
        if q.chars().count() < 2 {
            self.alias_candidates.clear();
            cx.notify();
            return;
        }
        let query = ModelCatalogQuery {
            search: Some(q),
            limit: Some(20),
            ..ModelCatalogQuery::default()
        };
        let task = spawn_async_into(
            cx,
            move |state| async move { llm_model_catalog_list(&state, query).await.ok() },
            move |this, page, cx| {
                if seq == this.alias_seq
                    && let Some(page) = page
                {
                    this.alias_candidates = page.rows;
                    cx.notify();
                }
            },
        );
        self.alias_task = Some(task);
    }

    pub fn select_distributor_offer(&mut self, family: String, cx: &mut Context<Self>) {
        self.pricing_draft.mode = PricingMode::Dynamic;
        self.pricing_draft.catalog_family = Some(family);
        self.save_default_pricing(cx);
    }
}
