//! UI-agnostic macOS menu-bar tray status snapshot and localized labels.

use spanbay_core::{
    app::{AppState, RunningWork, app_running_work_impl},
    model::settings::Language,
};

use crate::i18n::tr;

/// Snapshot rendered by the platform tray bar item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TraySnapshot {
    pub status: String,
    pub language: Language,
    pub show_label: &'static str,
    pub quit_label: &'static str,
}

/// Formats the tray status line: gateway first, then active mock/MCP/agent/run counts.
#[must_use]
pub fn status_line(work: &RunningWork, gateway_port: Option<u16>, language: Language) -> String {
    let sh = tr(language).shell();
    let mut parts = Vec::new();
    match gateway_port {
        Some(port) => parts.push(sh.tray_gateway_running(port)),
        None => parts.push(sh.tray_gateway_stopped().to_owned()),
    }
    if work.mock_servers > 0 {
        parts.push(sh.tray_mock_servers(work.mock_servers as usize));
    }
    if work.mcp_servers > 0 {
        parts.push(sh.tray_mcp_servers(work.mcp_servers as usize));
    }
    let agent_total = work.agent_runs + work.subagents;
    if agent_total > 0 {
        parts.push(sh.tray_agent_runs(agent_total as usize));
    }
    let runs_total = work.flow_runs + work.collection_runs + work.bench_runs;
    if runs_total > 0 {
        parts.push(sh.tray_runs(runs_total as usize));
    }
    parts.join(sh.tray_sep())
}

/// Localized `(show, quit)` tray labels.
#[must_use]
pub fn labels(language: Language) -> (&'static str, &'static str) {
    let sh = tr(language).shell();
    (sh.tray_show(), sh.tray_quit())
}

/// Reads the current tray status snapshot from `AppState`.
#[must_use]
pub fn snapshot(state: &AppState) -> TraySnapshot {
    let language = crate::i18n::resolve_language(state.settings().general.language);
    let work = app_running_work_impl(state);
    let port = work
        .gateway_running
        .then(|| state.llm().gateway.status(state.llm()).port);
    let (show_label, quit_label) = labels(language);
    TraySnapshot {
        status: status_line(&work, port, language),
        language,
        show_label,
        quit_label,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_line_lists_only_active_work_and_counts_subagents_as_agent_runs() {
        for language in [Language::En, Language::ZhCn] {
            let sh = tr(language).shell();
            let idle = RunningWork::default();
            assert_eq!(
                status_line(&idle, None, language),
                sh.tray_gateway_stopped()
            );

            let busy = RunningWork {
                mock_servers: 2,
                agent_runs: 1,
                subagents: 1,
                gateway_running: true,
                ..RunningWork::default()
            };
            let expected = [
                sh.tray_gateway_running(4000),
                sh.tray_mock_servers(2),
                sh.tray_agent_runs(2),
            ]
            .join(sh.tray_sep());
            assert_eq!(status_line(&busy, Some(4000), language), expected);
        }
    }
}
