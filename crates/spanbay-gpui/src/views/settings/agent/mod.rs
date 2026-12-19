//! Settings › 智能体 (Agent) group controller hosting all 8 real pages:
//! Defaults (`Agent`), Personalization, Project Instructions & Trust (`Memory`),
//! Subagents, Tools, Permissions, MCP Servers, and Skills.

mod actions;
mod actions_records;
mod actions_search;
mod actions_skills;
pub mod mcp;
mod page_defaults;
mod page_memory;
mod page_permissions;
mod page_permissions_rules;
mod page_personalization;
mod page_skills;
mod page_subagents;
mod page_tools;
mod sync;
mod widgets;

use std::collections::BTreeMap;

use gpui_kit::{
    AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, Styled as _,
    Subscription, Task, Window, div, px,
};
use spanbay_desktop::core::agent::mcp::{AgentMcpServerView, McpServerStatus, McpTrustState};
use spanbay_desktop::core::model::agent::AgentFolderTrust;
use spanbay_desktop::core::model::settings::Settings;
use spanbay_desktop::core::{
    app::{
        AgentRoleStatus, AgentSkillEntry, AgentToolEntry, AiConfigDto, BlockedRule,
        PermissionRuleView, SearchTestResultDto, SkillFolderDto, WorkspaceInfo, settings_get,
    },
    model::settings::policy::SettingsSecret,
};
use spanbay_desktop::state::SettingsSection;

use crate::bridge::runtime;
use crate::ui::{
    InputEvent, InputState, ModelPickerState, TextareaState, Tone, alert_banner, btn_secondary,
    dismissible_banner, v_col,
};

pub use mcp::McpSettingsView;
use widgets::ModelChoice;
/// Enriched trusted-folder row combining DB trust record with live disk inspection.
#[derive(Debug, Clone)]
pub struct TrustedFolderRow {
    pub trust: AgentFolderTrust,
    pub info: Option<WorkspaceInfo>,
}

/// Shared stateful view covering all 8 pages of `SettingsGroup::Agent`.
pub struct AgentSettingsView {
    pub active: SettingsSection,
    pub settings: Settings,
    pub config: Option<AiConfigDto>,
    pub mcp_view: Entity<McpSettingsView>,
    pub model_choices: Vec<ModelChoice>,
    pub roles: Vec<AgentRoleStatus>,
    pub tools: Vec<AgentToolEntry>,
    /// Built-in, user-visible tools pre-sorted once per load so rendering never re-sorts.
    pub builtin_tools: Vec<AgentToolEntry>,
    pub trusted_folders: Vec<TrustedFolderRow>,
    pub permission_rules: Vec<PermissionRuleView>,
    pub rules_page: usize,
    pub skills_page: usize,
    pub blocked_rules: Vec<BlockedRule>,
    pub skill_entries: Vec<AgentSkillEntry>,
    pub skill_folders: Vec<SkillFolderDto>,

    // UI expand/disclosure & transient feedback states
    pub limits_open: bool,
    pub flash: Option<(Tone, String)>,
    pub(super) field_errors: BTreeMap<&'static str, String>,
    pub(super) loading_async: bool,
    pub(super) loading_block: bool,
    pub(super) async_error: Option<String>,
    pub(super) block_error: Option<String>,
    pub search_testing: bool,
    pub(super) search_test_gen: u64,
    pub search_test_result: Option<SearchTestResultDto>,
    pub(super) skill_confirm_delete_name: Option<String>,
    pub(super) perm_rule_confirm_delete_id: Option<String>,

    // Stateful inputs synced with core settings
    pub model_picker: Entity<ModelPickerState>,
    pub compact_pct_input: Entity<InputState>,
    pub keep_turns_input: Entity<InputState>,
    pub max_steps_input: Entity<InputState>,
    pub max_runs_input: Entity<InputState>,
    pub cost_usd_input: Entity<InputState>,
    pub cost_cny_input: Entity<InputState>,
    pub max_tokens_input: Entity<InputState>,
    pub max_image_input: Entity<InputState>,
    pub max_file_input: Entity<InputState>,
    pub max_subagents_input: Entity<InputState>,
    pub board_concurrency_input: Entity<InputState>,
    pub approval_timeout_input: Entity<InputState>,
    pub shell_timeout_input: Entity<InputState>,
    pub blocked_cmd_input: Entity<InputState>,
    pub env_pass_input: Entity<InputState>,
    pub searxng_url_input: Entity<InputState>,
    pub tavily_key_input: Entity<InputState>,
    pub brave_key_input: Entity<InputState>,
    pub instructions_input: Entity<TextareaState>,
    pub instructions_dirty: bool,
    pub instructions_synced_text: String,
    pub(crate) pending_sync_inputs: bool,
    pub(super) pending_clear_transient_inputs: bool,

    _subscriptions: Vec<Subscription>,
    pub(super) reload_gen: u64,
    pub(super) reload_async_task: Option<Task<()>>,
    pub(super) reload_block_task: Option<Task<()>>,
    pub(super) patch_seq: u64,
    pub(super) patch_queue_task: Option<Task<()>>,
    pub(super) pending_tasks: crate::bridge::TaskBag,
}
impl AgentSettingsView {
    pub fn new(initial: SettingsSection, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let settings = settings_get(runtime(cx).state());
        let ag = &settings.ai.agent;
        let search = &settings.ai.search;

        let mk_val =
            |val: String, ph: &'static str, window: &mut Window, cx: &mut Context<Self>| {
                cx.new(|cx| {
                    InputState::new(window, cx)
                        .placeholder(ph)
                        .default_value(val)
                })
            };
        let mk_ph = |ph: &'static str, window: &mut Window, cx: &mut Context<Self>| {
            cx.new(|cx| InputState::new(window, cx).placeholder(ph))
        };

        let off_ph = crate::ui::tr(cx).settings().notify_off();
        let model_picker = cx.new(|cx| ModelPickerState::new(window, cx));
        let compact_pct_input = mk_val(ag.compact_threshold_pct.to_string(), "85", window, cx);
        let keep_turns_input = mk_val(ag.keep_recent_turns.to_string(), "2", window, cx);
        let max_steps_input = mk_val(ag.max_tool_iterations.to_string(), "20", window, cx);
        let max_runs_input = mk_val(ag.max_concurrent_runs.to_string(), "3", window, cx);
        let cost_usd_input = mk_val(
            ag.cost_cap_usd.map(|v| format!("{v}")).unwrap_or_default(),
            off_ph,
            window,
            cx,
        );
        let cost_cny_input = mk_val(
            ag.cost_cap_cny.map(|v| format!("{v}")).unwrap_or_default(),
            off_ph,
            window,
            cx,
        );
        let max_tokens_input = mk_val(
            ag.max_run_tokens.map(|v| v.to_string()).unwrap_or_default(),
            off_ph,
            window,
            cx,
        );
        let max_image_input = mk_val(ag.max_image_mb.to_string(), "10", window, cx);
        let max_file_input = mk_val(ag.max_file_mb.to_string(), "20", window, cx);
        let max_subagents_input = mk_val(ag.max_subagents.to_string(), "3", window, cx);
        let board_concurrency_input = mk_val(ag.board_concurrency.to_string(), "3", window, cx);
        let approval_timeout_input = mk_val(ag.approval_timeout_s.to_string(), "600", window, cx);
        let shell_timeout_input = mk_val(ag.shell_timeout_s.to_string(), "120", window, cx);
        let blocked_cmd_input = mk_ph("git push *", window, cx);
        let env_pass_input = mk_ph("NODE_ENV", window, cx);
        let searxng_url_input = mk_val(
            search.searxng_base_url.clone(),
            "http://127.0.0.1:8080",
            window,
            cx,
        );
        let tavily_key_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("tvly-…")
                .masked(true)
        });
        let brave_key_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("BSA…").masked(true));

        let init_instr = ag.global_instructions.clone();
        let instructions_input = cx.new(|cx| {
            let ph = crate::ui::tr(cx).settings().agent_persona_placeholder();
            TextareaState::new(window, cx)
                .placeholder(ph)
                .default_value(init_instr.clone())
        });
        let mut subs = Vec::new();
        macro_rules! on_commit {
            ($ent:expr, $method:ident) => {
                subs.push(cx.subscribe(&$ent, |this, _, ev: &InputEvent, cx| {
                    if matches!(ev, InputEvent::Blur | InputEvent::PressEnter { .. }) {
                        this.$method(cx);
                    }
                }));
            };
        }
        on_commit!(compact_pct_input, commit_compact_pct);
        on_commit!(keep_turns_input, commit_keep_turns);
        on_commit!(max_steps_input, commit_max_steps);
        on_commit!(max_runs_input, commit_max_runs);
        on_commit!(cost_usd_input, commit_cost_usd);
        on_commit!(cost_cny_input, commit_cost_cny);
        on_commit!(max_tokens_input, commit_max_tokens);
        on_commit!(max_image_input, commit_max_image);
        on_commit!(max_file_input, commit_max_file);
        on_commit!(max_subagents_input, commit_max_subagents);
        on_commit!(board_concurrency_input, commit_board_concurrency);
        on_commit!(approval_timeout_input, commit_approval_timeout);
        on_commit!(shell_timeout_input, commit_shell_timeout);
        on_commit!(searxng_url_input, commit_searxng_url);

        subs.push(cx.subscribe_in(
            &blocked_cmd_input,
            window,
            |this, _, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    this.add_blocked_command(window, cx);
                }
            },
        ));
        subs.push(cx.subscribe_in(
            &env_pass_input,
            window,
            |this, _, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    this.add_shell_env(window, cx);
                }
            },
        ));
        subs.push(
            cx.subscribe(&instructions_input, |this, state, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    let current = state.read(cx).value().to_string();
                    this.instructions_dirty = current != this.instructions_synced_text;
                    cx.notify();
                }
            }),
        );
        subs.push(cx.observe(&model_picker, |_, _, cx| cx.notify()));
        subs.push(cx.subscribe_in(
            &tavily_key_input,
            window,
            |this, _, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    this.save_search_secret(SettingsSecret::SearchTavily, false, window, cx);
                }
            },
        ));
        subs.push(cx.subscribe_in(
            &brave_key_input,
            window,
            |this, _, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    this.save_search_secret(SettingsSecret::SearchBrave, false, window, cx);
                }
            },
        ));

        let parent_ent = cx.entity().clone();
        let mcp_view = cx.new(|cx| McpSettingsView::new(parent_ent, window, cx));

        let mut view = Self {
            active: initial,
            settings,
            config: None,
            mcp_view,
            model_choices: Vec::new(),
            roles: Vec::new(),
            tools: Vec::new(),
            builtin_tools: Vec::new(),
            trusted_folders: Vec::new(),
            permission_rules: Vec::new(),
            rules_page: 0,
            skills_page: 0,
            blocked_rules: Vec::new(),
            skill_entries: Vec::new(),
            skill_folders: Vec::new(),
            limits_open: false,
            flash: None,
            field_errors: BTreeMap::new(),
            loading_async: true,
            loading_block: true,
            async_error: None,
            block_error: None,
            search_testing: false,
            search_test_gen: 0,
            search_test_result: None,
            skill_confirm_delete_name: None,
            perm_rule_confirm_delete_id: None,
            model_picker,
            compact_pct_input,
            keep_turns_input,
            max_steps_input,
            max_runs_input,
            cost_usd_input,
            cost_cny_input,
            max_tokens_input,
            max_image_input,
            max_file_input,
            max_subagents_input,
            board_concurrency_input,
            approval_timeout_input,
            shell_timeout_input,
            blocked_cmd_input,
            env_pass_input,
            searxng_url_input,
            tavily_key_input,
            brave_key_input,
            instructions_input,
            instructions_dirty: false,
            instructions_synced_text: init_instr,
            pending_sync_inputs: false,
            pending_clear_transient_inputs: false,
            _subscriptions: subs,
            reload_gen: 0,
            reload_async_task: None,
            reload_block_task: None,
            patch_seq: 0,
            patch_queue_task: None,
            pending_tasks: crate::bridge::TaskBag::default(),
        };
        view.reload_all(cx);
        view
    }

    /// Synchronizes local state & schedules input refresh after external settings updates
    /// (such as Reset All, Undo Reset, or Folder Sync import).
    pub fn sync_from_external_settings(&mut self, next: Settings, cx: &mut Context<Self>) {
        if self.settings != next {
            self.settings = next;
            self.instructions_dirty = false;
            self.pending_sync_inputs = true;
            cx.notify();
        }
    }

    /// Returns `true` when any Agent field has a validation/save error or Personalization overflows.
    #[must_use]
    pub fn has_error(&self, cx: &gpui_kit::App) -> bool {
        !self.field_errors.is_empty()
            || matches!(self.flash, Some((Tone::Danger, _)))
            || (self.active == SettingsSection::Mcp && self.mcp_view.read(cx).has_active_error())
            || (self.active == SettingsSection::Personalization
                && self
                    .instructions_input
                    .read(cx)
                    .value()
                    .trim()
                    .chars()
                    .count()
                    > 4_000)
    }

    /// Returns `true` when Personalization holds unpersisted edits.
    #[must_use]
    pub fn has_unsaved(&self) -> bool {
        self.active == SettingsSection::Personalization && self.instructions_dirty
    }

    pub(super) fn load_error(&self) -> Option<&str> {
        self.async_error.as_deref().or(self.block_error.as_deref())
    }

    /// Switches the active sub-page inside `SettingsGroup::Agent` and refreshes dynamic data.
    pub fn set_section(&mut self, section: SettingsSection, cx: &mut Context<Self>) {
        let changed = self.active != section;
        self.active = section;
        if changed {
            let reverted = self.has_uncommitted_drafts(cx);
            self.field_errors.clear();
            self.mcp_view
                .update(cx, |m, cx| m.reset_on_section_leave(cx));
            self.skill_confirm_delete_name = None;
            self.perm_rule_confirm_delete_id = None;
            self.rules_page = 0;
            self.skills_page = 0;
            if reverted {
                self.pending_sync_inputs = true;
                self.pending_clear_transient_inputs = true;
                self.flash = Some((
                    Tone::Neutral,
                    crate::ui::tr(cx)
                        .settings()
                        .agent_uncommitted_reverted()
                        .to_owned(),
                ));
            } else {
                self.flash = None;
            }
        }
        if section == SettingsSection::Mcp {
            self.mcp_view.update(cx, |m, cx| m.reload(cx));
        }
        self.reload_all(cx);
    }

    /// Dismisses an active MCP confirmation modal on Escape.
    pub fn dismiss_mcp_modal_if_open(&mut self, cx: &mut Context<Self>) -> bool {
        self.mcp_view
            .update(cx, |m, cx| m.dismiss_modal_if_open(cx))
    }

    /// Returns the trailing breadcrumb segment for in-place MCP sub-pages (`New` / `Detail`).
    #[must_use]
    pub fn mcp_sub_breadcrumb(&self, cx: &gpui_kit::App) -> Option<String> {
        self.mcp_view.read(cx).sub_breadcrumb(cx)
    }

    /// Counts enabled MCP servers requiring attention (auth, review, drifted tools, or error).
    #[must_use]
    pub fn mcp_attention_count(&self) -> usize {
        self.config
            .as_ref()
            .map_or(0, |c| count_mcp_attention(&c.mcp_servers))
    }

    #[cfg(any(test, feature = "test-support"))]
    #[must_use]
    pub fn is_loading(&self) -> bool {
        self.loading_async || self.loading_block
    }

    #[cfg(any(test, feature = "test-support"))]
    #[must_use]
    pub fn pending_task_count(&self) -> usize {
        self.pending_tasks.len()
            + usize::from(self.patch_queue_task.is_some())
            + usize::from(self.reload_async_task.is_some())
            + usize::from(self.reload_block_task.is_some())
    }
}

/// Counts MCP servers needing user action (for sidebar badge).
#[must_use]
pub fn count_mcp_attention(servers: &[AgentMcpServerView]) -> usize {
    servers
        .iter()
        .filter(|v| {
            v.server.enabled
                && (matches!(
                    v.status,
                    McpServerStatus::NeedsAuth
                        | McpServerStatus::NeedsReview
                        | McpServerStatus::Error { .. }
                ) || v.trust_state == Some(McpTrustState::NeedsReview))
        })
        .count()
}

impl Render for AgentSettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.pending_sync_inputs {
            self.pending_sync_inputs = false;
            self.sync_inputs_from_settings(window, cx);
        }
        let lang = crate::ui::active_language(cx);

        let mut root = v_col().w_full().gap(px(18.0)).pb(px(28.0));

        if let Some((tone, msg)) = self.flash.clone() {
            root = root.child(dismissible_banner(
                "agent-flash-dismiss",
                tone,
                msg,
                cx.listener(|this, _, _, cx| {
                    this.flash = None;
                    cx.notify();
                }),
                cx,
            ));
        }
        if self.config.is_some()
            && let Some(err) = self.load_error().map(str::to_owned)
        {
            let retry_btn = btn_secondary(
                "agent-stale-retry",
                crate::ui::tr(cx).settings().data_retry(),
            )
            .on_click(cx.listener(|this, _, _, cx| this.reload_all(cx)));
            root = root.child(alert_banner(
                Tone::Warning,
                crate::ui::tr(cx).settings().agent_stale_banner(err),
                Some(gpui_kit::IntoElement::into_any_element(retry_btn)),
                cx,
            ));
        }

        let page: gpui_kit::AnyElement = match self.active {
            SettingsSection::Agent => {
                page_defaults::render_defaults(self, lang, cx).into_any_element()
            }
            SettingsSection::Personalization => {
                page_personalization::render_personalization(self, lang, cx).into_any_element()
            }
            SettingsSection::Memory => {
                page_memory::render_memory(self, lang, cx).into_any_element()
            }
            SettingsSection::Subagents => {
                page_subagents::render_subagents(self, lang, cx).into_any_element()
            }
            SettingsSection::Tools => page_tools::render_tools(self, lang, cx).into_any_element(),
            SettingsSection::Permissions => {
                page_permissions::render_permissions(self, lang, cx).into_any_element()
            }
            SettingsSection::Mcp => self.mcp_view.clone().into_any_element(),
            SettingsSection::Skills => {
                page_skills::render_skills(self, lang, cx).into_any_element()
            }
            _ => div().into_any_element(),
        };

        root.child(page)
    }
}
