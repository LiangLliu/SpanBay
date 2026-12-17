//! Record-level actions for `AgentSettingsView`: trusted folders, tool policies,
//! permission rules, safety rules, shell env passthrough, and skills.

use gpui_kit::{Context, Entity, Window};
use spanbay_desktop::core::app::{
    agent_folder_trust_revoke, agent_folder_trust_set, agent_permission_rule_delete,
    agent_tool_policy_set,
};
use spanbay_desktop::core::model::agent::permissions::PermissionAction;
use spanbay_desktop::core::model::settings::Settings;

use crate::ui::{InputState, Tone};

use super::AgentSettingsView;

impl AgentSettingsView {
    // Trusted Folders (Memory)

    pub(super) fn pick_and_trust_folder(&mut self, cx: &mut Context<Self>) {
        let title = crate::ui::tr(cx)
            .settings()
            .actions_records_choose_a_project_folder_to()
            .to_owned();
        crate::ui::prompt_pick_folder(cx, Some(title), |this, dir, cx| {
            this.trust_folder(dir.to_string_lossy().into_owned(), cx);
        });
    }

    pub(super) fn trust_folder(&mut self, path: String, cx: &mut Context<Self>) {
        let display = path.clone();
        self.pending_tasks.spawn_blocking(
            cx,
            move |state| agent_folder_trust_set(state, &path, true),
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
        self.pending_tasks.spawn_blocking(
            cx,
            move |state| agent_folder_trust_revoke(state, &path),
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

    // Tool Policies

    pub(super) fn set_tool_policy(
        &mut self,
        tool_key: String,
        action: Option<PermissionAction>,
        cx: &mut Context<Self>,
    ) {
        self.pending_tasks.spawn_blocking(
            cx,
            move |state| agent_tool_policy_set(state, &tool_key, action),
            |this, res, cx| match res {
                Ok(_) => this.reload_all(cx),
                Err(err) => {
                    this.flash = Some((Tone::Danger, err.message().to_owned()));
                    cx.notify();
                }
            },
        );
    }

    // Permissions, Safety Rules & Shell Env

    pub(super) fn delete_permission_rule(&mut self, rule_id: String, cx: &mut Context<Self>) {
        self.pending_tasks.spawn_blocking(
            cx,
            move |state| agent_permission_rule_delete(state, &rule_id),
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

    fn add_agent_list_item(
        &mut self,
        field_key: &'static str,
        input: Entity<InputState>,
        (invalid_err, dup_err): (Option<&'static str>, &'static str),
        get_list: fn(&Settings) -> &Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let val = input.read(cx).value().trim().to_owned();
        if val.is_empty() {
            return;
        }
        if let Some(msg) = invalid_err {
            self.field_errors.insert(field_key, msg.to_owned());
            cx.notify();
            return;
        }
        if get_list(&self.settings).contains(&val) {
            self.field_errors.insert(field_key, dup_err.to_owned());
            cx.notify();
            return;
        }
        let win_h = window.window_handle();
        let expected = val.clone();
        self.mutate_ai_from_store(
            Some(field_key),
            move |current| {
                let mut list = get_list(current).clone();
                if list.contains(&val) {
                    return Ok(None);
                }
                list.push(val);
                Ok(Some(serde_json::json!({ "agent": { field_key: list } })))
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

    fn remove_agent_list_item(
        &mut self,
        field_key: &'static str,
        item: &str,
        get_list: fn(&Settings) -> &Vec<String>,
        cx: &mut Context<Self>,
    ) {
        let target = item.to_owned();
        self.mutate_ai_from_store(
            Some(field_key),
            move |current| {
                let cur = get_list(current);
                let list: Vec<String> = cur
                    .iter()
                    .filter(|v| v.as_str() != target)
                    .cloned()
                    .collect();
                if list.len() == cur.len() {
                    return Ok(None);
                }
                Ok(Some(serde_json::json!({ "agent": { field_key: list } })))
            },
            |_, _, _| {},
            cx,
        );
    }

    pub(super) fn add_blocked_command(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pat = self.blocked_cmd_input.read(cx).value().trim().to_owned();
        let s = crate::ui::tr(cx).settings();
        let invalid = (pat.chars().count() > 200 || pat.chars().any(char::is_control))
            .then(|| s.actions_records_err_rule_length());
        let dup = s.actions_records_err_rule_duplicate();
        let input = self.blocked_cmd_input.clone();
        self.add_agent_list_item(
            "blocked_commands",
            input,
            (invalid, dup),
            |st| &st.ai.agent.blocked_commands,
            window,
            cx,
        );
    }

    pub(super) fn remove_blocked_command(&mut self, pattern: &str, cx: &mut Context<Self>) {
        self.remove_agent_list_item(
            "blocked_commands",
            pattern,
            |st| &st.ai.agent.blocked_commands,
            cx,
        );
    }

    pub(super) fn add_shell_env(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.env_pass_input.read(cx).value().trim().to_owned();
        let s = crate::ui::tr(cx).settings();
        let invalid = (name.chars().count() > 200
            || name.contains('=')
            || name.chars().any(|c| c.is_whitespace() || c.is_control()))
        .then(|| s.actions_records_err_env_name());
        let dup = s.actions_records_err_env_duplicate();
        let input = self.env_pass_input.clone();
        self.add_agent_list_item(
            "shell_env_passthrough",
            input,
            (invalid, dup),
            |st| &st.ai.agent.shell_env_passthrough,
            window,
            cx,
        );
    }

    pub(super) fn remove_shell_env(&mut self, name: &str, cx: &mut Context<Self>) {
        self.remove_agent_list_item(
            "shell_env_passthrough",
            name,
            |st| &st.ai.agent.shell_env_passthrough,
            cx,
        );
    }
}
