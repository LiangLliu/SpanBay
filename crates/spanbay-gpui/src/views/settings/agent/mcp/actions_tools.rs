//! MCP server test/discovery, tool review/toggles, logs, deletion, and redacted JSON export.
//!
//! Split out of `actions.rs` to keep every view file well within the 600 non-test line budget.

use gpui_kit::Context;
use spanbay_desktop::core::agent::mcp::McpServerStatus;
use spanbay_desktop::core::app::{
    agent_mcp_server_delete_impl, agent_mcp_server_log_impl, agent_mcp_server_restart_impl,
    agent_mcp_server_test_impl, agent_mcp_tool_review_impl, agent_tool_policy_set_impl,
};
use spanbay_desktop::core::model::agent::AgentMcpServer;
use spanbay_desktop::core::model::agent::permissions::PermissionAction;
use spanbay_desktop::state::{McpModal, McpPageRoute, export_redacted_mcp_json};

use super::McpSettingsView;
use crate::ui::Tone;

impl McpSettingsView {
    pub fn test_and_discover_tools(&mut self, server_id: String, cx: &mut Context<Self>) {
        if self.testing_id.is_some() {
            return;
        }
        let Some(sv) = self
            .servers
            .iter()
            .find(|s| s.server.id == server_id)
            .cloned()
        else {
            return;
        };
        let expected_id = server_id.clone();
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
            move |this, res, cx| {
                if !this.apply_test_outcome(&expected_id, res) {
                    return;
                }
                this.refresh_logs(expected_id, cx);
                this.reload(cx);
            },
        );
    }

    fn apply_test_outcome(
        &mut self,
        expected_id: &str,
        res: Result<Result<(), String>, spanbay_desktop::core::error::AppError>,
    ) -> bool {
        if self.testing_id.as_deref() != Some(expected_id) {
            return false;
        }
        self.testing_id = None;
        if matches!(&self.route, McpPageRoute::Detail(cur) if cur == expected_id) {
            match res {
                Ok(Ok(())) => self.test_error = None,
                Ok(Err(msg)) if !msg.is_empty() => self.test_error = Some(msg),
                Ok(Err(_)) => {}
                Err(err) => self.test_error = Some(err.message().to_owned()),
            }
        }
        true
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
        self.testing_id = None;
        self.test_error = None;
        self.run_blocking(
            cx,
            move |state| agent_mcp_server_delete_impl(state, &server_id),
            |this, res, cx| match res {
                Ok(_) => {
                    this.route = McpPageRoute::List;
                    this.testing_id = None;
                    this.test_error = None;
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

#[cfg(all(test, feature = "test-support"))]
mod mcp_testing_guard_tests {
    use std::collections::BTreeMap;
    use std::sync::Arc;

    use gpui_kit::{AppContext as _, TestAppContext};
    use spanbay_desktop::core::agent::mcp::{AgentMcpServerView, McpServerStatus};
    use spanbay_desktop::core::app::settings_get_impl;
    use spanbay_desktop::core::model::agent::{AgentMcpServer, McpTransportConfig};
    use spanbay_desktop::runtime::DesktopRuntime;
    use spanbay_desktop::state::{McpPageRoute, SettingsSection};
    use spanbay_desktop::theme::PaletteId;

    use crate::bridge::CoreBridge;
    use crate::ui::apply_palette;
    use crate::views::settings::agent::AgentSettingsView;
    use crate::views::settings::agent::mcp::McpSettingsView;

    fn dummy_server(id: &str) -> AgentMcpServerView {
        AgentMcpServerView {
            server: AgentMcpServer {
                id: id.to_owned(),
                name: id.to_owned(),
                transport: McpTransportConfig::Http {
                    url: format!("https://{id}.example/mcp"),
                    headers: BTreeMap::new(),
                },
                enabled: true,
                trusted: false,
                updated_at_ms: 0,
            },
            status: McpServerStatus::Idle,
            tool_count: None,
            read_only_count: None,
            trust_state: None,
            drifted_tools: None,
            needs_restart: false,
            secret_hints: BTreeMap::new(),
        }
    }

    #[gpui_kit::test]
    fn navigation_resets_testing_id_and_stale_errors_never_bleed_across_routes(
        cx: &mut TestAppContext,
    ) {
        cx.background_executor.allow_parking();
        let rt = Arc::new(DesktopRuntime::open_in_memory().unwrap());
        let settings = settings_get_impl(rt.state());
        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(CoreBridge::new(Arc::clone(&rt)));
            apply_palette(PaletteId::Slate, false, &settings.appearance, cx);
        });
        let (mcp, visual) = cx.add_window_view(|window, cx| {
            let parent = cx.new(|cx| AgentSettingsView::new(SettingsSection::Mcp, window, cx));
            McpSettingsView::new(parent, window, cx)
        });

        visual.update(|window, cx| {
            mcp.update(cx, |this, cx| {
                this.servers = vec![dummy_server("srv-a"), dummy_server("srv-b")];

                // go_list clears testing_id.
                this.route = McpPageRoute::Detail("srv-a".into());
                this.testing_id = Some("srv-a".into());
                this.go_list(cx);
                assert!(this.testing_id.is_none());

                // open_new and open_new_json clear testing_id.
                this.testing_id = Some("srv-a".into());
                this.open_new(window, cx);
                assert!(this.testing_id.is_none());

                this.testing_id = Some("srv-a".into());
                this.open_new_json(window, cx);
                assert!(this.testing_id.is_none());

                // open_detail for same server preserves testing_id; switching to srv-b clears it.
                this.testing_id = Some("srv-a".into());
                this.open_detail("srv-a".into(), window, cx);
                assert_eq!(this.testing_id.as_deref(), Some("srv-a"));

                this.open_detail("srv-b".into(), window, cx);
                assert!(this.testing_id.is_none());

                // Stale completion from srv-a after switching to srv-b is ignored.
                assert!(!this.apply_test_outcome("srv-a", Ok(Err("boom".into()))));
                assert!(this.test_error.is_none());

                // Even if testing_id still matches expected_id, writing test_error requires
                // being on Detail(expected_id).
                this.testing_id = Some("srv-a".into());
                this.route = McpPageRoute::Detail("srv-b".into());
                assert!(this.apply_test_outcome("srv-a", Ok(Err("stale err".into()))));
                assert!(this.testing_id.is_none());
                assert!(
                    this.test_error.is_none(),
                    "error for srv-a must not leak onto Detail(srv-b)"
                );

                // On matching Detail(srv-a), error is recorded.
                this.route = McpPageRoute::Detail("srv-a".into());
                this.testing_id = Some("srv-a".into());
                assert!(this.apply_test_outcome("srv-a", Ok(Err("real err".into()))));
                assert_eq!(this.test_error.as_deref(), Some("real err"));

                // reset_on_section_leave and confirm_delete clear testing_id.
                this.testing_id = Some("srv-a".into());
                this.reset_on_section_leave(cx);
                assert!(this.testing_id.is_none());

                this.testing_id = Some("srv-a".into());
                this.confirm_delete("srv-a".into(), cx);
                assert!(this.testing_id.is_none());
            });
        });
    }
}
