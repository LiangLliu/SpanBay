//! Settings patch, numeric commit, fallback/role, and personalization actions for
//! `AgentSettingsView`.

use gpui_kit::{Context, PathPromptOptions, SharedString, Window};
use spanbay_desktop::core::app::{AppState, settings_get, settings_reset_section, settings_update};
use spanbay_desktop::core::error::AppError;
use spanbay_desktop::core::model::agent::AgentModelRole;
use spanbay_desktop::core::model::settings::{Settings, SettingsSection as CoreSection};

use crate::bridge::runtime;
use crate::ui::Tone;

use super::AgentSettingsView;

impl AgentSettingsView {
    /// Serializes `CoreSection::Ai` writes on Tokio's pool so rapid sequential edits never
    /// overwrite each other out of order.
    pub(super) fn enqueue_ai_update<Work, Done>(
        &mut self,
        cx: &mut Context<Self>,
        work: Work,
        on_done: Done,
    ) where
        Work: FnOnce(&AppState) -> Result<Settings, AppError> + Send + 'static,
        Done: FnOnce(&mut Self, Result<Settings, AppError>, bool, &mut Context<Self>) + 'static,
    {
        self.patch_seq = self.patch_seq.wrapping_add(1);
        let seq = self.patch_seq;
        let prev = self.patch_queue_task.take();
        let rt = runtime(cx);
        let task = cx.spawn(async move |weak, cx| {
            if let Some(prev) = prev {
                prev.await;
            }
            if let Ok(res) = rt.run_state(work).await {
                let _ = weak.update(cx, |this, cx| {
                    let is_latest = this.patch_seq == seq;
                    if is_latest {
                        this.patch_queue_task = None;
                    }
                    on_done(this, res, is_latest, cx);
                });
            } else {
                let _ = weak.update(cx, |this, _| {
                    if this.patch_seq == seq {
                        this.patch_queue_task = None;
                    }
                });
            }
        });
        self.patch_queue_task = Some(task);
    }

    /// Performs a serialized read-modify-write against the latest stored `Settings`.
    pub(super) fn mutate_ai_from_store<Build, OnOk>(
        &mut self,
        field_key: Option<&'static str>,
        build_patch: Build,
        on_ok: OnOk,
        cx: &mut Context<Self>,
    ) where
        Build: FnOnce(&Settings) -> Result<Option<serde_json::Value>, AppError> + Send + 'static,
        OnOk: FnOnce(&mut Self, bool, &mut Context<Self>) + 'static,
    {
        self.enqueue_ai_update(
            cx,
            move |state| {
                let current = settings_get(state);
                let Some(patch) = build_patch(&current)? else {
                    return Ok(current);
                };
                settings_update(state, CoreSection::Ai, &patch)
            },
            move |this, res, is_latest, cx| match res {
                Ok(next) => {
                    if let Some(k) = field_key {
                        this.field_errors.remove(k);
                    }
                    this.settings = next;
                    on_ok(this, is_latest, cx);
                    if is_latest {
                        this.reload_all(cx);
                    } else {
                        cx.notify();
                    }
                }
                Err(err) => {
                    if let Some(k) = field_key {
                        this.field_errors.insert(k, err.message().to_owned());
                    } else {
                        this.flash = Some((Tone::Danger, err.message().to_owned()));
                    }
                    cx.notify();
                }
            },
        );
    }

    /// Patches the `ai` settings section on Tokio's blocking pool and reloads derived views.
    pub(super) fn patch_ai(
        &mut self,
        patch: serde_json::Value,
        flash_ok: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.patch_ai_for_field(None, patch, flash_ok, cx);
    }

    pub(super) fn patch_ai_for_field(
        &mut self,
        field_key: Option<&'static str>,
        patch: serde_json::Value,
        flash_ok: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.mutate_ai_from_store(
            field_key,
            move |_| Ok(Some(patch)),
            move |this, is_latest, _| {
                if let Some(msg) = flash_ok {
                    this.flash = Some((Tone::Success, msg));
                } else if is_latest {
                    this.flash = None;
                }
            },
            cx,
        );
    }

    /// Resets specific dotted keys under `ai` back to factory defaults and syncs inputs.
    pub(super) fn reset_ai_keys(
        &mut self,
        keys: &[&str],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if keys.iter().any(|k| k.starts_with("search.")) {
            self.search_test_gen = self.search_test_gen.wrapping_add(1);
            self.search_testing = false;
            self.search_test_result = None;
        }
        let key_vec: Vec<String> = keys.iter().map(|k| (*k).to_owned()).collect();
        let win_handle = window.window_handle();
        self.enqueue_ai_update(
            cx,
            move |state| settings_reset_section(state, CoreSection::Ai, Some(key_vec)),
            move |this, res, is_latest, cx| match res {
                Ok(next) => {
                    this.settings = next;
                    this.field_errors.clear();
                    this.flash = Some((
                        Tone::Success,
                        crate::ui::tr(cx)
                            .settings()
                            .actions_restored_section_defaults()
                            .to_owned(),
                    ));
                    let _ = win_handle.update(cx, |_, window, cx| {
                        this.sync_inputs_from_settings(window, cx);
                    });
                    if is_latest {
                        this.reload_all(cx);
                    } else {
                        cx.notify();
                    }
                }
                Err(err) => {
                    this.flash = Some((Tone::Danger, err.message().to_owned()));
                    cx.notify();
                }
            },
        );
    }

    pub(super) fn commit_compact_pct(&mut self, cx: &mut Context<Self>) {
        self.commit_u64_field(
            &self.compact_pct_input.clone(),
            "compact_threshold_pct",
            50,
            95,
            cx,
        );
    }

    pub(super) fn commit_keep_turns(&mut self, cx: &mut Context<Self>) {
        self.commit_u64_field(
            &self.keep_turns_input.clone(),
            "keep_recent_turns",
            1,
            20,
            cx,
        );
    }

    pub(super) fn commit_max_steps(&mut self, cx: &mut Context<Self>) {
        self.commit_u64_field(
            &self.max_steps_input.clone(),
            "max_tool_iterations",
            1,
            100,
            cx,
        );
    }

    pub(super) fn commit_max_runs(&mut self, cx: &mut Context<Self>) {
        self.commit_u64_field(
            &self.max_runs_input.clone(),
            "max_concurrent_runs",
            1,
            8,
            cx,
        );
    }

    pub(super) fn commit_max_image(&mut self, cx: &mut Context<Self>) {
        self.commit_u64_field(&self.max_image_input.clone(), "max_image_mb", 1, 20, cx);
    }

    pub(super) fn commit_max_file(&mut self, cx: &mut Context<Self>) {
        self.commit_u64_field(&self.max_file_input.clone(), "max_file_mb", 1, 100, cx);
    }

    pub(super) fn commit_max_subagents(&mut self, cx: &mut Context<Self>) {
        self.commit_u64_field(&self.max_subagents_input.clone(), "max_subagents", 1, 8, cx);
    }

    pub(super) fn commit_board_concurrency(&mut self, cx: &mut Context<Self>) {
        let input = self.board_concurrency_input.clone();
        self.commit_u64_field(&input, "board_concurrency", 1, 8, cx);
    }

    pub(super) fn commit_approval_timeout(&mut self, cx: &mut Context<Self>) {
        self.commit_u64_field(
            &self.approval_timeout_input.clone(),
            "approval_timeout_s",
            60,
            3600,
            cx,
        );
    }

    pub(super) fn commit_shell_timeout(&mut self, cx: &mut Context<Self>) {
        self.commit_u64_field(
            &self.shell_timeout_input.clone(),
            "shell_timeout_s",
            1,
            3600,
            cx,
        );
    }

    fn commit_u64_field(
        &mut self,
        input: &gpui_kit::Entity<crate::ui::InputState>,
        key: &'static str,
        min: u64,
        max: u64,
        cx: &mut Context<Self>,
    ) {
        let raw = input.read(cx).value().trim().to_owned();
        let Ok(val) = raw.parse::<u64>() else {
            self.field_errors.insert(
                key,
                crate::ui::tr(cx)
                    .settings()
                    .actions_enter_a_whole_number_between(min, max),
            );
            cx.notify();
            return;
        };
        if val < min || val > max {
            self.field_errors.insert(
                key,
                crate::ui::tr(cx)
                    .settings()
                    .actions_value_must_be_between_and(min, max),
            );
            cx.notify();
            return;
        }
        self.field_errors.remove(key);
        self.patch_ai_for_field(
            Some(key),
            serde_json::json!({ "agent": { key: val } }),
            None,
            cx,
        );
    }

    pub(super) fn commit_cost_usd(&mut self, cx: &mut Context<Self>) {
        self.commit_opt_f64(&self.cost_usd_input.clone(), "cost_cap_usd", cx);
    }

    pub(super) fn commit_cost_cny(&mut self, cx: &mut Context<Self>) {
        self.commit_opt_f64(&self.cost_cny_input.clone(), "cost_cap_cny", cx);
    }

    fn commit_opt_f64(
        &mut self,
        input: &gpui_kit::Entity<crate::ui::InputState>,
        key: &'static str,
        cx: &mut Context<Self>,
    ) {
        let raw = input.read(cx).value().trim().to_owned();
        if raw.is_empty() {
            self.field_errors.remove(key);
            self.patch_ai_for_field(
                Some(key),
                serde_json::json!({ "agent": { key: null } }),
                None,
                cx,
            );
            return;
        }
        match raw.parse::<f64>() {
            Ok(v) if v.is_finite() && v > 0.0 => {
                self.field_errors.remove(key);
                self.patch_ai_for_field(
                    Some(key),
                    serde_json::json!({ "agent": { key: v } }),
                    None,
                    cx,
                );
            }
            _ => {
                self.field_errors.insert(
                    key,
                    crate::ui::tr(cx)
                        .settings()
                        .actions_cost_cap_must_be_above()
                        .to_owned(),
                );
                cx.notify();
            }
        }
    }

    pub(super) fn commit_max_tokens(&mut self, cx: &mut Context<Self>) {
        let raw = self.max_tokens_input.read(cx).value().trim().to_owned();
        if raw.is_empty() {
            self.field_errors.remove("max_run_tokens");
            self.patch_ai_for_field(
                Some("max_run_tokens"),
                serde_json::json!({ "agent": { "max_run_tokens": null } }),
                None,
                cx,
            );
            return;
        }
        match raw.parse::<u64>() {
            Ok(v) if (1_000..=1_000_000_000).contains(&v) => {
                self.field_errors.remove("max_run_tokens");
                self.patch_ai_for_field(
                    Some("max_run_tokens"),
                    serde_json::json!({ "agent": { "max_run_tokens": v } }),
                    None,
                    cx,
                );
            }
            _ => {
                self.field_errors.insert(
                    "max_run_tokens",
                    crate::ui::tr(cx)
                        .settings()
                        .actions_token_limit_must_be_1()
                        .to_owned(),
                );
                cx.notify();
            }
        }
    }

    /// Picks a default project workspace folder via GPUI's native async OS dialog.
    pub(super) fn pick_default_workspace(&mut self, cx: &mut Context<Self>) {
        let prompt = SharedString::from(
            crate::ui::tr(cx)
                .settings()
                .actions_choose_default_folder_for_new(),
        );
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(prompt),
        });
        let id = self.pending_tasks.alloc_id();
        let task = cx.spawn(async move |weak, cx| {
            if let Ok(Ok(Some(paths))) = rx.await
                && let Some(dir) = paths.into_iter().next()
            {
                let path_str = dir.to_string_lossy().into_owned();
                let _ = weak.update(cx, |this, cx| {
                    this.patch_ai(
                        serde_json::json!({ "agent": { "default_workspace": path_str } }),
                        None,
                        cx,
                    );
                });
            }
            let _ = weak.update(cx, |this, _| {
                this.pending_tasks.complete(id);
            });
        });
        self.pending_tasks.insert(id, task);
    }

    pub(super) fn add_fallback(
        &mut self,
        site: &'static str,
        id_ref: String,
        cx: &mut Context<Self>,
    ) {
        let cur = match site {
            "fast" => &self.settings.ai.agent.fallbacks.fast,
            "deep" => &self.settings.ai.agent.fallbacks.deep,
            "vision" => &self.settings.ai.agent.fallbacks.vision,
            _ => &self.settings.ai.agent.fallbacks.main,
        };
        let limit_msg = crate::ui::tr(cx)
            .settings()
            .actions_err_fallback_limit()
            .to_owned();
        if cur.len() >= 5 {
            self.flash = Some((Tone::Warning, limit_msg));
            cx.notify();
            return;
        }
        if cur.contains(&id_ref) {
            self.flash = Some((
                Tone::Warning,
                crate::ui::tr(cx)
                    .settings()
                    .actions_err_fallback_exists()
                    .to_owned(),
            ));
            cx.notify();
            return;
        }
        self.mutate_ai_from_store(
            None,
            move |current| {
                let mut list = fallback_site_vec(&current.ai.agent.fallbacks, site);
                if list.contains(&id_ref) {
                    return Ok(None);
                }
                if list.len() >= 5 {
                    return Err(AppError::validation(limit_msg));
                }
                list.push(id_ref);
                Ok(Some(
                    serde_json::json!({ "agent": { "fallbacks": { site: list } } }),
                ))
            },
            |_, _, _| {},
            cx,
        );
    }

    pub(super) fn remove_fallback(
        &mut self,
        site: &'static str,
        id_ref: String,
        cx: &mut Context<Self>,
    ) {
        self.mutate_ai_from_store(
            None,
            move |current| {
                let mut list = fallback_site_vec(&current.ai.agent.fallbacks, site);
                let Some(pos) = list.iter().position(|r| r == &id_ref) else {
                    return Ok(None);
                };
                list.remove(pos);
                Ok(Some(
                    serde_json::json!({ "agent": { "fallbacks": { site: list } } }),
                ))
            },
            |_, _, _| {},
            cx,
        );
    }

    pub(super) fn set_role_model(
        &mut self,
        role: AgentModelRole,
        id_ref: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let key = role.as_str();
        self.patch_ai(
            serde_json::json!({ "agent": { "role_models": { key: id_ref } } }),
            None,
            cx,
        );
    }

    pub(super) fn apply_role_suggestions(&mut self, cx: &mut Context<Self>) {
        let mut patch_map = serde_json::Map::new();
        for r in &self.roles {
            if r.model.is_none()
                && let Some(sug) = &r.suggestion
            {
                patch_map.insert(
                    r.role.as_str().to_owned(),
                    serde_json::Value::String(sug.clone()),
                );
            }
        }
        if patch_map.is_empty() {
            self.flash = Some((
                Tone::Neutral,
                crate::ui::tr(cx)
                    .settings()
                    .agent_roles_nothing()
                    .to_owned(),
            ));
            cx.notify();
            return;
        }
        let msg = crate::ui::tr(cx)
            .settings()
            .actions_applied_capability_suggestions_to_role(patch_map.len());
        self.patch_ai(
            serde_json::json!({ "agent": { "role_models": patch_map } }),
            Some(msg),
            cx,
        );
    }

    pub(super) fn save_global_instructions(&mut self, cx: &mut Context<Self>) {
        let text = self.instructions_input.read(cx).value().to_string();
        let trimmed_chars = text.trim().chars().count();
        if trimmed_chars > 4000 {
            self.field_errors.insert(
                "global_instructions",
                crate::ui::tr(cx)
                    .settings()
                    .actions_at_most_4_000_characters(trimmed_chars),
            );
            cx.notify();
            return;
        }
        self.field_errors.remove("global_instructions");
        let synced = text.clone();
        let patch = serde_json::json!({ "agent": { "global_instructions": text } });
        self.enqueue_ai_update(
            cx,
            move |state| settings_update(state, CoreSection::Ai, &patch),
            move |this, res, _is_latest, cx| match res {
                Ok(next) => {
                    this.field_errors.remove("global_instructions");
                    this.settings = next;
                    this.instructions_dirty =
                        this.instructions_input.read(cx).value().as_str() != synced.as_str();
                    this.instructions_synced_text = synced;
                    this.flash = Some((
                        Tone::Success,
                        crate::ui::tr(cx)
                            .settings()
                            .actions_saved_global_instructions()
                            .to_owned(),
                    ));
                    cx.notify();
                }
                Err(err) => {
                    this.field_errors
                        .insert("global_instructions", err.message().to_owned());
                    cx.notify();
                }
            },
        );
    }

    pub(super) fn clear_global_instructions(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.instructions_input
            .update(cx, |s, cx| s.set_value("", window, cx));
        self.save_global_instructions(cx);
    }
}

fn fallback_site_vec(
    fb: &spanbay_desktop::core::model::settings::AgentFallbacks,
    site: &str,
) -> Vec<String> {
    match site {
        "fast" => fb.fast.clone(),
        "deep" => fb.deep.clone(),
        "vision" => fb.vision.clone(),
        _ => fb.main.clone(),
    }
}
