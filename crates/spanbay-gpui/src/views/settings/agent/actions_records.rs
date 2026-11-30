//! Record-level actions for `AgentSettingsView`: trusted folders, tool policies,
//! permission rules, safety rules, shell env passthrough, MCP servers, and skills.

use gpui_kit::{
    AppContext as _, Context, ParentElement as _, PathPromptOptions, SharedString, Window, px,
};
use spanbay_desktop::core::agent::model::AgentMcpServer;
use spanbay_desktop::core::agent::permissions::PermissionAction;
use spanbay_desktop::core::app::{
    agent_folder_trust_revoke_impl, agent_folder_trust_set_impl, agent_mcp_server_delete_impl,
    agent_mcp_server_log_impl, agent_mcp_server_restart_impl, agent_mcp_server_save_impl,
    agent_mcp_tool_review_impl, agent_permission_rule_delete_impl, agent_tool_policy_set_impl,
};

use crate::ui::{Tone, WindowExt as _};

use super::mcp_sheet::McpSheet;
use super::{AgentSettingsView, McpRowConfirm};
impl AgentSettingsView {
    // ── Trusted Folders (Memory) ─────────────────────────────────────────────

    pub(super) fn pick_and_trust_folder(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(SharedString::from(
                crate::ui::tr(cx)
                    .settings()
                    .actions_records_choose_a_project_folder_to(),
            )),
        });
        let id = self.alloc_task_id();
        let task = cx.spawn(async move |weak, cx| {
            if let Ok(Ok(Some(paths))) = rx.await
                && let Some(dir) = paths.into_iter().next()
            {
                let path_str = dir.to_string_lossy().into_owned();
                let _ = weak.update(cx, |this, cx| this.trust_folder(path_str, cx));
            }
            let _ = weak.update(cx, |this, _| {
                this.pending_tasks.remove(&id);
            });
        });
        self.pending_tasks.insert(id, task);
    }

    pub(super) fn trust_folder(&mut self, path: String, cx: &mut Context<Self>) {
        let display = path.clone();
        self.run_blocking(
            cx,
            move |state| agent_folder_trust_set_impl(state, &path, true),
            move |this, res, cx| match res {
                Ok(_) => {
                    this.flash = Some((
                        Tone::Success,
                        crate::ui::tr(cx)
                            .settings()
                            .actions_records_trusted(display),
                    ));
                    this.reload_all(cx);
                }
                Err(err) => {
                    this.flash = Some((Tone::Danger, err.message().to_owned()));
                    cx.notify();
                }
            },
        );
    }

    pub(super) fn revoke_folder_trust(&mut self, path: String, cx: &mut Context<Self>) {
        let display = path.clone();
        self.run_blocking(
            cx,
            move |state| agent_folder_trust_revoke_impl(state, &path),
            move |this, res, cx| match res {
                Ok(_) => {
                    this.flash = Some((
                        Tone::Warning,
                        crate::ui::tr(cx)
                            .settings()
                            .actions_records_revoked_trust_for(display),
                    ));
                    this.reload_all(cx);
                }
                Err(err) => {
                    this.flash = Some((Tone::Danger, err.message().to_owned()));
                    cx.notify();
                }
            },
        );
    }

    // ── Tool Policies ────────────────────────────────────────────────────────

    pub(super) fn set_tool_policy(
        &mut self,
        tool_key: String,
        action: Option<PermissionAction>,
        cx: &mut Context<Self>,
    ) {
        self.run_blocking(
            cx,
            move |state| agent_tool_policy_set_impl(state, &tool_key, action),
            |this, res, cx| match res {
                Ok(_) => this.reload_all(cx),
                Err(err) => {
                    this.flash = Some((Tone::Danger, err.message().to_owned()));
                    cx.notify();
                }
            },
        );
    }

    // ── Permissions, Safety Rules & Shell Env ────────────────────────────────

    pub(super) fn delete_permission_rule(&mut self, rule_id: String, cx: &mut Context<Self>) {
        self.run_blocking(
            cx,
            move |state| agent_permission_rule_delete_impl(state, &rule_id),
            |this, res, cx| match res {
                Ok(_) => {
                    this.perm_rule_confirm_delete_id = None;
                    this.reload_all(cx);
                }
                Err(err) => {
                    this.flash = Some((Tone::Danger, err.message().to_owned()));
                    cx.notify();
                }
            },
        );
    }

    pub(super) fn add_blocked_command(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pat = self.blocked_cmd_input.read(cx).value().trim().to_owned();
        if pat.is_empty() {
            return;
        }
        let s = crate::ui::tr(cx).settings();
        if pat.chars().count() > 200 || pat.chars().any(char::is_control) {
            self.field_errors.insert(
                "blocked_commands",
                s.actions_records_err_rule_length().to_owned(),
            );
            cx.notify();
            return;
        }
        if self.settings.ai.agent.blocked_commands.contains(&pat) {
            self.field_errors.insert(
                "blocked_commands",
                s.actions_records_err_rule_duplicate().to_owned(),
            );
            cx.notify();
            return;
        }
        let input = self.blocked_cmd_input.clone();
        let win_h = window.window_handle();
        let expected = pat.clone();
        self.mutate_ai_from_store(
            Some("blocked_commands"),
            move |current| {
                let mut list = current.ai.agent.blocked_commands.clone();
                if list.contains(&pat) {
                    return Ok(None);
                }
                list.push(pat);
                Ok(Some(
                    serde_json::json!({ "agent": { "blocked_commands": list } }),
                ))
            },
            move |_, _, cx| {
                let _ = win_h.update(cx, |_, w, cx| {
                    input.update(cx, |i, cx| {
                        if i.value().trim() == expected {
                            i.set_value("", w, cx);
                        }
                    });
                });
            },
            cx,
        );
    }

    pub(super) fn remove_blocked_command(&mut self, pattern: &str, cx: &mut Context<Self>) {
        let pat = pattern.to_owned();
        self.mutate_ai_from_store(
            Some("blocked_commands"),
            move |current| {
                let list: Vec<String> = current
                    .ai
                    .agent
                    .blocked_commands
                    .iter()
                    .filter(|p| p.as_str() != pat)
                    .cloned()
                    .collect();
                if list.len() == current.ai.agent.blocked_commands.len() {
                    return Ok(None);
                }
                Ok(Some(
                    serde_json::json!({ "agent": { "blocked_commands": list } }),
                ))
            },
            |_, _, _| {},
            cx,
        );
    }

    pub(super) fn add_shell_env(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.env_pass_input.read(cx).value().trim().to_owned();
        if name.is_empty() {
            return;
        }
        let s = crate::ui::tr(cx).settings();
        if name.chars().count() > 200
            || name.contains('=')
            || name.chars().any(|c| c.is_whitespace() || c.is_control())
        {
            self.field_errors.insert(
                "shell_env_passthrough",
                s.actions_records_err_env_name().to_owned(),
            );
            cx.notify();
            return;
        }
        if self.settings.ai.agent.shell_env_passthrough.contains(&name) {
            self.field_errors.insert(
                "shell_env_passthrough",
                s.actions_records_err_env_duplicate().to_owned(),
            );
            cx.notify();
            return;
        }
        let input = self.env_pass_input.clone();
        let win_h = window.window_handle();
        let expected = name.clone();
        self.mutate_ai_from_store(
            Some("shell_env_passthrough"),
            move |current| {
                let mut list = current.ai.agent.shell_env_passthrough.clone();
                if list.contains(&name) {
                    return Ok(None);
                }
                list.push(name);
                Ok(Some(
                    serde_json::json!({ "agent": { "shell_env_passthrough": list } }),
                ))
            },
            move |_, _, cx| {
                let _ = win_h.update(cx, |_, w, cx| {
                    input.update(cx, |i, cx| {
                        if i.value().trim() == expected {
                            i.set_value("", w, cx);
                        }
                    });
                });
            },
            cx,
        );
    }

    pub(super) fn remove_shell_env(&mut self, name: &str, cx: &mut Context<Self>) {
        let key = name.to_owned();
        self.mutate_ai_from_store(
            Some("shell_env_passthrough"),
            move |current| {
                let list: Vec<String> = current
                    .ai
                    .agent
                    .shell_env_passthrough
                    .iter()
                    .filter(|n| n.as_str() != key)
                    .cloned()
                    .collect();
                if list.len() == current.ai.agent.shell_env_passthrough.len() {
                    return Ok(None);
                }
                Ok(Some(
                    serde_json::json!({ "agent": { "shell_env_passthrough": list } }),
                ))
            },
            |_, _, _| {},
            cx,
        );
    }

    // ── MCP Servers ──────────────────────────────────────────────────────────

    pub(super) fn open_mcp_add_sheet(window: &mut Window, cx: &mut Context<Self>) {
        let parent = cx.entity().clone();
        let sheet_ent = cx.new(|cx| McpSheet::for_new(parent, window, cx));
        Self::present_mcp_sheet(sheet_ent, window, cx);
    }

    pub(super) fn open_mcp_edit_sheet(
        &mut self,
        server: AgentMcpServer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let parent = cx.entity().clone();
        let timeout_s = self
            .settings
            .ai
            .agent
            .mcp_call_timeout_s
            .get(&server.id)
            .copied();
        let sheet_ent = cx.new(|cx| McpSheet::for_edit(parent, server, timeout_s, window, cx));
        Self::present_mcp_sheet(sheet_ent, window, cx);
    }

    pub(super) fn open_mcp_json_sheet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let parent = cx.entity().clone();
        let existing: Vec<AgentMcpServer> = self
            .config
            .as_ref()
            .map(|c| c.mcp_servers.iter().map(|v| v.server.clone()).collect())
            .unwrap_or_default();
        let sheet_ent = cx.new(|cx| McpSheet::for_json(parent, existing, window, cx));
        Self::present_mcp_sheet(sheet_ent, window, cx);
    }

    fn present_mcp_sheet(
        drawer: gpui_kit::Entity<McpSheet>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.open_sheet(cx, move |sheet, w, cx| {
            let title = drawer.read(cx).sheet_title(cx);
            let sheet_w =
                crate::ui::responsive_sheet_width(560.0, f32::from(w.viewport_size().width));
            sheet
                .size(px(sheet_w))
                .resizable(true)
                .title(title)
                .child(drawer.clone())
        });
    }

    pub(super) fn toggle_mcp_enabled(
        &mut self,
        mut server: AgentMcpServer,
        enabled: bool,
        confirmed: bool,
        cx: &mut Context<Self>,
    ) {
        server.enabled = enabled;
        let sid = server.id.clone();
        self.run_blocking(
            cx,
            move |state| agent_mcp_server_save_impl(state, server, confirmed),
            move |this, res, cx| match res {
                Ok(_) => {
                    this.mcp_row_confirm = None;
                    this.reload_all(cx);
                }
                Err(spanbay_desktop::core::error::AppError::ConfirmationRequired { .. }) => {
                    this.mcp_row_confirm = Some(McpRowConfirm::Start(sid));
                    cx.notify();
                }
                Err(err) => {
                    this.flash = Some((Tone::Danger, err.message().to_owned()));
                    cx.notify();
                }
            },
        );
    }

    pub(super) fn review_mcp_server(&mut self, server_id: String, cx: &mut Context<Self>) {
        self.run_blocking(
            cx,
            move |state| agent_mcp_tool_review_impl(state, &server_id, &[]),
            move |this, res, cx| match res {
                Ok(v) => {
                    this.mcp_row_confirm = None;
                    this.flash = Some((
                        Tone::Success,
                        crate::ui::tr(cx)
                            .settings()
                            .actions_records_updated_trust_for(v.server.name),
                    ));
                    this.reload_all(cx);
                }
                Err(err) => {
                    this.flash = Some((Tone::Danger, err.message().to_owned()));
                    cx.notify();
                }
            },
        );
    }

    pub(super) fn restart_mcp_server(&mut self, server_id: String, cx: &mut Context<Self>) {
        self.mcp_restarting_id = Some(server_id.clone());
        cx.notify();
        self.run_async(
            cx,
            move |state| async move { agent_mcp_server_restart_impl(&state, &server_id).await },
            |this, res, cx| {
                this.mcp_restarting_id = None;
                if let Err(err) = res {
                    this.flash = Some((Tone::Danger, err.message().to_owned()));
                }
                this.reload_all(cx);
            },
        );
    }

    pub(super) fn delete_mcp_server(&mut self, server_id: String, cx: &mut Context<Self>) {
        self.run_blocking(
            cx,
            move |state| agent_mcp_server_delete_impl(state, &server_id),
            move |this, res, cx| {
                this.mcp_row_confirm = None;
                match res {
                    Ok(_) => {
                        this.flash = Some((
                            Tone::Warning,
                            crate::ui::tr(cx)
                                .settings()
                                .actions_records_mcp_server_deleted()
                                .to_owned(),
                        ));
                        this.reload_all(cx);
                    }
                    Err(err) => {
                        this.flash = Some((Tone::Danger, err.message().to_owned()));
                        cx.notify();
                    }
                }
            },
        );
    }

    pub(super) fn toggle_mcp_log(&mut self, server_id: String, cx: &mut Context<Self>) {
        if self.mcp_log_open_id.as_deref() == Some(server_id.as_str()) {
            self.mcp_log_open_id = None;
            cx.notify();
            return;
        }
        self.mcp_log_open_id = Some(server_id.clone());
        self.refresh_mcp_log(server_id, cx);
    }

    pub(super) fn refresh_mcp_log(&mut self, server_id: String, cx: &mut Context<Self>) {
        let sid = server_id.clone();
        self.run_blocking(
            cx,
            move |state| agent_mcp_server_log_impl(state, &server_id),
            move |this, res, cx| match res {
                Ok(lines) => {
                    this.mcp_logs.insert(sid, lines);
                    cx.notify();
                }
                Err(err) => {
                    this.flash = Some((Tone::Danger, err.message().to_owned()));
                    cx.notify();
                }
            },
        );
    }
}
