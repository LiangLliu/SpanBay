//! Model management actions for `ProvidersView`:
//! refresh, drift apply/ack, single/bulk enable toggle with Undo, manual add, and delete.

use gpui_kit::{Context, Window};
use spanbay_desktop::core::app::{
    llm_model_delete, llm_model_list, llm_model_save, llm_models_drift_ack, llm_models_drift_apply,
    llm_models_refresh, llm_models_set_enabled, llm_models_undo, llm_provider_discover_models,
};
use spanbay_desktop::core::llm::records::{ModelSource, ProviderModel};

use crate::ui::Tone;

use super::ProvidersView;

impl ProvidersView {
    pub fn refresh_provider_models(
        &mut self,
        pid: String,
        key_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.models_gen = self.models_gen.wrapping_add(1);
        let generation = self.models_gen;
        let expected_pid = pid.clone();
        if self.selection == super::LeftSelection::Provider(pid.clone()) {
            self.refreshing_models = true;
        }
        cx.notify();
        let rt = crate::bridge::runtime(cx);
        self.pending_tasks.spawn_async(
            cx,
            move |state| async move {
                let pid_for_check = pid.clone();
                let is_empty = rt
                    .run_state(move |s| {
                        llm_model_list(s, Some(&pid_for_check)).map(|m| m.is_empty())
                    })
                    .await
                    .unwrap_or(Ok(false))?;
                if is_empty {
                    let added =
                        llm_provider_discover_models(&state, &pid, key_id.as_deref(), None).await?;
                    Ok::<_, spanbay_desktop::core::error::AppError>((added, 0usize))
                } else {
                    let drift = llm_models_refresh(&state, &pid, key_id.as_deref(), None).await?;
                    Ok((drift.added.len(), drift.removed.len()))
                }
            },
            move |this, res, cx| {
                if this.models_gen != generation {
                    return;
                }
                this.refreshing_models = false;
                if this.selection != super::LeftSelection::Provider(expected_pid) {
                    cx.notify();
                    return;
                }
                match res {
                    Ok((added, removed)) => {
                        this.status_msg = None;
                        crate::ui::push_toast(
                            spanbay_desktop::state::ToastKind::Success,
                            crate::ui::tr(cx)
                                .providers()
                                .prov_actions_models_models_refreshed_added_removed(added, removed),
                            cx,
                        );
                        this.reload_all(cx);
                    }
                    Err(err) => this.status_msg = Some((Tone::Danger, err.message().to_owned())),
                }
                cx.notify();
            },
        );
    }

    pub fn apply_model_drift(&mut self, pid: String, cx: &mut Context<Self>) {
        self.pending_tasks.spawn_blocking(
            cx,
            move |state| llm_models_drift_apply(state, &pid, None),
            move |this, res, cx| {
                match res {
                    Ok(rep) => {
                        crate::ui::push_toast(
                            spanbay_desktop::state::ToastKind::Success,
                            crate::ui::tr(cx)
                                .providers()
                                .prov_actions_models_added_new_model_s(rep.added.len()),
                            cx,
                        );
                        this.reload_all(cx);
                    }
                    Err(err) => this.status_msg = Some((Tone::Danger, err.message().to_owned())),
                }
                cx.notify();
            },
        );
    }

    pub fn ack_model_drift(&mut self, pid: String, cx: &mut Context<Self>) {
        self.pending_tasks.spawn_blocking(
            cx,
            move |state| llm_models_drift_ack(state, &pid),
            move |this, res, cx| {
                match res {
                    Ok(()) => {
                        this.status_msg = Some((
                            Tone::Neutral,
                            crate::ui::tr(cx)
                                .providers()
                                .prov_actions_models_drift_dismissed()
                                .into(),
                        ));
                        this.reload_all(cx);
                    }
                    Err(err) => this.status_msg = Some((Tone::Danger, err.message().to_owned())),
                }
                cx.notify();
            },
        );
    }

    pub fn toggle_single_model(
        &mut self,
        pid: String,
        mid: String,
        enabled: bool,
        cx: &mut Context<Self>,
    ) {
        let changes = vec![(mid.clone(), enabled)];
        let expected_pid = pid.clone();
        self.pending_tasks.spawn_blocking(
            cx,
            move |state| llm_models_set_enabled(state, &pid, &changes),
            move |this, res, cx| {
                let same_provider = this.selection == super::LeftSelection::Provider(expected_pid);
                match res {
                    Ok(rep) => {
                        if same_provider {
                            this.last_bulk_undo = Some((
                                rep.id,
                                if enabled {
                                    crate::ui::tr(cx).providers().prov_act_enabled_model(&mid)
                                } else {
                                    crate::ui::tr(cx).providers().prov_act_disabled_model(&mid)
                                },
                            ));
                        }
                        this.reload_all(cx);
                    }
                    Err(err) => {
                        if same_provider {
                            this.status_msg = Some((Tone::Danger, err.message().to_owned()));
                        }
                    }
                }
                cx.notify();
            },
        );
    }

    pub fn bulk_toggle_selected_models(
        &mut self,
        pid: String,
        enabled: bool,
        cx: &mut Context<Self>,
    ) {
        let changes: Vec<(String, bool)> = self
            .selected_models
            .iter()
            .cloned()
            .map(|m| (m, enabled))
            .collect();
        let n = changes.len();
        let expected_pid = pid.clone();
        self.selected_models.clear();
        self.pending_tasks.spawn_blocking(
            cx,
            move |state| llm_models_set_enabled(state, &pid, &changes),
            move |this, res, cx| {
                let same_provider = this.selection == super::LeftSelection::Provider(expected_pid);
                match res {
                    Ok(rep) => {
                        if same_provider {
                            this.last_bulk_undo = Some((
                                rep.id,
                                if enabled {
                                    crate::ui::tr(cx).providers().prov_act_enabled_n_models(n)
                                } else {
                                    crate::ui::tr(cx).providers().prov_act_disabled_n_models(n)
                                },
                            ));
                        }
                        this.reload_all(cx);
                    }
                    Err(err) => {
                        if same_provider {
                            this.status_msg = Some((Tone::Danger, err.message().to_owned()));
                        }
                    }
                }
                cx.notify();
            },
        );
    }

    pub fn undo_bulk_models(&mut self, op_id: String, cx: &mut Context<Self>) {
        self.last_bulk_undo = None;
        self.pending_tasks.spawn_blocking(
            cx,
            move |state| llm_models_undo(state, &op_id),
            move |this, res, cx| {
                match res {
                    Ok(u) => {
                        crate::ui::push_toast(
                            spanbay_desktop::state::ToastKind::Success,
                            crate::ui::tr(cx)
                                .providers()
                                .prov_actions_models_undone_restored(u.restored.len()),
                            cx,
                        );
                        this.reload_all(cx);
                    }
                    Err(err) => this.status_msg = Some((Tone::Danger, err.message().to_owned())),
                }
                cx.notify();
            },
        );
    }

    pub fn add_manual_model(&mut self, pid: String, window: &mut Window, cx: &mut Context<Self>) {
        let mid = self.new_model_id_input.read(cx).value().trim().to_owned();
        if mid.is_empty() {
            return;
        }
        let ctx_raw = self.new_model_ctx_input.read(cx).value().trim().to_owned();
        let context = ctx_raw.parse::<u64>().ok().filter(|v| *v > 0);
        self.new_model_id_input
            .update(cx, |i, cx| i.set_value("", window, cx));
        self.new_model_ctx_input
            .update(cx, |i, cx| i.set_value("", window, cx));

        let model = ProviderModel {
            provider_id: pid,
            model_id: mid.clone(),
            source: ModelSource::Manual,
            context,
            enabled: true,
            ..ProviderModel::default()
        };
        self.pending_tasks.spawn_blocking(
            cx,
            move |state| llm_model_save(state, model),
            move |this, res, cx| {
                match res {
                    Ok(()) => {
                        this.adding_model_open = false;
                        crate::ui::push_toast(
                            spanbay_desktop::state::ToastKind::Success,
                            crate::ui::tr(cx)
                                .providers()
                                .prov_actions_models_added_model(mid),
                            cx,
                        );
                        this.reload_all(cx);
                    }
                    Err(err) => this.status_msg = Some((Tone::Danger, err.message().to_owned())),
                }
                cx.notify();
            },
        );
    }

    pub fn delete_single_model(&mut self, pid: String, mid: String, cx: &mut Context<Self>) {
        self.pending_tasks.spawn_blocking(
            cx,
            move |state| llm_model_delete(state, &pid, &mid),
            move |this, res, cx| {
                match res {
                    Ok(()) => {
                        this.status_msg = Some((
                            Tone::Neutral,
                            crate::ui::tr(cx)
                                .providers()
                                .prov_actions_models_model_deleted()
                                .into(),
                        ));
                        this.reload_all(cx);
                    }
                    Err(err) => this.status_msg = Some((Tone::Danger, err.message().to_owned())),
                }
                cx.notify();
            },
        );
    }
}
