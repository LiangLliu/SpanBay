//! Core actions and async/blocking task orchestration for `McpSettingsView`.

use gpui_kit::{Context, Window};
use spanbay_desktop::core::agent::mcp::McpServerStatus;
use spanbay_desktop::core::agent::model::AgentMcpServer;
use spanbay_desktop::core::agent::permissions::PermissionAction;
use spanbay_desktop::core::app::{
    AppState, agent_mcp_server_delete_impl, agent_mcp_server_list_impl, agent_mcp_server_log_impl,
    agent_mcp_server_restart_impl, agent_mcp_server_save_impl, agent_mcp_server_test_impl,
    agent_mcp_tool_review_impl, agent_tool_entries_impl, agent_tool_policy_set_impl,
    ai_config_get_impl, settings_get_impl, settings_update_impl,
};
use spanbay_desktop::core::error::AppError;
use spanbay_desktop::core::model::settings::SettingsSection as CoreSection;
use spanbay_desktop::state::{
    McpEditMode, McpModal, McpPageRoute, export_redacted_mcp_json, parse_mcp_detail_json,
    parse_mcp_editor_json, stdio_confirm_info,
};

use super::form_state::format_mcp_json_error;
use super::{BatchSaveEntry, McpSettingsView, PendingStdioSave};
use crate::ui::Tone;
enum BatchStep {
    Done,
    NeedsConfirm {
        index: usize,
    },
    Failed {
        name: String,
        saved_so_far: usize,
        message: String,
    },
}

impl McpSettingsView {
    pub(super) fn run_blocking<T, Work, Done>(
        &mut self,
        cx: &mut Context<Self>,
        work: Work,
        done: Done,
    ) where
        T: Send + 'static,
        Work: FnOnce(&AppState) -> T + Send + 'static,
        Done: FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    {
        self.pending_tasks.spawn_blocking(cx, work, done);
    }

    pub(super) fn run_async<T, Fut, Work, Done>(
        &mut self,
        cx: &mut Context<Self>,
        work: Work,
        done: Done,
    ) where
        T: Send + 'static,
        Fut: Future<Output = T> + Send + 'static,
        Work: FnOnce(AppState) -> Fut + Send + 'static,
        Done: FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    {
        self.pending_tasks.spawn_async(cx, work, done);
    }

    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.loading = true;
        self.run_blocking(
            cx,
            |state| {
                let servers = agent_mcp_server_list_impl(state)?;
                let timeouts = settings_get_impl(state).ai.agent.mcp_call_timeout_s;
                Ok::<_, AppError>((servers, timeouts))
            },
            |this, res, cx| {
                this.loading = false;
                match res {
                    Ok((servers, timeouts)) => {
                        this.servers = servers;
                        this.timeouts = timeouts;
                        this.load_error = None;
                        if let McpPageRoute::Detail(id) = &this.route
                            && !this.servers.iter().any(|s| s.server.id == *id)
                        {
                            this.route = McpPageRoute::List;
                        }
                        this.sync_parent_attention(cx);
                    }
                    Err(err) => {
                        this.load_error = Some(err.message().to_owned());
                    }
                }
                cx.notify();
            },
        );
        self.run_async(
            cx,
            |state| async move {
                let cfg = ai_config_get_impl(&state).await?;
                let tools = agent_tool_entries_impl(&state, None).await?;
                Ok::<_, AppError>((cfg.tool_policies, tools))
            },
            |this, res, cx| {
                if let Ok((policies, tools)) = res {
                    this.tool_policies = policies
                        .into_iter()
                        .map(|p| (p.tool_key, p.policy))
                        .collect();
                    this.tools = tools;
                    if let McpPageRoute::Detail(sid) = &this.route {
                        let prefix = format!("mcp:{sid}:");
                        let count = this
                            .tools
                            .iter()
                            .filter(|t| {
                                t.info
                                    .policy_key
                                    .as_deref()
                                    .is_some_and(|k| k.starts_with(&prefix))
                            })
                            .count();
                        this.tools_page = this.tools_page.min(count.div_ceil(50).saturating_sub(1));
                    }
                    cx.notify();
                }
            },
        );
    }

    // ── Save & Confirmation ──────────────────────────────────────────────────

    pub fn submit_save(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        match self.edit_mode {
            McpEditMode::Form => match self.build_server_from_form(cx) {
                Ok((server, timeout_s)) => {
                    self.field_errors.clear();
                    let entry = BatchSaveEntry {
                        was_new: server.id.is_empty(),
                        server,
                        timeout_s,
                        clear_missing_timeout: true,
                        confirmed: false,
                    };
                    self.save_entries_from(vec![entry], 0, cx);
                }
                Err(errs) => {
                    self.field_errors = errs;
                    cx.notify();
                }
            },
            McpEditMode::Json => {
                let raw = self.json_input.read(cx).value().to_string();
                let existing: Vec<AgentMcpServer> =
                    self.servers.iter().map(|v| v.server.clone()).collect();
                if let McpPageRoute::Detail(open_id) = &self.route {
                    let Some(open_srv) = self
                        .servers
                        .iter()
                        .find(|v| v.server.id == *open_id)
                        .map(|v| v.server.clone())
                    else {
                        return;
                    };
                    match parse_mcp_detail_json(&raw, &open_srv, &existing, &self.json_secret_masks)
                    {
                        Ok(entry) => {
                            self.json_error = None;
                            self.save_entries_from(
                                vec![BatchSaveEntry {
                                    was_new: false,
                                    server: entry.server,
                                    timeout_s: entry.timeout_s,
                                    clear_missing_timeout: true,
                                    confirmed: false,
                                }],
                                0,
                                cx,
                            );
                        }
                        Err(err) => {
                            self.json_error = Some(format_mcp_json_error(&raw, err.message(), cx));
                            cx.notify();
                        }
                    }
                } else {
                    match parse_mcp_editor_json(&raw, &existing, true) {
                        Ok(parsed) => {
                            self.json_error = None;
                            let entries: Vec<BatchSaveEntry> = parsed
                                .entries
                                .into_iter()
                                .map(|e| BatchSaveEntry {
                                    was_new: e.server.id.is_empty(),
                                    server: e.server,
                                    timeout_s: e.timeout_s,
                                    clear_missing_timeout: false,
                                    confirmed: false,
                                })
                                .collect();
                            self.save_entries_from(entries, 0, cx);
                        }
                        Err(err) => {
                            self.json_error = Some(format_mcp_json_error(&raw, err.message(), cx));
                            cx.notify();
                        }
                    }
                }
            }
        }
    }

    fn save_entries_from(
        &mut self,
        entries: Vec<BatchSaveEntry>,
        start_index: usize,
        cx: &mut Context<Self>,
    ) {
        self.saving = true;
        cx.notify();
        let work_entries = entries.clone();
        self.run_blocking(
            cx,
            move |state| {
                for (idx, entry) in work_entries.into_iter().enumerate().skip(start_index) {
                    match agent_mcp_server_save_impl(state, entry.server.clone(), entry.confirmed) {
                        Ok(saved) => {
                            if (entry.clear_missing_timeout || entry.timeout_s.is_some())
                                && let Err(err) =
                                    apply_timeout_override(state, &saved.id, entry.timeout_s)
                            {
                                return BatchStep::Failed {
                                    name: entry.server.name,
                                    saved_so_far: idx,
                                    message: err.message().to_owned(),
                                };
                            }
                        }
                        Err(AppError::ConfirmationRequired { .. }) => {
                            return BatchStep::NeedsConfirm { index: idx };
                        }
                        Err(err) => {
                            return BatchStep::Failed {
                                name: entry.server.name,
                                saved_so_far: idx,
                                message: err.message().to_owned(),
                            };
                        }
                    }
                }
                BatchStep::Done
            },
            move |this, step, cx| {
                this.saving = false;
                match step {
                    BatchStep::Done => {
                        this.modal = None;
                        this.pending_stdio_save = None;
                        let n = entries.len();
                        let all_new_disabled =
                            n > 0 && entries.iter().all(|e| e.was_new && !e.server.enabled);
                        let s = crate::ui::tr(cx).settings();
                        let msg = if all_new_disabled {
                            s.mcp_imported_json_disabled(n)
                        } else if n == 1
                            && let Some(only) = entries.first()
                        {
                            s.mcp_saved_server(only.server.name.clone())
                        } else {
                            s.mcp_saved_json_count(n)
                        };
                        this.flash = Some((Tone::Success, msg));
                        this.route = McpPageRoute::List;
                        this.notify_parent(cx);
                        this.reload(cx);
                    }
                    BatchStep::NeedsConfirm { index } => {
                        if let Some(entry) = entries.get(index)
                            && let Some(info) = stdio_confirm_info(&entry.server)
                        {
                            this.pending_stdio_save = Some(PendingStdioSave::Entries {
                                entries,
                                next_index: index,
                            });
                            this.modal = Some(McpModal::StdioConfirm(info));
                        }
                        cx.notify();
                    }
                    BatchStep::Failed {
                        name,
                        saved_so_far,
                        message,
                    } => {
                        let total = entries.len();
                        let msg = if saved_so_far > 0 {
                            format!("{name} ({saved_so_far}/{total}): {message}")
                        } else if total > 1 {
                            format!("{name}: {message}")
                        } else {
                            message
                        };
                        this.flash = Some((Tone::Danger, msg));
                        if saved_so_far > 0 {
                            this.reload(cx);
                        } else {
                            cx.notify();
                        }
                    }
                }
            },
        );
    }

    pub fn confirm_pending_stdio_save(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(pending) = self.pending_stdio_save.take() else {
            self.modal = None;
            cx.notify();
            return;
        };
        self.modal = None;
        match pending {
            PendingStdioSave::Entries {
                mut entries,
                next_index,
            } => {
                if let Some(entry) = entries.get_mut(next_index) {
                    entry.confirmed = true;
                    self.save_entries_from(entries, next_index, cx);
                } else {
                    cx.notify();
                }
            }
            PendingStdioSave::ToggleEnable { server } => {
                self.save_toggle_enabled(server, true, cx);
            }
        }
    }

    pub fn toggle_server_enabled(
        &mut self,
        mut server: AgentMcpServer,
        enabled: bool,
        cx: &mut Context<Self>,
    ) {
        server.enabled = enabled;
        self.save_toggle_enabled(server, false, cx);
    }

    fn save_toggle_enabled(
        &mut self,
        server: AgentMcpServer,
        confirmed: bool,
        cx: &mut Context<Self>,
    ) {
        let srv_retry = server.clone();
        self.run_blocking(
            cx,
            move |state| agent_mcp_server_save_impl(state, server, confirmed),
            move |this, res, cx| match res {
                Ok(_) => this.reload(cx),
                Err(AppError::ConfirmationRequired { .. }) => {
                    if let Some(info) = stdio_confirm_info(&srv_retry) {
                        this.pending_stdio_save =
                            Some(PendingStdioSave::ToggleEnable { server: srv_retry });
                        this.modal = Some(McpModal::StdioConfirm(info));
                    }
                    cx.notify();
                }
                Err(err) => {
                    this.flash = Some((Tone::Danger, err.message().to_owned()));
                    cx.notify();
                }
            },
        );
    }

    // ── Tools, Logs, Delete, Export ──────────────────────────────────────────

    pub fn test_and_discover_tools(&mut self, server_id: String, cx: &mut Context<Self>) {
        let Some(sv) = self
            .servers
            .iter()
            .find(|s| s.server.id == server_id)
            .cloned()
        else {
            return;
        };
        self.testing_id = Some(server_id.clone());
        self.test_error = None;
        cx.notify();
        let can_restart = sv.server.enabled && !matches!(sv.status, McpServerStatus::NeedsReview);
        let server_clone = sv.server.clone();
        self.run_async(
            cx,
            move |state| async move {
                if can_restart {
                    agent_mcp_server_restart_impl(&state, &server_id)
                        .await
                        .map(|dto| match dto.status {
                            McpServerStatus::Error { message } => Err(message),
                            _ => Ok(()),
                        })
                } else {
                    agent_mcp_server_test_impl(&state, server_clone)
                        .await
                        .map(|r| {
                            if r.ok {
                                Ok(())
                            } else {
                                Err(r.error.unwrap_or_default())
                            }
                        })
                }
            },
            |this, res, cx| {
                let sid = this.testing_id.take();
                match res {
                    Ok(Ok(())) => this.test_error = None,
                    Ok(Err(msg)) if !msg.is_empty() => this.test_error = Some(msg),
                    Ok(Err(_)) => {}
                    Err(err) => this.test_error = Some(err.message().to_owned()),
                }
                if let Some(id) = sid {
                    this.refresh_logs(id, cx);
                }
                this.reload(cx);
            },
        );
    }

    pub fn approve_server_tools(&mut self, server_id: String, cx: &mut Context<Self>) {
        let prefix = format!("mcp:{server_id}:");
        let enabled_tools: Vec<String> = self
            .tools
            .iter()
            .filter_map(|t| {
                let key = t.info.policy_key.as_deref()?;
                let short = key.strip_prefix(&prefix)?;
                let denied = self.tool_policies.get(key).copied() == Some(PermissionAction::Block);
                (!denied).then(|| short.to_owned())
            })
            .collect();
        self.run_blocking(
            cx,
            move |state| agent_mcp_tool_review_impl(state, &server_id, &enabled_tools),
            |this, res, cx| match res {
                Ok(sv) => {
                    this.flash = Some((
                        Tone::Success,
                        crate::ui::tr(cx)
                            .settings()
                            .mcp_approved_tools(sv.server.name),
                    ));
                    this.reload(cx);
                }
                Err(err) => {
                    this.flash = Some((Tone::Danger, err.message().to_owned()));
                    cx.notify();
                }
            },
        );
    }

    pub fn toggle_tool_enabled(
        &mut self,
        policy_key: String,
        enabled: bool,
        cx: &mut Context<Self>,
    ) {
        let action = (!enabled).then_some(PermissionAction::Block);
        self.run_blocking(
            cx,
            move |state| agent_tool_policy_set_impl(state, &policy_key, action),
            |this, res, cx| match res {
                Ok(_) => this.reload(cx),
                Err(err) => {
                    this.flash = Some((Tone::Danger, err.message().to_owned()));
                    cx.notify();
                }
            },
        );
    }

    pub(super) fn toggle_logs(&mut self, server_id: String, cx: &mut Context<Self>) {
        self.logs_open = !self.logs_open;
        if self.logs_open {
            self.refresh_logs(server_id, cx);
        } else {
            cx.notify();
        }
    }

    pub(super) fn refresh_logs(&mut self, server_id: String, cx: &mut Context<Self>) {
        let sid = server_id.clone();
        self.run_blocking(
            cx,
            move |state| agent_mcp_server_log_impl(state, &server_id),
            move |this, res, cx| {
                if let Ok(lines) = res {
                    if let McpPageRoute::Detail(cur) = &this.route
                        && cur == &sid
                    {
                        this.logs_page = this
                            .logs_page
                            .min(lines.len().div_ceil(100).saturating_sub(1));
                    }
                    this.logs.insert(sid, lines);
                    cx.notify();
                }
            },
        );
    }

    pub fn request_delete(
        &mut self,
        server_id: String,
        server_name: String,
        cx: &mut Context<Self>,
    ) {
        self.modal = Some(McpModal::DeleteConfirm {
            server_id,
            server_name,
        });
        cx.notify();
    }

    pub fn confirm_delete(&mut self, server_id: String, cx: &mut Context<Self>) {
        self.modal = None;
        self.run_blocking(
            cx,
            move |state| agent_mcp_server_delete_impl(state, &server_id),
            |this, res, cx| match res {
                Ok(_) => {
                    this.route = McpPageRoute::List;
                    this.notify_parent(cx);
                    this.flash = Some((
                        Tone::Warning,
                        crate::ui::tr(cx).settings().mcp_deleted_server().to_owned(),
                    ));
                    this.reload(cx);
                }
                Err(err) => {
                    this.flash = Some((Tone::Danger, err.message().to_owned()));
                    cx.notify();
                }
            },
        );
    }

    pub fn export_redacted_json(&mut self, cx: &mut Context<Self>) {
        let servers: Vec<AgentMcpServer> = self.servers.iter().map(|v| v.server.clone()).collect();
        let text = export_redacted_mcp_json(&servers, &self.timeouts);
        let s = crate::ui::tr(cx).settings();
        self.flash = Some(
            match spanbay_desktop::services::clipboard::set_text(&text) {
                Ok(()) => (Tone::Success, s.mcp_exported_json().to_owned()),
                Err(_) => (Tone::Danger, s.mcp_export_failed().to_owned()),
            },
        );
        cx.notify();
    }
}

fn apply_timeout_override(
    state: &AppState,
    server_id: &str,
    timeout_s: Option<u32>,
) -> Result<(), AppError> {
    let current = settings_get_impl(state)
        .ai
        .agent
        .mcp_call_timeout_s
        .get(server_id)
        .copied();
    if current == timeout_s {
        return Ok(());
    }
    // `settings_update_impl` uses RFC 7396 merge patch: send `null` to remove a key.
    let val = timeout_s.map_or(serde_json::Value::Null, serde_json::Value::from);
    settings_update_impl(
        state,
        CoreSection::Ai,
        &serde_json::json!({ "agent": { "mcp_call_timeout_s": { server_id: val } } }),
    )?;
    Ok(())
}
