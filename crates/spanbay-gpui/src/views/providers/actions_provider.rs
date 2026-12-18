//! Provider-scoped actions for `ProvidersView`:
//! Provider toggle/review/key-policy, API Keys CRUD/reveal/cooldown, Balance, and Circuits.
//! Model refresh/drift/bulk toggle/undo/add/delete live in `actions_models.rs`.

use gpui_kit::{Context, Window};
use spanbay_desktop::core::app::{
    SaveProviderKeyInput, llm_health_reset, llm_key_clear_cooldown, llm_key_delete, llm_key_reveal,
    llm_key_save_guarded, llm_provider_balance, llm_provider_mark_reviewed, llm_provider_save,
    settings_update,
};
use spanbay_desktop::core::llm::providers::KeyStrategy;
use spanbay_desktop::core::llm::records::ProviderKey;
use spanbay_desktop::core::model::settings::SettingsSection as CoreSection;

use crate::ui::Tone;

use super::ProvidersView;

impl ProvidersView {
    pub fn set_balance_refresh_min(&mut self, mins: u16, cx: &mut Context<Self>) {
        self.balance_refresh_min = mins;
        let patch = serde_json::json!({ "providers": { "balance_refresh_min": mins } });
        self.pending_tasks.spawn_blocking(
            cx,
            move |state| settings_update(state, CoreSection::Ai, &patch),
            |this, res, cx| {
                match res {
                    Ok(saved) => {
                        this.balance_refresh_min = saved.ai.providers.balance_refresh_min;
                        crate::ui::push_toast(
                            spanbay_desktop::state::ToastKind::Success,
                            crate::ui::tr(cx)
                                .providers()
                                .prov_detail_side_bal_auto_saved(),
                            cx,
                        );
                    }
                    Err(err) => {
                        this.status_msg = Some((Tone::Danger, err.message().to_owned()));
                    }
                }
                cx.notify();
            },
        );
        cx.notify();
    }

    pub fn toggle_provider_enabled(&mut self, pid: String, enabled: bool, cx: &mut Context<Self>) {
        let Some(mut prov) = self
            .providers
            .iter()
            .find(|p| p.provider.id == pid)
            .map(|p| p.provider.clone())
        else {
            return;
        };
        prov.enabled = enabled;
        self.pending_tasks.spawn_blocking(
            cx,
            move |state| llm_provider_save(state, prov),
            move |this, res, cx| {
                match res {
                    Ok(_) => {
                        crate::ui::push_toast(
                            spanbay_desktop::state::ToastKind::Success,
                            crate::ui::tr(cx)
                                .providers()
                                .prov_actions_provider_provider_updated(),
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

    pub fn update_provider_key_policy(
        &mut self,
        pid: String,
        strategy: Option<KeyStrategy>,
        cooldown: Option<bool>,
        cx: &mut Context<Self>,
    ) {
        let Some(mut prov) = self
            .providers
            .iter()
            .find(|p| p.provider.id == pid)
            .map(|p| p.provider.clone())
        else {
            return;
        };
        if let Some(s) = strategy {
            prov.key_strategy = Some(s);
        }
        if let Some(c) = cooldown {
            prov.key_cooldown = Some(c);
        }
        self.pending_tasks.spawn_blocking(
            cx,
            move |state| llm_provider_save(state, prov),
            move |this, res, cx| match res {
                Ok(_) => this.reload_all(cx),
                Err(err) => {
                    this.status_msg = Some((
                        Tone::Danger,
                        crate::ui::tr(cx)
                            .providers()
                            .prov_act_save_failed(err.message()),
                    ));
                    cx.notify();
                }
            },
        );
    }

    pub fn mark_provider_reviewed(&mut self, pid: String, cx: &mut Context<Self>) {
        self.pending_tasks.spawn_blocking(
            cx,
            move |state| llm_provider_mark_reviewed(state, &pid),
            move |this, res, cx| {
                match res {
                    Ok(()) => {
                        crate::ui::push_toast(
                            spanbay_desktop::state::ToastKind::Success,
                            crate::ui::tr(cx)
                                .providers()
                                .prov_actions_provider_marked_reviewed(),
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

    pub fn add_provider_key(&mut self, pid: String, window: &mut Window, cx: &mut Context<Self>) {
        let secret = self.new_key_secret_input.read(cx).value().trim().to_owned();
        if secret.is_empty() {
            self.status_msg = Some((
                Tone::Warning,
                crate::ui::tr(cx)
                    .providers()
                    .prov_actions_provider_enter_an_api_key()
                    .into(),
            ));
            cx.notify();
            return;
        }
        let raw_name = self.new_key_name_input.read(cx).value().trim().to_owned();
        let count = self.keys.iter().filter(|k| k.provider_id == pid).count();
        let name = if raw_name.is_empty() {
            crate::ui::tr(cx)
                .providers()
                .prov_actions_provider_key(count + 1)
        } else {
            raw_name
        };
        let group = self.new_key_group_input.read(cx).value().trim().to_owned();
        let uid = self
            .new_key_user_id_input
            .read(cx)
            .value()
            .trim()
            .to_owned();
        self.new_key_name_input
            .update(cx, |i, cx| i.set_value("", window, cx));
        self.new_key_secret_input
            .update(cx, |i, cx| i.set_value("", window, cx));
        self.new_key_group_input
            .update(cx, |i, cx| i.set_value("", window, cx));
        self.new_key_user_id_input
            .update(cx, |i, cx| i.set_value("", window, cx));

        let input = SaveProviderKeyInput {
            id: String::new(),
            provider_id: pid,
            name,
            secret: Some(secret),
            enabled: true,
            position: count as i64,
            api_user_id: (!uid.is_empty()).then_some(uid),
            management_token: None,
            notes: None,
            group_name: (!group.is_empty()).then_some(group),
            protocols: None,
        };
        self.pending_tasks.spawn_blocking(
            cx,
            move |state| llm_key_save_guarded(state, input, None),
            move |this, res, cx| {
                match res {
                    Ok(k) => {
                        this.adding_key_open = false;
                        crate::ui::push_toast(
                            spanbay_desktop::state::ToastKind::Success,
                            crate::ui::tr(cx)
                                .providers()
                                .prov_actions_provider_added_key(k.name),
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

    pub fn toggle_key_enabled(&mut self, key: ProviderKey, cx: &mut Context<Self>) {
        let input = SaveProviderKeyInput {
            id: key.id,
            provider_id: key.provider_id,
            name: key.name,
            secret: None,
            enabled: !key.enabled,
            position: key.position,
            api_user_id: key.api_user_id,
            management_token: None,
            notes: key.notes,
            group_name: key.group_name,
            protocols: key.protocols,
        };
        let ver = Some(key.updated_at_ms);
        self.pending_tasks.spawn_blocking(
            cx,
            move |state| llm_key_save_guarded(state, input, ver),
            move |this, res, cx| match res {
                Ok(_) => this.reload_all(cx),
                Err(err) => {
                    this.status_msg = Some((
                        Tone::Danger,
                        crate::ui::tr(cx)
                            .providers()
                            .prov_act_toggle_failed(err.message()),
                    ));
                    cx.notify();
                }
            },
        );
    }

    pub fn save_edited_key(
        &mut self,
        key: ProviderKey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = self.edit_key_name_input.read(cx).value().trim().to_owned();
        let group = self.edit_key_group_input.read(cx).value().trim().to_owned();
        let notes = self.edit_key_notes_input.read(cx).value().trim().to_owned();
        let secret_raw = self
            .edit_key_secret_input
            .read(cx)
            .value()
            .trim()
            .to_owned();
        let input = SaveProviderKeyInput {
            id: key.id,
            provider_id: key.provider_id,
            name: if name.is_empty() { key.name } else { name },
            secret: (!secret_raw.is_empty()).then_some(secret_raw),
            enabled: key.enabled,
            position: key.position,
            api_user_id: key.api_user_id,
            management_token: None,
            notes: Some(notes),
            group_name: (!group.is_empty()).then_some(group),
            protocols: key.protocols,
        };
        self.edit_key_secret_input
            .update(cx, |s, cx| s.set_value("", window, cx));
        let ver = Some(key.updated_at_ms);
        self.pending_tasks.spawn_blocking(
            cx,
            move |state| llm_key_save_guarded(state, input, ver),
            move |this, res, cx| {
                match res {
                    Ok(k) => {
                        this.editing_key_id = None;
                        crate::ui::push_toast(
                            spanbay_desktop::state::ToastKind::Success,
                            crate::ui::tr(cx)
                                .providers()
                                .prov_actions_provider_updated_key(k.name),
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

    pub fn toggle_reveal_key(&mut self, key_id: String, cx: &mut Context<Self>) {
        self.reveal_gen = self.reveal_gen.wrapping_add(1);
        if self
            .revealed_provider_key
            .as_ref()
            .is_some_and(|(id, _)| id == &key_id)
        {
            self.revealed_provider_key = None;
            cx.notify();
            return;
        }
        let generation = self.reveal_gen;
        let sel = self.selection.clone();
        let kid = key_id.clone();
        self.pending_tasks.spawn_blocking(
            cx,
            move |state| llm_key_reveal(state, &kid),
            move |this, res, cx| {
                if this.reveal_gen != generation || this.selection != sel {
                    return;
                }
                match res {
                    Ok(secret) => this.revealed_provider_key = Some((key_id, secret)),
                    Err(err) => {
                        this.status_msg = Some((
                            Tone::Danger,
                            crate::ui::tr(cx)
                                .providers()
                                .prov_act_reveal_key_failed(err.message()),
                        ));
                    }
                }
                cx.notify();
            },
        );
    }

    pub fn clear_key_cooldown(&mut self, key_id: String, cx: &mut Context<Self>) {
        self.pending_tasks.spawn_blocking(
            cx,
            move |state| {
                llm_key_clear_cooldown(state, &key_id);
            },
            move |this, (), cx| {
                crate::ui::push_toast(
                    spanbay_desktop::state::ToastKind::Success,
                    crate::ui::tr(cx)
                        .providers()
                        .prov_actions_provider_cooldown_cleared(),
                    cx,
                );
                this.reload_all(cx);
            },
        );
    }

    pub fn delete_provider_key(&mut self, key_id: String, cx: &mut Context<Self>) {
        self.pending_tasks.spawn_blocking(
            cx,
            move |state| llm_key_delete(state, &key_id),
            move |this, res, cx| {
                match res {
                    Ok(()) => {
                        this.status_msg = Some((
                            Tone::Neutral,
                            crate::ui::tr(cx)
                                .providers()
                                .prov_actions_provider_key_deleted()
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

    pub fn refresh_provider_balance(&mut self, pid: String, cx: &mut Context<Self>) {
        self.balance_gen = self.balance_gen.wrapping_add(1);
        let generation = self.balance_gen;
        let expected_pid = pid.clone();
        self.refreshing_balance = true;
        cx.notify();
        self.pending_tasks.spawn_async(
            cx,
            move |state| async move { llm_provider_balance(&state, &pid, None, true, None).await },
            move |this, res, cx| {
                if this.balance_gen != generation
                    || this.selection != super::LeftSelection::Provider(expected_pid)
                {
                    return;
                }
                this.refreshing_balance = false;
                match res {
                    Ok(_) => {
                        crate::ui::push_toast(
                            spanbay_desktop::state::ToastKind::Success,
                            crate::ui::tr(cx).providers().prov_bal_refreshed(),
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

    pub fn reset_provider_circuits(&mut self, pid: String, cx: &mut Context<Self>) {
        let key_ids: Vec<String> = self
            .keys
            .iter()
            .filter(|k| k.provider_id == pid)
            .map(|k| k.id.clone())
            .collect();
        self.pending_tasks.spawn_blocking(
            cx,
            move |state| {
                for kid in key_ids {
                    llm_health_reset(state, Some(&kid));
                }
            },
            move |this, (), cx| {
                crate::ui::push_toast(
                    spanbay_desktop::state::ToastKind::Success,
                    crate::ui::tr(cx)
                        .providers()
                        .prov_actions_provider_provider_circuits_reset(),
                    cx,
                );
                this.reload_all(cx);
            },
        );
    }
}
