//! Server lifecycle, status polling, live log stream subscription, and recording toggle for `MockView`.

use std::time::Duration;

use gpui_kit::{Context, Focusable as _, ScrollStrategy, Window};

use spanbay_desktop::core::app::mock_server_new;
use spanbay_desktop::core::app::{
    environment_list, mock_port_suggest, mock_recording_set, mock_server_data_get,
    mock_server_list, mock_server_logs, mock_server_logs_subscribe, mock_server_logs_unsubscribe,
    mock_server_save, mock_server_start, mock_server_status_list, mock_server_stop, settings_get,
};
use spanbay_desktop::core::error::AppError;
use spanbay_desktop::core::mock::routes::mock_server_add_route;
use spanbay_desktop::core::model::events::MockLogEvent;
use spanbay_desktop::i18n::Tr;
use spanbay_desktop::i18n::resolve_language;
use spanbay_desktop::streams::channel_sink;

use super::actions_server::{merge_live_entries, merge_log_snapshot};
use super::state::{MockModal, MockView};
use crate::bridge::{runtime, spawn_blocking_into, subscribe_stream_into};
use crate::ui::Tone;

/// Parses a strict ASCII-digit TCP port in `1..=65535` (rejects signs like `+3001`).
#[must_use]
pub(super) fn parse_mock_port(raw: &str) -> Option<u16> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || !trimmed.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    trimmed.parse::<u16>().ok().filter(|p| *p > 0)
}

fn suggest_next_mock_port(existing_ports: &[u16], first_port: u16) -> u16 {
    let base = first_port.max(1);
    if existing_ports.is_empty() {
        return base;
    }
    let start = existing_ports
        .iter()
        .copied()
        .max()
        .and_then(|p| p.checked_add(1))
        .unwrap_or(base);
    for candidate in (start..=u16::MAX).chain(base..start).chain(1..base) {
        if !existing_ports.contains(&candidate) {
            return candidate;
        }
    }
    base
}

/// Pause before subscribing again after the live log feed closed.
const RESUBSCRIBE_DELAY: Duration = Duration::from_secs(2);
/// Live traffic bursts refresh the server statuses at most this often.
const STATUS_REFRESH_INTERVAL: Duration = Duration::from_millis(750);

impl MockView {
    pub fn sync_settings(
        &mut self,
        settings: &spanbay_desktop::core::model::settings::Settings,
        cx: &mut Context<Self>,
    ) {
        self.lang = resolve_language(settings.general.language);
        crate::ui::sync_editors_tab_size(
            &[
                &self.resp_body_editor,
                &self.bucket_json_editor,
                &self.cb_body_editor,
                &self.import_editor,
            ],
            settings.editor.tab_size,
            cx,
        );
        cx.notify();
    }

    pub fn reload(&mut self, ws_id: String, cx: &mut Context<Self>) {
        self.lang = resolve_language(settings_get(runtime(cx).state()).general.language);
        let expected_ws = ws_id.clone();
        self.reload_task = Some(spawn_blocking_into(
            cx,
            move |state| {
                let servers = mock_server_list(state, ws_id.clone())?;
                let statuses = mock_server_status_list(state, ws_id.clone())?;
                let envs = environment_list(state, ws_id).unwrap_or_default();
                Ok::<_, AppError>((servers, statuses, envs))
            },
            move |this, res, cx| {
                this.reload_task = None;
                if this.workspace_id.as_deref() != Some(expected_ws.as_str()) {
                    return;
                }
                match res {
                    Ok((servers, statuses, envs)) => {
                        this.servers = servers;
                        this.statuses = statuses
                            .into_iter()
                            .map(|s| (s.server_id.clone(), s))
                            .collect();
                        this.environments = envs;
                        let sel_valid = this
                            .selected_id
                            .as_deref()
                            .is_some_and(|id| this.servers.iter().any(|s| s.id == id));
                        if !sel_valid {
                            this.selected_id = this.servers.first().map(|s| s.id.clone());
                            this.draft = this.servers.first().cloned();
                            this.dirty = false;
                            this.pending_sync = true;
                        } else if !this.dirty
                            && let Some(id) = this.selected_id.as_deref()
                            && let Some(srv) = this.servers.iter().find(|s| s.id == id)
                        {
                            this.draft = Some(srv.clone());
                            this.pending_sync = true;
                        }
                        if let Some(id) = this.selected_id.clone() {
                            this.attach_live_server(&id, cx);
                        }
                        this.load.succeeded();
                    }
                    Err(e) => this.load.failed(e.message()),
                }
                cx.notify();
            },
        ));
    }

    pub fn select_server(&mut self, id: String, cx: &mut Context<Self>) {
        if self.selected_id.as_deref() == Some(id.as_str()) {
            return;
        }
        self.selected_id = Some(id.clone());
        self.draft = self.servers.iter().find(|s| s.id == id).cloned();
        self.dirty = false;
        self.selected_route_id = None;
        self.selected_response_id = None;
        self.selected_bucket_id = None;
        self.selected_callback_id = None;
        self.selected_log_id = None;
        self.logs.clear();
        self.logs_error = None;
        self.traffic_page = 0;
        self.route_scroll.scroll_to_item(0, ScrollStrategy::Top);
        self.live_data_task = None;
        self.live_data = None;
        self.try_it_busy = false;
        self.callback_test_busy = false;
        self.try_it_result = None;
        self.pending_sync = true;
        self.attach_live_server(&id, cx);
        cx.notify();
    }

    pub fn unsubscribe_logs(&mut self, cx: &Context<Self>) {
        if let Some(sub_id) = self.log_sub_id.take() {
            let _ = mock_server_logs_unsubscribe(runtime(cx).state(), sub_id);
        }
        self.log_stream_task = None;
        self.live_attach_task = None;
    }

    pub fn attach_live_server(&mut self, server_id: &str, cx: &mut Context<Self>) {
        self.unsubscribe_logs(cx);
        let Some(ws_id) = self.workspace_id.clone() else {
            return;
        };
        let sid = server_id.to_owned();
        let expected_ws = ws_id.clone();
        let ws_for_logs = ws_id.clone();
        let sid_for_logs = sid.clone();
        self.live_attach_task = Some(spawn_blocking_into(
            cx,
            move |state| {
                let logs = mock_server_logs(state, ws_for_logs.clone(), sid_for_logs.clone());
                let live = mock_server_data_get(state, ws_for_logs, sid_for_logs).ok();
                Ok::<_, AppError>((logs, live))
            },
            move |this, res, cx| {
                this.live_attach_task = None;
                if this.workspace_id.as_deref() != Some(expected_ws.as_str())
                    || this.selected_id.as_deref() != Some(sid.as_str())
                {
                    return;
                }
                if let Ok((logs, live)) = res {
                    match logs {
                        Ok(snapshot) => {
                            this.logs_error = None;
                            merge_log_snapshot(&mut this.logs, snapshot);
                        }
                        Err(e) => this.logs_error = Some(e.message().to_owned()),
                    }
                    this.live_data = live;
                    cx.notify();
                }
            },
        ));
        if self.is_running(server_id) {
            let (sink, rx) = channel_sink::<MockLogEvent>();
            if let Ok(sub_id) =
                mock_server_logs_subscribe(runtime(cx).state(), ws_id, server_id.to_owned(), sink)
            {
                self.log_sub_id = Some(sub_id);
                let sid_match = server_id.to_owned();
                let sid_again = server_id.to_owned();
                let inner = subscribe_stream_into(cx, rx, 32, move |this, events, cx| {
                    if this.selected_id.as_deref() != Some(sid_match.as_str()) {
                        return;
                    }
                    for ev in events {
                        match ev {
                            MockLogEvent::Batch { entries } => {
                                merge_live_entries(&mut this.logs, entries);
                            }
                            MockLogEvent::Callback { log_id, result } => {
                                if let Some(row) = this.logs.iter_mut().find(|l| l.id == log_id) {
                                    row.callbacks.push(result);
                                }
                            }
                        }
                    }
                    this.schedule_status_refresh(cx);
                    cx.notify();
                });
                // A feed that fell too far behind is closed by the core: after a pause, re-read
                // the snapshot and subscribe again (attach merges both by id). Not
                // `subscribe_stream_resilient`: the feed belongs to the selected server and is
                // re-attached only while that server runs, with a fresh snapshot each time; a
                // stopped server ends it for good, so there is no retry loop to back off.
                self.log_stream_task = Some(cx.spawn(async move |this, cx| {
                    inner.await;
                    cx.background_executor().timer(RESUBSCRIBE_DELAY).await;
                    let _ = this.update(cx, |this, cx| {
                        if this.selected_id.as_deref() == Some(sid_again.as_str()) {
                            this.attach_live_server(&sid_again, cx);
                        }
                    });
                }));
            }
        }
    }

    /// Refreshes hit counts at most once per [`STATUS_REFRESH_INTERVAL`] while traffic streams in,
    /// instead of one store read per log batch.
    fn schedule_status_refresh(&mut self, cx: &mut Context<Self>) {
        if self.status_refresh_due.is_some() {
            return;
        }
        self.status_refresh_due = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(STATUS_REFRESH_INTERVAL)
                .await;
            let _ = this.update(cx, |this, cx| {
                this.status_refresh_due = None;
                if let Some(ws) = this.workspace_id.clone() {
                    this.refresh_statuses(ws, cx);
                }
            });
        }));
    }

    pub fn refresh_statuses(&mut self, ws_id: String, cx: &mut Context<Self>) {
        let expected_ws = ws_id.clone();
        self.status_refresh_task = Some(spawn_blocking_into(
            cx,
            move |state| mock_server_status_list(state, ws_id),
            move |this, res, cx| {
                this.status_refresh_task = None;
                if this.workspace_id.as_deref() != Some(expected_ws.as_str()) {
                    return;
                }
                if let Ok(statuses) = res {
                    this.statuses = statuses
                        .into_iter()
                        .map(|s| (s.server_id.clone(), s))
                        .collect();
                    cx.notify();
                }
            },
        ));
    }

    pub fn open_create_server_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.workspace_id.is_none() {
            return;
        }
        let idx = self.servers.len() + 1;
        let first_port = settings_get(runtime(cx).state()).mock.first_port;
        let used_ports: Vec<u16> = self.servers.iter().map(|s| s.port).collect();
        let next_port = suggest_next_mock_port(&used_ports, first_port);
        let default_name = Tr(self.lang).mock().actions_local_mock(idx);
        let name_fh = self.new_srv_name_input.read(cx).focus_handle(cx);
        let port_fh = self.new_srv_port_input.read(cx).focus_handle(cx);
        if self.active_modal.is_none() {
            let in_modal = self.modal_focus.contains_focused(window, cx);
            self.modal_return_focus = Some(
                window
                    .focused(cx)
                    .filter(|fh| *fh != name_fh && *fh != port_fh && !in_modal)
                    .unwrap_or_else(|| self.focus_handle.clone()),
            );
        }
        self.new_srv_name_input.update(cx, |s, cx| {
            s.set_value(default_name, window, cx);
            s.focus(window, cx);
            s.select_all(window, cx);
        });
        self.new_srv_port_input
            .update(cx, |s, cx| s.set_value(next_port.to_string(), window, cx));
        self.active_modal = Some(MockModal::CreateServer);
        cx.notify();
    }

    pub fn create_server_from_modal(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.active_modal, Some(MockModal::CreateServer)) {
            return;
        }
        let name = self.new_srv_name_input.read(cx).value().trim().to_owned();
        let Some(port) = parse_mock_port(self.new_srv_port_input.read(cx).value().as_ref()) else {
            return;
        };
        if name.is_empty() {
            return;
        }
        self.active_modal = None;
        cx.notify();
        self.create_server_with(Some(name), Some(port), cx);
    }

    fn create_server_with(
        &mut self,
        name: Option<String>,
        port: Option<u16>,
        cx: &mut Context<Self>,
    ) {
        let Some(ws_id) = self.workspace_id.clone() else {
            return;
        };
        let expected_ws = ws_id.clone();
        let previous_selection = self.selected_id.clone();
        self.run_blocking(
            cx,
            move |state| {
                let mut srv = mock_server_new(state, &ws_id)?;
                if let Some(n) = name {
                    srv.name = n;
                }
                if let Some(p) = port {
                    srv.port = p;
                }
                srv = mock_server_add_route(srv, "GET")?;
                mock_server_save(state, srv)
            },
            move |this, res, cx| {
                if this.workspace_id.as_deref() != Some(expected_ws.as_str()) {
                    return;
                }
                match res {
                    Ok(srv) => {
                        let id = srv.id.clone();
                        this.servers.push(srv.clone());
                        if this.selected_id == previous_selection {
                            this.selected_id = Some(id.clone());
                            this.draft = Some(srv);
                            this.dirty = false;
                            this.pending_sync = true;
                        }
                        this.status_msg = Some((
                            Tone::Success,
                            Tr(this.lang)
                                .mock()
                                .actions_created_mock_server()
                                .to_owned(),
                        ));
                        if let Some(ws) = this.workspace_id.clone() {
                            this.refresh_statuses(ws, cx);
                        }
                    }
                    Err(e) => this.status_msg = Some((Tone::Danger, e.message().to_owned())),
                }
                cx.notify();
            },
        );
    }

    pub fn toggle_start_stop(&mut self, cx: &mut Context<Self>) {
        let (Some(ws_id), Some(sid)) = (self.workspace_id.clone(), self.selected_id.clone()) else {
            return;
        };
        let running = self.is_running(&sid);
        if !running && self.dirty {
            self.snapshot_inputs(cx);
        }
        let saved_version = self.draft_version;
        let saved_snapshot = self.draft.clone();
        let draft_to_save = (!running && self.dirty)
            .then(|| self.draft.clone())
            .flatten();
        let sid_ret = sid.clone();
        let expected_ws = ws_id.clone();
        self.run_blocking(
            cx,
            move |state| {
                let saved_server = if let Some(d) = draft_to_save {
                    Some(mock_server_save(state, d)?)
                } else {
                    None
                };
                let status = if running {
                    mock_server_stop(state, ws_id, sid)?
                } else {
                    mock_server_start(state, ws_id, sid)?
                };
                Ok::<_, AppError>((saved_server, status))
            },
            move |this, res, cx| {
                if this.workspace_id.as_deref() != Some(expected_ws.as_str()) {
                    return;
                }
                if let Ok((Some(saved), _)) = &res {
                    if let Some(slot) = this.servers.iter_mut().find(|s| s.id == saved.id) {
                        *slot = saved.clone();
                    } else {
                        this.servers.push(saved.clone());
                    }
                }
                if this.selected_id.as_deref() != Some(sid_ret.as_str()) {
                    this.refresh_statuses(expected_ws, cx);
                    return;
                }
                match res {
                    Ok((saved_server, status)) => {
                        let now_running = status.running;
                        this.statuses.insert(status.server_id.clone(), status);
                        if now_running {
                            let edited_during_start =
                                this.draft_version != saved_version || this.draft != saved_snapshot;
                            if let Some(saved) = saved_server {
                                if edited_during_start {
                                    if let Some(cur) = this.draft.as_mut()
                                        && cur.id == saved.id
                                    {
                                        cur.updated_at_ms = saved.updated_at_ms;
                                    }
                                    this.dirty = true;
                                } else {
                                    this.draft = Some(saved);
                                    this.dirty = false;
                                    this.pending_sync = true;
                                }
                            } else if !edited_during_start {
                                this.dirty = false;
                            }
                            this.attach_live_server(&sid_ret, cx);
                            this.status_msg = Some((
                                Tone::Success,
                                Tr(this.lang)
                                    .mock()
                                    .actions_mock_server_started()
                                    .to_owned(),
                            ));
                        } else {
                            this.unsubscribe_logs(cx);
                            this.live_data = None;
                            this.status_msg = Some((
                                Tone::Neutral,
                                Tr(this.lang)
                                    .mock()
                                    .actions_mock_server_stopped()
                                    .to_owned(),
                            ));
                        }
                    }
                    Err(e) => this.status_msg = Some((Tone::Danger, e.message().to_owned())),
                }
                cx.notify();
            },
        );
    }

    pub fn suggest_free_port(&mut self, cx: &mut Context<Self>) {
        let Some(ws_id) = self.workspace_id.clone() else {
            return;
        };
        let from_port = self
            .draft
            .as_ref()
            .map_or(3001, |s| s.port.saturating_add(1));
        let expected_id = self.selected_id.clone();
        self.run_blocking(
            cx,
            move |state| mock_port_suggest(state, ws_id, from_port),
            move |this, res, cx| {
                if this.selected_id != expected_id {
                    return;
                }
                match res {
                    Ok(port) => {
                        if let Some(srv) = this.draft.as_mut() {
                            srv.port = port;
                            this.dirty = true;
                            this.draft_version = this.draft_version.wrapping_add(1);
                            this.pending_sync = true;
                        }
                    }
                    Err(e) => this.status_msg = Some((Tone::Danger, e.message().to_owned())),
                }
                cx.notify();
            },
        );
    }

    pub fn toggle_recording(&mut self, cx: &mut Context<Self>) {
        let (Some(ws_id), Some(sid)) = (self.workspace_id.clone(), self.selected_id.clone()) else {
            return;
        };
        let next = !self.status_of(&sid).is_some_and(|s| s.recording);
        let sid_ret = sid.clone();
        self.run_blocking(
            cx,
            move |state| mock_recording_set(state, ws_id, sid, next),
            move |this, res, cx| {
                match res {
                    Ok(rec) => {
                        if let Some(st) = this.statuses.get_mut(&sid_ret) {
                            st.recording = rec.enabled;
                            st.recorded_count = rec.count;
                        }
                        this.status_msg = Some((
                            Tone::Accent,
                            if rec.enabled {
                                Tr(this.lang).mock().actions_proxy_recording_started()
                            } else {
                                Tr(this.lang).mock().actions_proxy_recording_stopped()
                            }
                            .to_owned(),
                        ));
                    }
                    Err(e) => this.status_msg = Some((Tone::Danger, e.message().to_owned())),
                }
                cx.notify();
            },
        );
    }
}
