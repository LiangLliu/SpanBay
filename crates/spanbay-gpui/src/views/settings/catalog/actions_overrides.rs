//! Provider-specific price overrides, alias unlinking, and unlisted model promotion/mapping
//! for `CatalogSettingsView`.
//!
//! Split out of `actions_save.rs` to keep every view file well within the 600 non-test line budget.

use gpui_kit::{Context, Window};
use spanbay_desktop::core::app::{
    llm_model_alias_delete_impl, llm_model_alias_save_impl, llm_model_pricing_delete_impl,
    llm_model_pricing_save_impl,
};
use spanbay_desktop::core::model::model_catalog::{
    CatalogKind, DEFAULT_CURRENCY, ModelAlias, ModelPricing, PricingMode,
};
use spanbay_desktop::state::models_settings::{
    CustomModelFormDraft, PricingFormDraft, format_opt_price_input, parse_pricing_draft,
};

use crate::ui::Tone;

use super::CatalogSettingsView;
use super::actions::{price_inputs, set_input};

impl CatalogSettingsView {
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
        if self.saving_detail {
            return;
        }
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
        cx.notify();
        self.pending_tasks.spawn_blocking(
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
    }

    pub fn reset_provider_override(
        &mut self,
        provider_id: String,
        model_id: String,
        cx: &mut Context<Self>,
    ) {
        if self.saving_detail {
            return;
        }
        self.saving_detail = true;
        cx.notify();
        self.pending_tasks.spawn_blocking(
            cx,
            move |state| llm_model_pricing_delete_impl(state, &provider_id, &model_id),
            move |this, res, cx| {
                this.saving_detail = false;
                match res {
                    Ok(_) => this.reload_all(cx),
                    Err(err) => this.set_flash(Tone::Danger, err.message().to_owned(), cx),
                }
            },
        );
    }

    pub fn unlink_provider_alias(
        &mut self,
        provider_id: String,
        model_id: String,
        cx: &mut Context<Self>,
    ) {
        if self.saving_detail {
            return;
        }
        self.saving_detail = true;
        cx.notify();
        self.pending_tasks.spawn_async(
            cx,
            move |state| async move { llm_model_alias_delete_impl(&state, provider_id, model_id).await },
            move |this, res, cx| {
                this.saving_detail = false;
                match res {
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
                }
            },
        );
    }

    pub fn apply_unlisted_mapping(&mut self, cx: &mut Context<Self>) {
        if self.saving_detail {
            return;
        }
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
        self.saving_detail = true;
        cx.notify();
        self.pending_tasks.spawn_async(
            cx,
            move |state| async move {
                llm_model_alias_save_impl(&state, alias).await?;
                if !clear && let Some(pricing) = previous {
                    llm_model_pricing_save_impl(&state, pricing)?;
                }
                Ok::<(), spanbay_desktop::core::error::AppError>(())
            },
            move |this, res, cx| {
                this.saving_detail = false;
                match res {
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
                }
            },
        );
    }

    pub fn save_unlisted_direct_price(&mut self, cx: &mut Context<Self>) {
        if self.saving_detail {
            return;
        }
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
        self.saving_detail = true;
        cx.notify();
        self.pending_tasks.spawn_blocking(
            cx,
            move |state| llm_model_pricing_save_impl(state, pricing),
            move |this, res, cx| {
                this.saving_detail = false;
                match res {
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
                }
            },
        );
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
