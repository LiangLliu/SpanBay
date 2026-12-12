//! Core reload, settings input synchronization, and uncommitted-draft inspection for
//! `AgentSettingsView`.

use spanbay_desktop::core::app::AgentToolEntry;
use spanbay_desktop::core::app::{
    AppState, agent_folder_trust_list_impl, agent_permission_rule_views_all_impl,
    agent_roles_get_impl, agent_skill_entries_impl, agent_tool_entries_impl,
    agent_workspace_info_impl, ai_config_get_impl, settings_get_impl,
};
use spanbay_desktop::core::model::agent::tools::ToolClass;

use crate::bridge::{runtime, spawn_async_into, spawn_blocking_into};
use crate::ui::InputState;
use gpui_kit::{Context, Entity, Window};

use super::widgets::collect_model_choices;
use super::{AgentSettingsView, TrustedFolderRow};

impl AgentSettingsView {
    /// Stores the tool catalog and refreshes the pre-sorted built-in list used by the Tools page.
    pub(super) fn set_tools(&mut self, tools: Vec<AgentToolEntry>) {
        self.builtin_tools = tools
            .iter()
            .filter(|e| e.info.source == "builtin" && e.class != ToolClass::Internal)
            .cloned()
            .collect();
        self.builtin_tools.sort_by(|a, b| {
            (!a.info.read_only, &a.info.name).cmp(&(!b.info.read_only, &b.info.name))
        });
        self.tools = tools;
    }

    /// Returns `true` when any field-type input has an unsaved edit or active validation error
    /// (excluding `Personalization`, whose explicit Save draft is preserved across tab switches).
    pub(super) fn has_uncommitted_drafts(&self, cx: &gpui_kit::App) -> bool {
        if !self.field_errors.is_empty() {
            return true;
        }
        let ag = &self.settings.ai.agent;
        let search = &self.settings.ai.search;
        let changed = |ent: &Entity<InputState>, expected: &str| {
            ent.read(cx).value().trim() != expected.trim()
        };
        let usd = ag.cost_cap_usd.map(|v| format!("{v}")).unwrap_or_default();
        let cny = ag.cost_cap_cny.map(|v| format!("{v}")).unwrap_or_default();
        let toks = ag.max_run_tokens.map(|v| v.to_string()).unwrap_or_default();
        changed(
            &self.compact_pct_input,
            &ag.compact_threshold_pct.to_string(),
        ) || changed(&self.keep_turns_input, &ag.keep_recent_turns.to_string())
            || changed(&self.max_steps_input, &ag.max_tool_iterations.to_string())
            || changed(&self.max_runs_input, &ag.max_concurrent_runs.to_string())
            || changed(&self.cost_usd_input, &usd)
            || changed(&self.cost_cny_input, &cny)
            || changed(&self.max_tokens_input, &toks)
            || changed(&self.max_image_input, &ag.max_image_mb.to_string())
            || changed(&self.max_file_input, &ag.max_file_mb.to_string())
            || changed(&self.max_subagents_input, &ag.max_subagents.to_string())
            || changed(
                &self.board_concurrency_input,
                &ag.board_concurrency.to_string(),
            )
            || changed(
                &self.approval_timeout_input,
                &ag.approval_timeout_s.to_string(),
            )
            || changed(&self.shell_timeout_input, &ag.shell_timeout_s.to_string())
            || changed(&self.searxng_url_input, &search.searxng_base_url)
            || !self.blocked_cmd_input.read(cx).value().trim().is_empty()
            || !self.env_pass_input.read(cx).value().trim().is_empty()
            || !self.tavily_key_input.read(cx).value().trim().is_empty()
            || !self.brave_key_input.read(cx).value().trim().is_empty()
    }

    pub(super) fn run_blocking<T, Work, Done>(
        &mut self,
        cx: &mut Context<Self>,
        work: Work,
        on_done: Done,
    ) where
        T: Send + 'static,
        Work: FnOnce(&AppState) -> T + Send + 'static,
        Done: FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    {
        self.pending_tasks.spawn_blocking(cx, work, on_done);
    }

    pub(super) fn run_async<F, T, Build, Done>(
        &mut self,
        cx: &mut Context<Self>,
        build: Build,
        on_done: Done,
    ) where
        T: Send + 'static,
        F: Future<Output = T> + Send + 'static,
        Build: FnOnce(AppState) -> F,
        Done: FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    {
        self.pending_tasks.spawn_async(cx, build, on_done);
    }

    /// Reloads the aggregated AI snapshot, roles, tools, trusted folders, rules, and skills.
    pub fn reload_all(&mut self, cx: &mut Context<Self>) {
        self.reload_gen = self.reload_gen.wrapping_add(1);
        let reload_gen = self.reload_gen;
        self.loading_async = true;
        self.loading_block = true;
        cx.notify();

        let async_task = spawn_async_into(
            cx,
            |state| async move {
                let cfg = ai_config_get_impl(&state).await;
                let tools = agent_tool_entries_impl(&state, None).await;
                (cfg, tools)
            },
            move |this, (cfg, tools), cx| {
                if this.reload_gen != reload_gen {
                    return;
                }
                this.loading_async = false;
                let mut err_msg = None;
                match cfg {
                    Ok(c) => {
                        this.model_choices = collect_model_choices(&c.providers, &c.models);
                        this.blocked_rules = c.blocked.clone();
                        this.skill_folders = c.skill_folders.clone();
                        if tools.is_err() {
                            this.set_tools(c.tools.clone());
                        }
                        this.config = Some(c);
                    }
                    Err(err) => err_msg = Some(err.message().to_owned()),
                }
                match tools {
                    Ok(t) => this.set_tools(t),
                    Err(err) if err_msg.is_none() => err_msg = Some(err.message().to_owned()),
                    Err(_) => {}
                }
                this.async_error = err_msg;
                this.reload_async_task = None;
                cx.notify();
            },
        );
        self.reload_async_task = Some(async_task);

        let block_task = spawn_blocking_into(
            cx,
            |state| {
                let roles = agent_roles_get_impl(state)?;
                let trusts = agent_folder_trust_list_impl(state)?;
                let trusted_folders: Vec<TrustedFolderRow> = trusts
                    .into_iter()
                    .map(|trust| {
                        let info = agent_workspace_info_impl(state, &trust.path).ok();
                        TrustedFolderRow { trust, info }
                    })
                    .collect();
                let rules = agent_permission_rule_views_all_impl(state)?;
                let skills = agent_skill_entries_impl(state, None)?;
                Ok::<_, spanbay_desktop::core::error::AppError>((
                    roles,
                    trusted_folders,
                    rules,
                    skills,
                ))
            },
            move |this, res, cx| {
                if this.reload_gen != reload_gen {
                    return;
                }
                this.loading_block = false;
                let latest = settings_get_impl(runtime(cx).state());
                if this.settings != latest {
                    this.settings = latest;
                    this.pending_sync_inputs = true;
                }
                match res {
                    Ok((roles, trusted_folders, rules, skills)) => {
                        this.roles = roles;
                        this.trusted_folders = trusted_folders;
                        this.permission_rules = rules;
                        this.skill_entries = skills;
                        let max_skills_page =
                            this.skill_entries.len().div_ceil(50).saturating_sub(1);
                        this.skills_page = this.skills_page.min(max_skills_page);
                        this.block_error = None;
                    }
                    Err(err) => {
                        this.block_error = Some(err.message().to_owned());
                    }
                }
                this.reload_block_task = None;
                cx.notify();
            },
        );
        self.reload_block_task = Some(block_task);
    }

    pub(super) fn sync_inputs_from_settings(
        &mut self,
        window: &mut Window,
        cx: &mut gpui_kit::App,
    ) {
        let ag = &self.settings.ai.agent;
        let search = &self.settings.ai.search;
        let set_i =
            |ent: &Entity<InputState>, v: String, w: &mut Window, cx: &mut gpui_kit::App| {
                ent.update(cx, |s, cx| s.set_value(v, w, cx));
            };
        set_i(
            &self.compact_pct_input,
            ag.compact_threshold_pct.to_string(),
            window,
            cx,
        );
        set_i(
            &self.keep_turns_input,
            ag.keep_recent_turns.to_string(),
            window,
            cx,
        );
        set_i(
            &self.max_steps_input,
            ag.max_tool_iterations.to_string(),
            window,
            cx,
        );
        set_i(
            &self.max_runs_input,
            ag.max_concurrent_runs.to_string(),
            window,
            cx,
        );
        set_i(
            &self.cost_usd_input,
            ag.cost_cap_usd.map(|v| format!("{v}")).unwrap_or_default(),
            window,
            cx,
        );
        set_i(
            &self.cost_cny_input,
            ag.cost_cap_cny.map(|v| format!("{v}")).unwrap_or_default(),
            window,
            cx,
        );
        set_i(
            &self.max_tokens_input,
            ag.max_run_tokens.map(|v| v.to_string()).unwrap_or_default(),
            window,
            cx,
        );
        set_i(
            &self.max_image_input,
            ag.max_image_mb.to_string(),
            window,
            cx,
        );
        set_i(&self.max_file_input, ag.max_file_mb.to_string(), window, cx);
        set_i(
            &self.max_subagents_input,
            ag.max_subagents.to_string(),
            window,
            cx,
        );
        set_i(
            &self.board_concurrency_input,
            ag.board_concurrency.to_string(),
            window,
            cx,
        );
        set_i(
            &self.approval_timeout_input,
            ag.approval_timeout_s.to_string(),
            window,
            cx,
        );
        set_i(
            &self.shell_timeout_input,
            ag.shell_timeout_s.to_string(),
            window,
            cx,
        );
        set_i(
            &self.searxng_url_input,
            search.searxng_base_url.clone(),
            window,
            cx,
        );
        if !self.instructions_dirty {
            let txt = ag.global_instructions.clone();
            self.instructions_synced_text = txt.clone();
            self.instructions_input
                .update(cx, |s, cx| s.set_value(txt, window, cx));
        }

        let s_tr = crate::ui::tr(cx).settings();
        let off_ph = s_tr.notify_off();
        let set_ph =
            |ent: &Entity<InputState>, ph: &'static str, w: &mut Window, cx: &mut gpui_kit::App| {
                ent.update(cx, |s, cx| s.set_placeholder(ph, w, cx));
            };
        set_ph(&self.cost_usd_input, off_ph, window, cx);
        set_ph(&self.cost_cny_input, off_ph, window, cx);
        set_ph(&self.max_tokens_input, off_ph, window, cx);
        self.model_picker
            .update(cx, |p, cx| p.sync_placeholder(window, cx));
        let persona_ph = s_tr.agent_persona_placeholder();
        self.instructions_input
            .update(cx, |s, cx| s.set_placeholder(persona_ph, window, cx));

        if self.pending_clear_transient_inputs {
            self.pending_clear_transient_inputs = false;
            set_i(&self.blocked_cmd_input, String::new(), window, cx);
            set_i(&self.env_pass_input, String::new(), window, cx);
            set_i(&self.tavily_key_input, String::new(), window, cx);
            set_i(&self.brave_key_input, String::new(), window, cx);
        }
    }
}
