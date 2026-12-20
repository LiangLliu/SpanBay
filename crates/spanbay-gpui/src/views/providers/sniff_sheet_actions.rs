//! Async actions for `SniffProviderSheet`: preset selection, live streaming sniff,
//! cancellation, quick preset creation, unverified creation, save/apply re-sniff, and duplicate key add.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};

use gpui_kit::{Context, Focusable as _, Window};

use spanbay_desktop::core::app::{
    ExtraInput, ProviderFromPresetInput, SniffSelection, UnverifiedExtras,
    llm_provider_add_key_from_sniff, llm_provider_apply_resniff, llm_provider_create_from_preset,
    llm_provider_create_from_sniff, llm_provider_create_unverified, llm_provider_discover_models,
    llm_provider_duplicate_check, llm_provider_sniff, llm_url_normalize,
};
use spanbay_desktop::core::llm::providers::Provider;
use spanbay_desktop::core::llm::sniff::{SniffEvent, SniffInput};
use spanbay_desktop::core::llm::wire::{AuthStyle, Protocol};
use spanbay_desktop::state::ToastKind;
use spanbay_desktop::streams::ChannelSink;

use super::sniff_sheet::{LiveRow, SniffProviderSheet};
use crate::bridge::{runtime, subscribe_stream_into};
use crate::ui::Tone;

static SNIFF_TOKEN_SEQ: AtomicU64 = AtomicU64::new(0);

impl SniffProviderSheet {
    pub(crate) fn pick_preset(
        &mut self,
        preset_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let prev_preset_name = self
            .selected_preset_id
            .as_deref()
            .and_then(|pid| self.presets.iter().find(|p| p.id == pid))
            .map(|p| p.name.clone());
        if let Some(pr) = self.presets.iter().find(|p| p.id == preset_id).cloned() {
            self.selected_preset_id = Some(pr.id);
            if let Some(reg) = pr.regions.first() {
                self.selected_region_id = Some(reg.id.clone());
                self.url_input
                    .update(cx, |i, cx| i.set_value(reg.base_url.clone(), window, cx));
                self.normalized = llm_url_normalize(&reg.base_url).ok();
            }
            let cur_name = self.name_input.read(cx).value().trim().to_owned();
            if cur_name.is_empty() || prev_preset_name.as_deref() == Some(cur_name.as_str()) {
                self.name_input
                    .update(cx, |i, cx| i.set_value(pr.name, window, cx));
            }
            self.flash = None;
            cx.notify();
        }
    }

    pub(crate) fn start_sniff(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.scanning || self.saving || self.discovering_models {
            return;
        }
        let name = self.name_input.read(cx).value().trim().to_owned();
        if name.is_empty() && self.resniff_provider_id.is_none() {
            self.flash = Some((
                Tone::Warning,
                crate::ui::tr(cx).providers().prov_sniff_need_name().into(),
            ));
            self.name_input
                .update(cx, |s, cx| s.focus_handle(cx).focus(window, cx));
            cx.notify();
            return;
        }
        let base_url = self.url_input.read(cx).value().trim().to_owned();
        if base_url.is_empty() && self.resniff_provider_id.is_none() {
            self.flash = Some((
                Tone::Warning,
                crate::ui::tr(cx)
                    .providers()
                    .prov_sniff_need_url_or_preset()
                    .into(),
            ));
            self.url_input
                .update(cx, |s, cx| s.focus_handle(cx).focus(window, cx));
            cx.notify();
            return;
        }
        let key_raw = self.key_input.read(cx).value().trim().to_owned();
        let models_url = self.adv_models_url.read(cx).value().trim().to_owned();
        let proxy_url = self.adv_proxy_url.read(cx).value().trim().to_owned();

        let mut input = SniffInput::new(base_url);
        input.api_key = (!key_raw.is_empty()).then_some(key_raw.clone());
        input.preset_id.clone_from(&self.selected_preset_id);
        input.region_id.clone_from(&self.selected_region_id);
        input.provider_id.clone_from(&self.resniff_provider_id);
        input.models_url = (!models_url.is_empty()).then_some(models_url);
        input.proxy_url = (!proxy_url.is_empty()).then_some(proxy_url);
        input.extended = self.extended_scan;
        input.allow_billable_probe = self.allow_billable;
        input.confirm_private = true;
        input.confirm_key_send = true;

        let seq = SNIFF_TOKEN_SEQ.fetch_add(1, Ordering::Relaxed);
        let token = format!("sniff-{}-{seq}", spanbay_desktop::core::time::now_ms());
        let expected_token = token.clone();
        self.step = 2;
        self.scanning = true;
        self.cancel_token = Some(token.clone());
        self.live_rows.clear();
        self.report = None;
        self.duplicate = None;
        self.flash = None;
        cx.notify();

        let (sink, rx) = ChannelSink::<SniffEvent>::pair();
        self._stream_task = Some(subscribe_stream_into(cx, rx, 16, |this, batch, cx| {
            for ev in batch {
                match ev {
                    SniffEvent::Planned { rows } => {
                        this.live_rows = rows
                            .into_iter()
                            .map(|r| LiveRow {
                                id: r.id,
                                label: format!("{} {} ({})", r.method, r.path, r.label),
                                status: None,
                                latency_ms: None,
                                note: String::new(),
                                done: false,
                            })
                            .collect();
                    }
                    SniffEvent::RequestFinished {
                        id,
                        status,
                        latency_ms,
                        note,
                    } => {
                        if let Some(row) = this.live_rows.iter_mut().find(|r| r.id == id) {
                            row.status = status;
                            row.latency_ms = Some(latency_ms);
                            row.note = note;
                            row.done = true;
                        }
                    }
                    _ => {}
                }
            }
            cx.notify();
        }));

        let _ = window;
        let api_key_for_dup = (!key_raw.is_empty()).then_some(key_raw);
        let is_resniff = self.resniff_provider_id.is_some();
        self.pending_tasks.spawn_async(
            cx,
            move |state| async move {
                let res = llm_provider_sniff(&state, input, Some(token), &sink).await;
                let dup = match (&res, is_resniff) {
                    (Ok(rep), false) => llm_provider_duplicate_check(
                        &state,
                        &rep.report_id,
                        api_key_for_dup.as_deref(),
                    )
                    .ok(),
                    _ => None,
                };
                (res, dup)
            },
            move |this, (res, dup), cx| {
                if this.cancel_token.as_deref() != Some(expected_token.as_str()) {
                    return;
                }
                this.scanning = false;
                this.cancel_token = None;
                this._stream_task = None;
                match res {
                    Ok(rep) => {
                        this.checked_protocols = rep
                            .endpoints
                            .iter()
                            .filter(|e| e.route.is_supported())
                            .map(|e| e.protocol)
                            .collect();
                        this.primary_protocol = rep
                            .endpoints
                            .iter()
                            .find(|e| e.is_default && e.route.is_supported())
                            .or_else(|| rep.endpoints.iter().find(|e| e.route.is_supported()))
                            .map(|e| e.protocol);
                        this.checked_models = rep
                            .models
                            .iter()
                            .filter(|m| m.default_enabled)
                            .map(|m| m.id.clone())
                            .collect();
                        this.duplicate = dup;
                        this.report = Some(rep);
                    }
                    Err(err) => {
                        this.flash = Some((Tone::Danger, err.message().to_owned()));
                    }
                }
                cx.notify();
            },
        );
    }

    pub(super) fn cancel_sniff(&mut self, cx: &mut Context<Self>) {
        if let Some(flag) = self.discover_cancelled.take() {
            flag.store(true, Ordering::SeqCst);
        }
        if let Some(tok) = self.cancel_token.take() {
            runtime(cx).state().cancellations.cancel(&tok);
        }
        self._stream_task = None;
        self.scanning = false;
        self.discovering_models = false;
    }

    pub(super) fn close_for_dismiss(&mut self, cx: &mut Context<Self>) -> Option<Option<Provider>> {
        if self.saving {
            return None;
        }
        self.closed = true;
        self.cancel_sniff(cx);
        Some(self.created_preset_provider.take())
    }

    pub(super) fn close_modal(&mut self, cx: &mut Context<Self>) {
        if let Some(saved) = self.close_for_dismiss(cx) {
            self.parent
                .update(cx, |p, cx| p.finalize_sniff_close(saved, cx));
        }
    }

    pub(crate) fn create_preset_direct(&mut self, cx: &mut Context<Self>) {
        if self.saving || self.discovering_models {
            return;
        }
        let Some(preset_id) = self.selected_preset_id.clone() else {
            return;
        };
        let raw_name = self.name_input.read(cx).value().trim().to_owned();
        if raw_name.is_empty() {
            self.flash = Some((
                Tone::Warning,
                crate::ui::tr(cx).providers().prov_sniff_need_name().into(),
            ));
            cx.notify();
            return;
        }
        let raw_key = self.key_input.read(cx).value().trim().to_owned();
        let has_secret = !raw_key.is_empty();
        let input = ProviderFromPresetInput {
            preset_id,
            region_id: self.selected_region_id.clone(),
            placeholders: BTreeMap::new(),
            name: Some(raw_name),
            secret: has_secret.then_some(raw_key),
        };
        self.saving = true;
        self.flash = None;
        cx.notify();
        let parent = self.parent.clone();
        self.pending_tasks.spawn_blocking(
            cx,
            move |state| llm_provider_create_from_preset(state, input),
            move |this, res, cx| {
                this.saving = false;
                if this.closed {
                    return;
                }
                let saved = match res {
                    Ok(saved) => saved,
                    Err(err) => {
                        this.flash = Some((Tone::Danger, err.message().to_owned()));
                        cx.notify();
                        return;
                    }
                };
                if saved.models_endpoint.is_none() || (!has_secret && saved.auth != AuthStyle::None)
                {
                    let tr_p = crate::ui::tr(cx).providers();
                    let msg = if saved.models_endpoint.is_none() {
                        tr_p.prov_sniff_sheet_actions_added_from_preset_no_endpoint(&saved.name)
                    } else {
                        tr_p.prov_sniff_sheet_actions_added_from_preset_need_key(&saved.name)
                    };
                    crate::ui::push_toast(ToastKind::Info, msg, cx);
                    parent.update(cx, |p, cx| {
                        p.selection = super::LeftSelection::Provider(saved.id);
                        p.sniff_modal = None;
                        p.status_msg = None;
                        p.reload_all(cx);
                        cx.notify();
                    });
                    return;
                }
                let seq = SNIFF_TOKEN_SEQ.fetch_add(1, Ordering::Relaxed);
                let token = format!("preset-discover-{seq}");
                let expected_token = token.clone();
                let saved_id = saved.id.clone();
                let pre_cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
                this.discover_cancelled = Some(std::sync::Arc::clone(&pre_cancel));
                this.discovering_models = true;
                this.cancel_token = Some(token.clone());
                this.created_preset_provider = Some(saved);
                cx.notify();
                let parent_b = parent.clone();
                this.pending_tasks.spawn_async(
                    cx,
                    move |state| async move {
                        if pre_cancel.load(Ordering::SeqCst) {
                            return Err(spanbay_desktop::core::error::AppError::cancelled());
                        }
                        llm_provider_discover_models(&state, &saved_id, None, Some(token)).await
                    },
                    move |this, res, cx| {
                        this.discover_cancelled = None;
                        if this.cancel_token.as_deref() == Some(expected_token.as_str()) {
                            this.cancel_token = None;
                        }
                        this.discovering_models = false;
                        if this.closed {
                            return;
                        }
                        let Some(saved) = this.created_preset_provider.take() else {
                            return;
                        };
                        let tr_p = crate::ui::tr(cx).providers();
                        let (kind, msg) = match res {
                            Ok(count) if count > 0 => (
                                ToastKind::Success,
                                tr_p.prov_sniff_sheet_actions_added_from_preset_with_models(
                                    &saved.name,
                                    count,
                                ),
                            ),
                            Ok(_) => (
                                ToastKind::Warning,
                                tr_p.prov_sniff_sheet_actions_added_from_preset_no_models(
                                    &saved.name,
                                ),
                            ),
                            Err(err) if err.is_cancelled() => (
                                ToastKind::Warning,
                                tr_p.prov_sniff_sheet_actions_added_from_preset_no_models(
                                    &saved.name,
                                ),
                            ),
                            Err(err) => (
                                ToastKind::Warning,
                                tr_p.prov_sniff_sheet_actions_added_from_preset_fetch_failed(
                                    &saved.name,
                                    err.message(),
                                ),
                            ),
                        };
                        crate::ui::push_toast(kind, msg, cx);
                        parent_b.update(cx, |p, cx| {
                            p.selection = super::LeftSelection::Provider(saved.id);
                            p.sniff_modal = None;
                            p.status_msg = None;
                            p.reload_all(cx);
                            cx.notify();
                        });
                    },
                );
            },
        );
    }

    pub(crate) fn create_unverified(&mut self, cx: &mut Context<Self>) {
        if self.saving || self.discovering_models {
            return;
        }
        let name_raw = self.name_input.read(cx).value().trim().to_owned();
        if name_raw.is_empty() {
            self.flash = Some((
                Tone::Warning,
                crate::ui::tr(cx).providers().prov_sniff_need_name().into(),
            ));
            cx.notify();
            return;
        }
        let url = self.url_input.read(cx).value().trim().to_owned();
        if url.is_empty() {
            self.flash = Some((
                Tone::Warning,
                crate::ui::tr(cx)
                    .providers()
                    .prov_sniff_need_url_or_preset()
                    .into(),
            ));
            cx.notify();
            return;
        }
        let key_raw = self.key_input.read(cx).value().trim().to_owned();
        let preset_id = self.selected_preset_id.clone();
        self.saving = true;
        cx.notify();
        let parent = self.parent.clone();
        self.pending_tasks.spawn_blocking(
            cx,
            move |state| {
                llm_provider_create_unverified(
                    state,
                    &url,
                    Some(Protocol::OpenaiChat),
                    Some(name_raw.as_str()),
                    UnverifiedExtras {
                        preset_id: preset_id.as_deref(),
                        api_key: (!key_raw.is_empty()).then_some(key_raw),
                    },
                )
            },
            move |this, res, cx| {
                this.saving = false;
                if this.closed {
                    return;
                }
                match res {
                    Ok(saved) => {
                        crate::ui::push_toast(
                            spanbay_desktop::state::ToastKind::Success,
                            crate::ui::tr(cx)
                                .providers()
                                .prov_sniff_sheet_actions_added_unverified_provider(&saved.name),
                            cx,
                        );
                        parent.update(cx, |p, cx| {
                            p.selection = super::LeftSelection::Provider(saved.id);
                            p.sniff_modal = None;
                            p.reload_all(cx);
                        });
                    }
                    Err(err) => this.flash = Some((Tone::Danger, err.message().to_owned())),
                }
                cx.notify();
            },
        );
    }

    pub(crate) fn save_from_sniff(&mut self, allow_duplicate: bool, cx: &mut Context<Self>) {
        if self.saving || self.discovering_models {
            return;
        }
        let Some(rep) = &self.report else {
            return;
        };
        let report_id = rep.report_id.clone();
        let name = self.name_input.read(cx).value().trim().to_owned();
        if name.is_empty() {
            self.flash = Some((
                Tone::Warning,
                crate::ui::tr(cx).providers().prov_sniff_need_name().into(),
            ));
            cx.notify();
            return;
        }
        let manual_models: Vec<String> = self
            .manual_models_input
            .read(cx)
            .value()
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(str::to_owned)
            .collect();
        let selection = SniffSelection {
            name,
            primary_protocol: self.primary_protocol,
            protocols: self.checked_protocols.iter().copied().collect(),
            enabled_models: self.checked_models.iter().cloned().collect(),
            manual_models,
            key_name: None,
        };
        let key_raw = self.key_input.read(cx).value().trim().to_owned();
        let api_key = (!key_raw.is_empty()).then_some(key_raw);
        let proxy_raw = self.adv_proxy_url.read(cx).value().trim().to_owned();
        let extra = ExtraInput {
            headers: Vec::new(),
            user_agent: None,
            proxy_url: (!proxy_raw.is_empty()).then_some(proxy_raw),
        };
        let resniff_id = self.resniff_provider_id.clone();
        let is_resniff = resniff_id.is_some();

        self.saving = true;
        self.flash = None;
        cx.notify();

        let parent = self.parent.clone();
        self.pending_tasks.spawn_blocking(
            cx,
            move |state| match resniff_id {
                Some(pid) => llm_provider_apply_resniff(state, &report_id, &pid, selection),
                None => llm_provider_create_from_sniff(
                    state,
                    &report_id,
                    selection,
                    api_key,
                    extra,
                    allow_duplicate,
                ),
            },
            move |this, res, cx| {
                this.saving = false;
                if this.closed {
                    return;
                }
                match res {
                    Ok(saved) => {
                        let msg = if is_resniff {
                            crate::ui::tr(cx)
                                .providers()
                                .prov_sniff_sheet_actions_saved_provider(&saved.name)
                        } else {
                            crate::ui::tr(cx)
                                .providers()
                                .prov_sniff_sheet_actions_added_provider(&saved.name)
                        };
                        crate::ui::push_toast(spanbay_desktop::state::ToastKind::Success, msg, cx);
                        parent.update(cx, |p, cx| {
                            p.selection = super::LeftSelection::Provider(saved.id);
                            p.sniff_modal = None;
                            p.reload_all(cx);
                        });
                    }
                    Err(err) => this.flash = Some((Tone::Danger, err.message().to_owned())),
                }
                cx.notify();
            },
        );
    }

    pub(super) fn add_key_to_existing(&mut self, existing_id: String, cx: &mut Context<Self>) {
        if self.saving || self.discovering_models {
            return;
        }
        let key_raw = self.key_input.read(cx).value().trim().to_owned();
        if key_raw.is_empty() {
            return;
        }
        self.saving = true;
        cx.notify();
        let parent = self.parent.clone();
        self.pending_tasks.spawn_blocking(
            cx,
            move |state| llm_provider_add_key_from_sniff(state, &existing_id, &key_raw, None),
            move |this, res, cx| {
                this.saving = false;
                if this.closed {
                    return;
                }
                match res {
                    Ok(k) => {
                        crate::ui::push_toast(
                            spanbay_desktop::state::ToastKind::Success,
                            crate::ui::tr(cx)
                                .providers()
                                .prov_sniff_sheet_actions_added_key_to_existing_provider(k.name),
                            cx,
                        );
                        parent.update(cx, |p, cx| {
                            p.selection = super::LeftSelection::Provider(k.provider_id);
                            p.sniff_modal = None;
                            p.reload_all(cx);
                        });
                    }
                    Err(err) => this.flash = Some((Tone::Danger, err.message().to_owned())),
                }
                cx.notify();
            },
        );
    }
}
