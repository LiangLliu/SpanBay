//! The permission screens' data: per-tool settings, saved permission rules and the safety rules
//! (pinned defaults plus the user's add-only extras).
//!
//! Single responsibility: store-backed reads and edits for Settings › AI › Tools. The decision
//! itself is `agent::permissions`; the run reads these tables per call.

use std::path::Path;

use serde::{Deserialize, Serialize};

use spanbay_agent::agent::permissions::{NO_TOOL_ALLOW, PINNED_RULES};
use spanbay_app_state::AppState;
use spanbay_base::error::AppError;
use spanbay_model::agent::AgentToolPolicy;
use spanbay_model::agent::permissions::{PermissionAction, PermissionRule};
use spanbay_store::agent;

/// One safety rule as the settings page lists it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlockedRule {
    /// Stable id of the rule (`pinned:<id>` or `command:<pattern>`).
    pub id: String,
    /// The rule in words: the command pattern that is refused.
    pub summary: String,
    /// A pinned default (read-only in Settings, never removable) or one of the user's extras.
    pub pinned: bool,
}

/// The global per-tool policies, by tool key.
///
/// # Errors
/// A storage failure.
pub fn agent_tool_policy_list_impl(state: &AppState) -> Result<Vec<AgentToolPolicy>, AppError> {
    Ok(agent::list_tool_policy(&*state.db().conn()?)?)
}

/// Sets the policy of `tool_key`, or removes it (`None`: back to the permission mode's default,
/// which stores nothing); returns what is stored now.
///
/// # Errors
/// [`AppError::Validation`] for a tool key outside `1..=200` characters of letters, digits and
/// `_ . : -` (one tool, never a pattern), and for "Allow" on tools in [`NO_TOOL_ALLOW`] (`shell`,
/// `run_probe`, `send_request`, `create_request`, `delete_file`, `move_file`).
pub fn agent_tool_policy_set_impl(
    state: &AppState,
    tool_key: &str,
    policy: Option<PermissionAction>,
) -> Result<Option<AgentToolPolicy>, AppError> {
    if policy == Some(PermissionAction::Allow)
        && NO_TOOL_ALLOW
            .iter()
            .any(|tool| spanbay_agent::agent::permissions::glob_match(tool_key, tool))
    {
        return Err(AppError::validation(format!(
            "`{tool_key}` can only be allowed once or with a narrow rule, never as a whole tool"
        )));
    }
    match policy {
        Some(policy) => {
            let stored = AgentToolPolicy {
                tool_key: tool_key.to_owned(),
                policy,
            };
            state.db().write(|tx| agent::set_tool_policy(tx, &stored))?;
            Ok(Some(stored))
        }
        None => {
            state
                .db()
                .write(|tx| agent::delete_tool_policy(tx, tool_key))?;
            Ok(None)
        }
    }
}

/// The saved rules that can apply to a chat: the folder rules of `workspace_dir` (all folder
/// rules when it is `None`) and, when given, the chat rules of `session_id`; oldest first.
///
/// # Errors
/// A storage failure.
pub fn agent_permission_rule_list_impl(
    state: &AppState,
    session_id: Option<&str>,
    workspace_dir: Option<&str>,
) -> Result<Vec<PermissionRule>, AppError> {
    let mut rules = agent::list_permission_rules(&*state.db().conn()?, session_id)?;
    if let Some(dir) = workspace_dir {
        let target = spanbay_base::platform::normalize_display_path(Path::new(dir));
        rules.retain(|rule| {
            rule.workspace_dir.as_deref().is_none_or(|own| {
                Path::new(&spanbay_base::platform::normalize_display_path(Path::new(
                    own,
                ))) == Path::new(&target)
            })
        });
    }
    Ok(rules)
}

/// Deletes a saved rule; `false` when it did not exist.
///
/// # Errors
/// A storage failure.
pub fn agent_permission_rule_delete_impl(
    state: &AppState,
    rule_id: &str,
) -> Result<bool, AppError> {
    Ok(state
        .db()
        .write(|tx| agent::delete_permission_rule(tx, rule_id))?)
}

/// The safety rules the shell tool refuses in every permission mode: the pinned defaults first,
/// then the user's extra patterns (`ai.agent.blocked_commands`).
#[must_use]
pub fn agent_blocked_rules_impl(state: &AppState) -> Vec<BlockedRule> {
    let pinned = PINNED_RULES.iter().map(|rule| BlockedRule {
        id: format!("pinned:{}", rule.id),
        summary: rule.summary.to_owned(),
        pinned: true,
    });
    let settings = state.settings();
    let extra = settings
        .ai
        .agent
        .blocked_commands
        .iter()
        .map(|pattern| BlockedRule {
            id: format!("command:{pattern}"),
            summary: pattern.clone(),
            pinned: false,
        });
    pinned.chain(extra).collect()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn a_tool_policy_is_set_listed_replaced_and_removed() {
        let state = AppState::open_in_memory().unwrap();
        assert!(agent_tool_policy_list_impl(&state).unwrap().is_empty());
        let set = |key, policy| agent_tool_policy_set_impl(&state, key, policy).unwrap();
        assert_eq!(
            set("shell", Some(PermissionAction::Block)).map(|p| p.policy),
            Some(PermissionAction::Block)
        );
        set("shell", Some(PermissionAction::Ask));
        set("mcp:mcp-1:get_issue", Some(PermissionAction::Allow));
        let listed = agent_tool_policy_list_impl(&state).unwrap();
        assert_eq!(listed.len(), 2);
        assert_eq!(listed[1].tool_key, "shell");
        assert_eq!(listed[1].policy, PermissionAction::Ask);
        assert_eq!(set("shell", None), None);
        assert_eq!(agent_tool_policy_list_impl(&state).unwrap().len(), 1);
        for bad in ["bad key!", "mcp:mcp-1:*"] {
            assert!(matches!(
                agent_tool_policy_set_impl(&state, bad, Some(PermissionAction::Allow)),
                Err(AppError::Validation { .. })
            ));
        }
    }

    #[test]
    fn allow_is_not_offered_for_shell_and_the_outbound_tools() {
        let state = AppState::open_in_memory().unwrap();
        for tool in NO_TOOL_ALLOW {
            assert!(
                matches!(
                    agent_tool_policy_set_impl(&state, tool, Some(PermissionAction::Allow)),
                    Err(AppError::Validation { .. })
                ),
                "{tool}"
            );
            // Always ask and Block stay available.
            for action in [PermissionAction::Ask, PermissionAction::Block] {
                assert!(agent_tool_policy_set_impl(&state, tool, Some(action)).is_ok());
            }
        }
        assert!(
            agent_tool_policy_set_impl(&state, "fetch_url", Some(PermissionAction::Allow)).is_ok()
        );
        assert!(
            agent_tool_policy_list_impl(&state)
                .unwrap()
                .iter()
                .all(|p| p.tool_key != "shell" || p.policy != PermissionAction::Allow)
        );
    }

    #[test]
    fn rules_are_listed_by_workspace_and_deleted_once() {
        let state = AppState::open_in_memory().unwrap();
        let save = |dir: Option<&str>| {
            state
                .db()
                .write(|tx| {
                    agent::save_permission_rule(
                        tx,
                        &PermissionRule {
                            id: String::new(),
                            session_id: None,
                            workspace_dir: dir.map(str::to_owned),
                            tool_pattern: "shell".to_owned(),
                            arg_pattern: Some("cargo test *".to_owned()),
                            action: PermissionAction::Allow,
                            created_at_ms: 0,
                        },
                    )
                })
                .unwrap()
        };
        // Every rule has a folder or a chat: there are no global rules.
        let first = save(Some("/work/a"));
        save(Some("/work/a"));
        save(Some("/work/b"));
        let list = |dir| agent_permission_rule_list_impl(&state, None, dir).unwrap();
        assert_eq!(list(None).len(), 3);
        let for_a = list(Some("/work/a"));
        assert_eq!(for_a.len(), 2);
        assert!(
            for_a
                .iter()
                .all(|rule| rule.workspace_dir.as_deref() != Some("/work/b"))
        );
        // Windows verbatim `\\?\` prefix matches plain drive-letter spellings in either direction
        // (inserted directly so the normalization path is verified on non-Windows hosts too).
        for (id, dir) in [
            ("win-plain", r"C:\work\win"),
            ("win-verbatim", r"\\?\C:\work\win2"),
        ] {
            state
                .db()
                .conn()
                .unwrap()
                .execute(
                    "INSERT INTO agent_permission_rules \
                     (id, session_id, workspace_dir, tool_pattern, arg_pattern, action, created_at_ms) \
                     VALUES (?1, NULL, ?2, 'shell', 'cargo test *', 'allow', 1)",
                    [id, dir],
                )
                .unwrap();
        }
        let for_win = list(Some(r"\\?\C:\work\win"));
        assert_eq!(for_win.len(), 1);
        assert_eq!(for_win[0].id, "win-plain");
        let for_win2 = list(Some(r"C:\work\win2"));
        assert_eq!(for_win2.len(), 1);
        assert_eq!(for_win2[0].id, "win-verbatim");
        assert!(agent_permission_rule_delete_impl(&state, &first.id).unwrap());
        assert!(!agent_permission_rule_delete_impl(&state, &first.id).unwrap());
    }

    #[test]
    fn blocked_rules_list_the_pinned_defaults_then_the_extras() {
        let state = AppState::open_in_memory().unwrap();
        let rules = agent_blocked_rules_impl(&state);
        assert!(
            rules
                .iter()
                .take(PINNED_RULES.len())
                .all(|rule| rule.pinned)
        );
        assert!(rules.iter().any(|rule| rule.id == "pinned:privilege"));
        assert_eq!(
            rules.iter().filter(|rule| !rule.pinned).count(),
            state.settings().ai.agent.blocked_commands.len()
        );
    }
}
