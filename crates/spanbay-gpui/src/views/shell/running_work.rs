//! Background running-work snapshots for the sidebar badges and lightweight workspace counts.

use std::collections::HashMap;

use gpui_kit::Context;
use spanbay_desktop::core::app::{
    app_running_work_impl, llm_provider_status_list_impl, workspace_item_counts_impl,
};
use spanbay_desktop::core::llm::status::ProviderStatus;

use crate::bridge::{spawn_async_into, spawn_blocking_into};

use super::AppShell;

impl AppShell {
    /// Refreshes running work counts, gateway port, workspace item counts, and asynchronous
    /// provider health attention badges.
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
        self.running_work_task = Some(spawn_blocking_into(
            cx,
            move |state| {
                let running_work = app_running_work_impl(state);
                let gateway_port = running_work
                    .gateway_running
                    .then(|| state.llm().gateway.status(state.llm()).port);
                let counts: HashMap<_, _> = ws_ids
                    .into_iter()
                    .map(|wid| {
                        let n = workspace_item_counts_impl(state, &wid).unwrap_or((0, 0));
                        (wid, n)
                    })
                    .collect();
                (running_work, gateway_port, counts)
            },
            |this, (running_work, gateway_port, counts), cx| {
                this.running_work_task = None;
                let changed = this.state.running_work != running_work
                    || this.state.gateway_port != gateway_port
                    || this.workspace_counts != counts;
                this.state.running_work = running_work;
                this.state.gateway_port = gateway_port;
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
