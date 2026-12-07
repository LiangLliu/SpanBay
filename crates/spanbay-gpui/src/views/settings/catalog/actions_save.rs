//! Data loading, debounced search, navigation, and persistence actions for `CatalogSettingsView`.

use gpui_kit::{Context, Window};
use spanbay_desktop::core::app::{
    llm_model_alias_delete_impl, llm_model_alias_save_impl, llm_model_catalog_user_delete_impl,
    llm_model_catalog_user_save_impl, llm_model_catalog_user_save_with_pricing_impl,
    llm_model_pricing_delete_impl, llm_model_pricing_save_impl,
};
use spanbay_desktop::core::model::model_catalog::{
    CatalogKind, DEFAULT_CURRENCY, ModelAlias, ModelCatalogRow, ModelPricing, PricingMode,
    UserModelInput,
};
use spanbay_desktop::state::models_settings::{
    CustomModelFormDraft, ModelsValidationError, PricingFormDraft, format_opt_price_input,
    parse_custom_model_draft, parse_pricing_draft,
};

use crate::bridge::{spawn_async_into, spawn_blocking_into};
use crate::ui::Tone;

use super::CatalogSettingsView;
use super::actions::{custom_draft_from_row, price_inputs, pricing_draft_from_row, set_input};

impl CatalogSettingsView {
    fn flash_val_err(&mut self, err: &ModelsValidationError, cx: &mut Context<Self>) {
        let msg = err.message(crate::ui::active_language(cx));
        self.set_flash(Tone::Danger, msg, cx);
    }

    pub fn save_default_pricing(&mut self, cx: &mut Context<Self>) {
        let Some(row) = self.detail.as_ref().and_then(|d| d.row.clone()) else {
            return;
        };
        if row.source == spanbay_desktop::core::model::model_catalog::CatalogSource::User {
            self.save_user_rates(cx);
            return;
        }
        let draft = self.current_pricing_draft(cx);
        let pricing = match parse_pricing_draft("", &row.model_id, &draft) {
            Ok(p) => p,
            Err(err) => return self.flash_val_err(&err, cx),
        };
        self.saving_detail = true;
        cx.notify();
        let task = spawn_blocking_into(
            cx,
            move |state| llm_model_pricing_save_impl(state, pricing),
            move |this, res, cx| {
                this.saving_detail = false;
                match res {
                    Ok(_) => {
                        let label = this
                            .detail
                            .as_ref()
                            .and_then(|d| d.row.as_ref())
                            .map(|r| r.name.clone())
                            .unwrap_or_default();
                        this.set_flash(
                            Tone::Success,
                            crate::ui::tr(cx)
                                .settings()
                                .drawer_save_saved_pricing_for(label),
                            cx,
                        );
                        this.reload_all(cx);
                    }
                    Err(err) => this.set_flash(Tone::Danger, err.message().to_owned(), cx),
                }
            },
        );
        self._tasks.push(task);
    }

    fn save_user_rates(&mut self, cx: &mut Context<Self>) {
        let Some(row) = self.detail.as_ref().and_then(|d| d.row.clone()) else {
            return;
        };
        let draft = self.collect_custom_draft(Some(&row), cx);
        let input = match parse_custom_model_draft(&draft, Some(&row), self.pricing_draft.mode) {
            Ok(v) => v,
            Err(err) => return self.flash_val_err(&err, cx),
        };
        let fixed_pricing = match (self.pricing_draft.mode == PricingMode::Fixed)
            .then(|| parse_pricing_draft("", &row.model_id, &self.current_pricing_draft(cx)))
            .transpose()
        {
            Ok(v) => v,
            Err(err) => return self.flash_val_err(&err, cx),
        };
        self.saving_detail = true;
        let task = spawn_blocking_into(
            cx,
            move |state| llm_model_catalog_user_save_with_pricing_impl(state, input, fixed_pricing),
            move |this, res, cx| {
                this.saving_detail = false;
                match res {
                    Ok(saved) => {
                        this.pricing_draft = pricing_draft_from_row(&saved);
                        this.custom_draft = custom_draft_from_row(&saved);
                        this.pending_hydrate_inputs = true;
                        this.set_flash(
                            Tone::Success,
                            crate::ui::tr(cx).settings().catalog_specs_saved(),
                            cx,
                        );
                        this.load_detail(saved.model_key.clone(), cx);
                        this.load_page(cx);
                    }
                    Err(err) => this.set_flash(Tone::Danger, err.message().to_owned(), cx),
                }
            },
        );
        self._tasks.push(task);
    }

    pub fn restore_default_pricing(&mut self, cx: &mut Context<Self>) {
        let Some(row) = self.detail.as_ref().and_then(|d| d.row.clone()) else {
            return;
        };
        self.saving_detail = true;
        let task = spawn_blocking_into(
            cx,
            move |state| llm_model_pricing_delete_impl(state, "", &row.model_id),
            move |this, res, cx| {
                this.saving_detail = false;
                match res {
                    Ok(_) => {
                        this.pricing_draft = PricingFormDraft {
                            mode: PricingMode::Dynamic,
                            currency: this.pricing_draft.currency.clone(),
                            ..PricingFormDraft::default()
                        };
                        this.pending_hydrate_inputs = true;
                        this.set_flash(
                            Tone::Success,
                            crate::ui::tr(cx)
                                .settings()
                                .drawer_save_reset_pricing_to_default(),
                            cx,
                        );
                        this.reload_all(cx);
                    }
                    Err(err) => this.set_flash(Tone::Danger, err.message().to_owned(), cx),
                }
            },
        );
        self._tasks.push(task);
    }

    fn collect_custom_draft(
        &self,
        existing_row: Option<&ModelCatalogRow>,
        cx: &Context<Self>,
    ) -> CustomModelFormDraft {
        let (family, model_id) = match existing_row {
            Some(row) => (row.family.clone(), row.model_id.clone()),
            None => (
                self.inp_family.read(cx).value().trim().to_owned(),
                self.inp_model_id.read(cx).value().trim().to_owned(),
            ),
        };
        CustomModelFormDraft {
            family,
            model_id,
            name: self.inp_name.read(cx).value().trim().to_owned(),
            kind: self.custom_draft.kind,
            context: self.inp_context.read(cx).value().trim().to_owned(),
            max_output: self.inp_max_output.read(cx).value().trim().to_owned(),
            reasoning: self.custom_draft.reasoning,
            vision: self.custom_draft.vision,
            tools: self.custom_draft.tools,
            currency: self.pricing_draft.currency.clone(),
            input: self.inp_price_in.read(cx).value().to_string(),
            output: self.inp_price_out.read(cx).value().to_string(),
            cache_read: self.inp_price_cr.read(cx).value().to_string(),
            cache_write: self.inp_price_cw.read(cx).value().to_string(),
            reasoning_price: self.inp_price_reasoning.read(cx).value().to_string(),
        }
    }

    fn current_pricing_draft(&self, cx: &Context<Self>) -> PricingFormDraft {
        match self.pricing_draft.mode {
            PricingMode::Dynamic => PricingFormDraft {
                mode: PricingMode::Dynamic,
                currency: self.pricing_draft.currency.clone(),
                catalog_family: self.pricing_draft.catalog_family.clone(),
                ..PricingFormDraft::default()
            },
            PricingMode::Fixed => PricingFormDraft {
                mode: PricingMode::Fixed,
                currency: self.pricing_draft.currency.clone(),
                per_call: self.inp_price_per_call.read(cx).value().to_string(),
                ..PricingFormDraft::default()
            },
            PricingMode::Custom => PricingFormDraft {
                mode: PricingMode::Custom,
                currency: self.pricing_draft.currency.clone(),
                input: self.inp_price_in.read(cx).value().to_string(),
                output: self.inp_price_out.read(cx).value().to_string(),
                cache_read: self.inp_price_cr.read(cx).value().to_string(),
                cache_write: self.inp_price_cw.read(cx).value().to_string(),
                reasoning: self.inp_price_reasoning.read(cx).value().to_string(),
                ..PricingFormDraft::default()
            },
        }
    }

    pub fn save_custom_specs(&mut self, cx: &mut Context<Self>) {
        let Some(row) = self.detail.as_ref().and_then(|d| d.row.clone()) else {
            return;
        };
        let mut draft = self.collect_custom_draft(Some(&row), cx);
        if !row.currency.trim().is_empty() {
            draft.currency = row.currency.clone();
        }
        // Card 1 edits specs/capabilities only; pass `PricingMode::Fixed` with `Some(&row)` so
        // existing token rates on the catalog row are preserved untouched.
        let input = match parse_custom_model_draft(&draft, Some(&row), PricingMode::Fixed) {
            Ok(v) => v,
            Err(err) => return self.flash_val_err(&err, cx),
        };
        self.saving_detail = true;
        let task = spawn_blocking_into(
            cx,
            move |state| llm_model_catalog_user_save_impl(state, input),
            move |this, res, cx| {
                this.saving_detail = false;
                match res {
                    Ok(row) => {
                        this.custom_draft = custom_draft_from_row(&row);
                        this.pending_hydrate_inputs = true;
                        this.set_flash(
                            Tone::Success,
                            crate::ui::tr(cx).settings().catalog_specs_saved(),
                            cx,
                        );
                        this.load_detail(row.model_key.clone(), cx);
                        this.load_page(cx);
                    }
                    Err(err) => this.set_flash(Tone::Danger, err.message().to_owned(), cx),
                }
            },
        );
        self._tasks.push(task);
    }

    pub fn save_new_custom(&mut self, cx: &mut Context<Self>) {
        let draft = self.collect_custom_draft(None, cx);
        let input: UserModelInput =
            match parse_custom_model_draft(&draft, None, self.pricing_draft.mode) {
                Ok(v) => v,
                Err(err) => return self.flash_val_err(&err, cx),
            };
        let pricing = match (self.pricing_draft.mode == PricingMode::Fixed)
            .then(|| parse_pricing_draft("", &input.model_id, &self.current_pricing_draft(cx)))
            .transpose()
        {
            Ok(v) => v,
            Err(err) => return self.flash_val_err(&err, cx),
        };
        let task = spawn_blocking_into(
            cx,
            move |state| llm_model_catalog_user_save_with_pricing_impl(state, input, pricing),
            move |this, res, cx| match res {
                Ok(row) => {
                    let label = if row.name.is_empty() {
                        row.model_id.clone()
                    } else {
                        row.name.clone()
                    };
                    this.set_flash(
                        Tone::Success,
                        crate::ui::tr(cx)
                            .settings()
                            .drawer_save_added_custom_model(label),
                        cx,
                    );
                    this.pricing_draft = pricing_draft_from_row(&row);
                    this.custom_draft = custom_draft_from_row(&row);
                    this.pending_hydrate_inputs = true;
                    this.state.open_catalog_detail(row.model_key.clone());
                    this.detail = None;
                    this.load_detail(row.model_key.clone(), cx);
                    this.load_page(cx);
                }
                Err(err) => this.set_flash(Tone::Danger, err.message().to_owned(), cx),
            },
        );
        self._tasks.push(task);
    }

    pub fn delete_user_model(&mut self, cx: &mut Context<Self>) {
        let Some(row) = self.detail.as_ref().and_then(|d| d.row.clone()) else {
            return;
        };
        self.confirm_delete_user_model = false;
        let task = spawn_blocking_into(
            cx,
            move |state| llm_model_catalog_user_delete_impl(state, &row.family, &row.model_id),
            move |this, res, cx| match res {
                Ok(_) => {
                    this.set_flash(
                        Tone::Success,
                        crate::ui::tr(cx)
                            .settings()
                            .drawer_save_deleted_custom_model(),
                        cx,
                    );
                    this.back_to_list(cx);
                }
                Err(err) => this.set_flash(Tone::Danger, err.message().to_owned(), cx),
            },
        );
        self._tasks.push(task);
    }

    pub fn open_provider_override_editor(
        &mut self,
        provider_id: String,
        model_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let existing = self
            .detail
            .as_ref()
            .and_then(|d| {
                d.providers
                    .iter()
                    .find(|p| p.provider_id == provider_id && p.model_id == model_id)
            })
            .and_then(|p| p.pricing.clone());
        let global = self.detail.as_ref().and_then(|d| d.global.clone());
        let seed = existing
            .or(global)
            .unwrap_or_else(|| ModelPricing::dynamic(&provider_id, &model_id));
        self.provider_override_draft = PricingFormDraft {
            mode: if seed.mode == PricingMode::Fixed {
                PricingMode::Fixed
            } else {
                PricingMode::Custom
            },
            currency: seed.currency.clone(),
            catalog_family: None,
            input: format_opt_price_input(seed.input_per_mtok),
            output: format_opt_price_input(seed.output_per_mtok),
            cache_read: format_opt_price_input(seed.cache_read_per_mtok),
            cache_write: format_opt_price_input(seed.cache_write_per_mtok),
            reasoning: format_opt_price_input(seed.reasoning_per_mtok),
            per_call: format_opt_price_input(seed.per_call),
        };
        let vals = price_inputs(&self.provider_override_draft);
        for (ent, val) in [
            (&self.inp_ov_in, &vals[0]),
            (&self.inp_ov_out, &vals[1]),
            (&self.inp_ov_cr, &vals[2]),
            (&self.inp_ov_cw, &vals[3]),
            (&self.inp_ov_reasoning, &vals[4]),
            (&self.inp_ov_per_call, &vals[5]),
        ] {
            set_input(ent, val.clone(), window, cx);
        }
        self.editing_provider_override = Some((provider_id, model_id));
        cx.notify();
    }

    pub fn save_provider_override(
        &mut self,
        provider_id: String,
        model_id: String,
        provider_name: String,
        cx: &mut Context<Self>,
    ) {
        let draft = PricingFormDraft {
            input: self.inp_ov_in.read(cx).value().to_string(),
            output: self.inp_ov_out.read(cx).value().to_string(),
            cache_read: self.inp_ov_cr.read(cx).value().to_string(),
            cache_write: self.inp_ov_cw.read(cx).value().to_string(),
            reasoning: self.inp_ov_reasoning.read(cx).value().to_string(),
            per_call: self.inp_ov_per_call.read(cx).value().to_string(),
            ..self.provider_override_draft.clone()
        };
        let pricing = match parse_pricing_draft(&provider_id, &model_id, &draft) {
            Ok(p) => p,
            Err(err) => {
                let msg = err.message(crate::ui::active_language(cx));
                self.set_flash(Tone::Danger, msg, cx);
                return;
            }
        };
        self.saving_detail = true;
        let task = spawn_blocking_into(
            cx,
            move |state| llm_model_pricing_save_impl(state, pricing),
            move |this, res, cx| {
                this.saving_detail = false;
                match res {
                    Ok(_) => {
                        this.editing_provider_override = None;
                        this.set_flash(
                            Tone::Success,
                            crate::ui::tr(cx)
                                .settings()
                                .drawer_save_saved_override_for(provider_name),
                            cx,
                        );
                        this.reload_all(cx);
                    }
                    Err(err) => this.set_flash(Tone::Danger, err.message().to_owned(), cx),
                }
            },
        );
        self._tasks.push(task);
    }

    pub fn reset_provider_override(
        &mut self,
        provider_id: String,
        model_id: String,
        cx: &mut Context<Self>,
    ) {
        let task = spawn_blocking_into(
            cx,
            move |state| llm_model_pricing_delete_impl(state, &provider_id, &model_id),
            move |this, res, cx| match res {
                Ok(_) => this.reload_all(cx),
                Err(err) => this.set_flash(Tone::Danger, err.message().to_owned(), cx),
            },
        );
        self._tasks.push(task);
    }

    pub fn unlink_provider_alias(
        &mut self,
        provider_id: String,
        model_id: String,
        cx: &mut Context<Self>,
    ) {
        let task = spawn_async_into(
            cx,
            move |state| async move { llm_model_alias_delete_impl(&state, provider_id, model_id).await },
            move |this, res, cx| match res {
                Ok(_) => {
                    let msg = this
                        .detail
                        .as_ref()
                        .and_then(|d| d.row.as_ref())
                        .map(|r| {
                            crate::ui::tr(cx)
                                .settings()
                                .drawer_unlinked_alias(r.model_id.clone())
                        })
                        .unwrap_or_default();
                    this.set_flash(Tone::Success, msg, cx);
                    this.reload_all(cx);
                }
                Err(err) => this.set_flash(Tone::Danger, err.message().to_owned(), cx),
            },
        );
        self._tasks.push(task);
    }

    pub fn apply_unlisted_mapping(&mut self, cx: &mut Context<Self>) {
        let draft = self.unlisted_mapping_draft.clone();
        if let Err(err) = draft.validate() {
            let msg = err.message(crate::ui::active_language(cx));
            self.set_flash(Tone::Danger, msg, cx);
            return;
        }
        let previous = self
            .state
            .unlisted_cache
            .find(&draft.provider_id, &draft.model_id)
            .and_then(|u| u.pricing.clone());
        let clear = draft.clear_manual_price;
        let alias = ModelAlias {
            provider_id: draft.provider_id.clone(),
            model_id: draft.model_id.clone(),
            model_key: draft.target_model_key.trim().to_owned(),
            updated_at_ms: 0,
        };
        let label = draft.model_id.clone();
        let task = spawn_async_into(
            cx,
            move |state| async move {
                llm_model_alias_save_impl(&state, alias).await?;
                if !clear && let Some(pricing) = previous {
                    llm_model_pricing_save_impl(&state, pricing)?;
                }
                Ok::<(), spanbay_desktop::core::error::AppError>(())
            },
            move |this, res, cx| match res {
                Ok(()) => {
                    this.set_flash(
                        Tone::Success,
                        crate::ui::tr(cx)
                            .settings()
                            .drawer_save_saved_match_pricing_for(label),
                        cx,
                    );
                    this.back_to_list(cx);
                }
                Err(err) => this.set_flash(Tone::Danger, err.message().to_owned(), cx),
            },
        );
        self._tasks.push(task);
    }

    pub fn save_unlisted_direct_price(&mut self, cx: &mut Context<Self>) {
        let pid = self.unlisted_mapping_draft.provider_id.clone();
        let mid = self.unlisted_mapping_draft.model_id.clone();
        let draft = self.current_pricing_draft(cx);
        let pricing = match parse_pricing_draft(&pid, &mid, &draft) {
            Ok(p) => p,
            Err(err) => {
                let msg = err.message(crate::ui::active_language(cx));
                self.set_flash(Tone::Danger, msg, cx);
                return;
            }
        };
        let label = mid.clone();
        let task = spawn_blocking_into(
            cx,
            move |state| llm_model_pricing_save_impl(state, pricing),
            move |this, res, cx| match res {
                Ok(_) => {
                    this.set_flash(
                        Tone::Success,
                        crate::ui::tr(cx)
                            .settings()
                            .drawer_save_saved_pricing_for(label),
                        cx,
                    );
                    this.back_to_list(cx);
                }
                Err(err) => this.set_flash(Tone::Danger, err.message().to_owned(), cx),
            },
        );
        self._tasks.push(task);
    }

    pub fn promote_unlisted_to_custom(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pid = self.unlisted_mapping_draft.provider_id.clone();
        let mid = self.unlisted_mapping_draft.model_id.clone();
        self.state.open_new_custom();
        self.pricing_draft = PricingFormDraft {
            mode: PricingMode::Dynamic,
            currency: DEFAULT_CURRENCY.into(),
            ..PricingFormDraft::default()
        };
        self.custom_draft = CustomModelFormDraft {
            family: pid.clone(),
            model_id: mid.clone(),
            name: mid.clone(),
            kind: CatalogKind::Chat,
            tools: true,
            currency: DEFAULT_CURRENCY.into(),
            ..CustomModelFormDraft::default()
        };
        set_input(&self.inp_family, pid, window, cx);
        set_input(&self.inp_model_id, mid.clone(), window, cx);
        set_input(&self.inp_name, mid, window, cx);
        for ent in [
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
}
