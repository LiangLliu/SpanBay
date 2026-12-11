//! Record-level actions for `AgentSettingsView`: trusted folders, tool policies,
//! permission rules, safety rules, shell env passthrough, and skills.

use gpui_kit::{Context, PathPromptOptions, SharedString, Window};
use spanbay_desktop::core::app::{
    agent_folder_trust_revoke_impl, agent_folder_trust_set_impl, agent_permission_rule_delete_impl,
    agent_tool_policy_set_impl,
};
use spanbay_desktop::core::model::agent::permissions::PermissionAction;

use crate::ui::Tone;

use super::AgentSettingsView;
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
        let id = self.pending_tasks.alloc_id();
        let task = cx.spawn(async move |weak, cx| {
            if let Ok(Ok(Some(paths))) = rx.await
                && let Some(dir) = paths.into_iter().next()
            {
                let path_str = dir.to_string_lossy().into_owned();
                let _ = weak.update(cx, |this, cx| this.trust_folder(path_str, cx));
            }
            let _ = weak.update(cx, |this, _| {
                this.pending_tasks.complete(id);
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
}
