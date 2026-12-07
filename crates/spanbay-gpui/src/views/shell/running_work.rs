//! Background running-work snapshots and lightweight workspace badge counts.

use std::collections::HashMap;

use gpui_kit::Context;
use spanbay_desktop::core::app::{
    app_running_work_impl, llm_provider_status_list_impl, mock_server_list_impl,
    mock_server_status_list_impl, workspace_item_counts_impl,
};
use spanbay_desktop::core::llm::status::ProviderStatus;

use crate::bridge::{spawn_async_into, spawn_blocking_into};

use super::AppShell;

impl AppShell {
    /// Refreshes running work counts, gateway port, running mock servers, workspace item counts,
    /// and asynchronous provider health attention badges.
    pub(crate) fn refresh_running_work(&mut self, cx: &mut Context<Self>) {
        self.prov_status_task = Some(spawn_async_into(
            cx,
            |state| async move { llm_provider_status_list_impl(&state).await.ok() },
            |this, statuses, cx| {
                this.prov_status_task = None;
                if let Some(list) = statuses {
                    let next = list
                        .iter()
                        .filter(|s| {
                            matches!(
                                s.status,
                                ProviderStatus::NeedsAttention | ProviderStatus::Unreachable
                            )
                        })
                        .count();
                    if this.provider_attention_count != next {
                        this.provider_attention_count = next;
                        cx.notify();
                    }
                }
            },
        ));
        let ws_ids: Vec<String> = self
            .state
            .workspaces
            .iter()
            .map(|ws| ws.id.as_str().to_owned())
            .collect();
        let active_ws = self.state.active_workspace_id.clone();
        self.running_work_task = Some(spawn_blocking_into(
            cx,
            move |state| {
                let running_work = app_running_work_impl(state);
                let gateway_port = running_work
                    .gateway_running
                    .then(|| state.llm().gateway.status(state.llm()).port);
                let mut mocks_live = Vec::new();
                let mut counts = HashMap::with_capacity(ws_ids.len());
                for wid in ws_ids {
                    counts.insert(
                        wid.clone(),
                        workspace_item_counts_impl(state, &wid).unwrap_or((0, 0)),
                    );
                    if active_ws.as_deref() == Some(wid.as_str())
                        && let Ok(sts) = mock_server_status_list_impl(state, wid.clone())
                    {
                        let running_sts: Vec<_> = sts.into_iter().filter(|x| x.running).collect();
                        if !running_sts.is_empty() {
                            let servers = mock_server_list_impl(state, wid).unwrap_or_default();
                            for s in running_sts {
                                if let Some(srv) = servers.iter().find(|m| m.id == s.server_id) {
                                    mocks_live.push((srv.id.clone(), srv.name.clone(), srv.port));
                                }
                            }
                        }
                    }
                }
                (running_work, gateway_port, mocks_live, counts)
            },
            |this, (running_work, gateway_port, mocks_live, counts), cx| {
                this.running_work_task = None;
                let changed = this.state.running_work != running_work
                    || this.state.gateway_port != gateway_port
                    || this.running_mock_summary != mocks_live
                    || this.workspace_counts != counts;
                this.state.running_work = running_work;
                this.state.gateway_port = gateway_port;
                this.running_mock_summary = mocks_live;
                this.workspace_counts = counts;
                if this.quit_confirm.is_some() {
                    this.sync_open_quit_confirm(cx);
                }
                if changed {
                    cx.notify();
                }
            },
        ));
        if self.quit_confirm.is_some() {
            self.sync_open_quit_confirm(cx);
        }
    }
}
