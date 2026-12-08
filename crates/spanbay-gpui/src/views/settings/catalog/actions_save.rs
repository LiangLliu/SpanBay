//! Data loading, debounced search, navigation, and persistence actions for `CatalogSettingsView`.

use gpui_kit::Context;
use spanbay_desktop::core::app::{
    llm_model_catalog_user_delete_impl, llm_model_catalog_user_save_impl,
    llm_model_catalog_user_save_with_pricing_impl, llm_model_pricing_delete_impl,
    llm_model_pricing_save_impl,
};
use spanbay_desktop::core::model::model_catalog::{ModelCatalogRow, PricingMode, UserModelInput};
use spanbay_desktop::state::models_settings::{
    CustomModelFormDraft, ModelsValidationError, PricingFormDraft, parse_custom_model_draft,
    parse_pricing_draft,
};

use crate::ui::Tone;

use super::CatalogSettingsView;
use super::actions::{custom_draft_from_row, pricing_draft_from_row};

impl CatalogSettingsView {
    fn flash_val_err(&mut self, err: &ModelsValidationError, cx: &mut Context<Self>) {
        let msg = err.message(crate::ui::active_language(cx));
        self.set_flash(Tone::Danger, msg, cx);
    }

    pub fn save_default_pricing(&mut self, cx: &mut Context<Self>) {
        if self.saving_detail {
            return;
        }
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
        self.pending_tasks.spawn_blocking(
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
    }

    fn save_user_rates(&mut self, cx: &mut Context<Self>) {
        if self.saving_detail {
            return;
        }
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
        cx.notify();
        self.pending_tasks.spawn_blocking(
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
    }

    pub fn restore_default_pricing(&mut self, cx: &mut Context<Self>) {
        if self.saving_detail {
            return;
        }
        let Some(row) = self.detail.as_ref().and_then(|d| d.row.clone()) else {
            return;
        };
        self.saving_detail = true;
        cx.notify();
        self.pending_tasks.spawn_blocking(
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

    pub(super) fn current_pricing_draft(&self, cx: &Context<Self>) -> PricingFormDraft {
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
        if self.saving_detail {
            return;
        }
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
        cx.notify();
        self.pending_tasks.spawn_blocking(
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
    }

    pub fn save_new_custom(&mut self, cx: &mut Context<Self>) {
        if self.saving_detail {
            return;
        }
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
        self.saving_detail = true;
        cx.notify();
        self.pending_tasks.spawn_blocking(
            cx,
            move |state| llm_model_catalog_user_save_with_pricing_impl(state, input, pricing),
            move |this, res, cx| {
                this.saving_detail = false;
                match res {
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
                }
            },
        );
    }

    pub fn delete_user_model(&mut self, cx: &mut Context<Self>) {
        if self.saving_detail {
            return;
        }
        let Some(row) = self.detail.as_ref().and_then(|d| d.row.clone()) else {
            return;
        };
        self.confirm_delete_user_model = false;
        self.saving_detail = true;
        cx.notify();
        self.pending_tasks.spawn_blocking(
            cx,
            move |state| llm_model_catalog_user_delete_impl(state, &row.family, &row.model_id),
            move |this, res, cx| {
                this.saving_detail = false;
                match res {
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
                }
            },
        );
    }
}
