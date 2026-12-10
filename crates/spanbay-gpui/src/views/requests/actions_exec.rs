//! HTTP/GraphQL execution, send-and-save-to-file, cancel, response formatting,
//! JSONPath filtering, save response body, and extract-to-environment.

use std::path::PathBuf;

use gpui_kit::{Context, SharedString, Window};
use spanbay_desktop::core::app::{
    BodySource, ExecuteDraftRequestInput, ResponseBodyEncoding, ai_request_cancel_impl,
    current_time_ms, execution_cancel_impl, request_execute_draft_impl,
    request_execute_draft_to_file_impl, response_filter_jsonpath_impl, response_format_body_impl,
    response_save_handle_to_path_impl, response_save_to_path_impl, response_suggested_file_name,
};
use spanbay_desktop::core::error::AppError;
use spanbay_desktop::core::executor::ExecutionResult;
use spanbay_desktop::core::model::script_result::ConsoleLevel;
use spanbay_desktop::core::response_viewer::{
    JsonPathFilterOutcomeDto, ResponseBodyFormat, detect_response_format,
};
use spanbay_desktop::services::{HostDialog as _, RfdDialog, SaveFileSpec};

use crate::bridge::{runtime, spawn_blocking_into};
use crate::ui::Tone;
use spanbay_desktop::state::palette::contains_case_insensitive;

use super::RequestsView;
use super::model::{ActiveModal, OpenTab, RequestFailureInfo};

impl RequestsView {
    pub fn send_active_request(
        &mut self,
        confirmed: Option<bool>,
        save_to_file: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.snapshot_active_tab(cx);
        let Some(tab) = self.active_req_mut() else {
            return;
        };
        if tab.sending || tab.ai_compare_running {
            return;
        }
        let tid = tab.tab_id.clone();
        let cancel_id = format!("req-exec-{}-{}", tid, current_time_ms());
        tab.sending = true;
        tab.cancel_token = Some(cancel_id.clone());
        tab.failure = None;
        let save_input = tab.to_save_input();
        self.response_tasks.remove(&tid);
        let method_lbl = save_input.method.as_str();
        let url_lbl = save_input.url.clone();
        let env_id = self.active_env_id.clone();
        let input = ExecuteDraftRequestInput {
            request: save_input,
            environment_id: env_id,
            confirmed,
            save_to_history: Some(true),
        };
        let win = window.window_handle();
        let save_path_for_modal = save_to_file.clone();

        self.run_async(
            cx,
            move |state| async move {
                match save_to_file {
                    Some(path) => {
                        Box::pin(request_execute_draft_to_file_impl(
                            &state,
                            input,
                            Some(cancel_id),
                            path,
                        ))
                        .await
                    }
                    None => {
                        Box::pin(request_execute_draft_impl(&state, input, Some(cancel_id))).await
                    }
                }
            },
            move |this, res, cx| {
                if let Some(t) = this.tab_req_response_mut(&tid) {
                    t.sending = false;
                    t.cancel_token = None;
                }
                match res {
                    Ok(exec) => {
                        let status_line = format!(
                            "{method_lbl} {} → {} {} ({} ms)",
                            exec.url, exec.status_code, exec.status_text, exec.elapsed_ms
                        );
                        let lvl = if exec.status_code < 400 {
                            ConsoleLevel::Info
                        } else {
                            ConsoleLevel::Warn
                        };
                        this.push_console("HTTP", lvl, status_line, None);
                        for c in &exec.console {
                            this.push_console(
                                "SCRIPT",
                                c.level,
                                c.message.clone(),
                                Some(c.source.clone()),
                            );
                        }
                        let resp_ct = exec
                            .headers
                            .iter()
                            .find(|h| h.key.eq_ignore_ascii_case("content-type"))
                            .map(|h| h.value.clone());
                        let suggested_view = exec.suggested_view;
                        let body_src = body_source_of(&exec);
                        let fallback_text = SharedString::from(exec.body_text.clone());
                        let preview_text = fallback_text.clone();

                        if let Some(t) = this.tab_req_response_mut(&tid) {
                            t.http_pretty = true;
                            t.http_formatted_text = None;
                            t.http_jsonpath_query.clear();
                            t.http_jsonpath_result = None;
                            t.last_http_at_ms = Some(current_time_ms());
                            t.last_http = Some(exec);
                        }
                        if this.active_tab_id.as_deref() == Some(tid.as_str()) {
                            let preview = fallback_text.clone();
                            let _ = win.update(cx, |_, window, cx| {
                                this.set_response_editor_value(preview, None, None, window, cx);
                            });
                        }
                        let tid_fmt = tid.clone();
                        let win_fmt = win;
                        let fmt_work = move |state: &spanbay_desktop::core::app::AppState| {
                            let default_fmt = match suggested_view {
                                spanbay_desktop::core::executor::SuggestedView::Image => {
                                    ResponseBodyFormat::Hex
                                }
                                _ => detect_response_format(resp_ct.as_deref(), &preview_text),
                            };
                            let pretty = response_format_body_impl(state, body_src, default_fmt)
                                .ok()
                                .map(|f| SharedString::from(f.text));
                            (default_fmt, pretty)
                        };
                        let fmt_done =
                            move |this: &mut Self,
                                  (default_fmt, formatted_shared): (
                                ResponseBodyFormat,
                                Option<SharedString>,
                            ),
                                  cx: &mut Context<Self>| {
                                this.response_tasks.remove(&tid_fmt);
                                let display_text =
                                    formatted_shared.clone().unwrap_or(fallback_text);
                                if let Some(t) = this.tab_req_response_mut(&tid_fmt) {
                                    t.http_format = default_fmt;
                                    t.http_formatted_text = formatted_shared;
                                }
                                if this.active_tab_id.as_deref() == Some(tid_fmt.as_str()) {
                                    let _ = win_fmt.update(cx, |_, window, cx| {
                                        this.set_response_editor_value(
                                            display_text,
                                            Some(crate::ui::highlighter_for_format(default_fmt)),
                                            None,
                                            window,
                                            cx,
                                        );
                                    });
                                }
                                cx.notify();
                            };
                        let task = spawn_blocking_into(cx, fmt_work, fmt_done);
                        this.response_tasks.insert(tid, task);
                    }
                    Err(AppError::ConfirmationRequired { message, .. }) => {
                        this.active_modal = Some(ActiveModal::ConfirmGuard {
                            tab_id: tid,
                            message,
                            is_ai: false,
                            is_runner: false,
                            save_to_file: save_path_for_modal,
                        });
                    }
                    Err(err) => {
                        let fail = classify_error(&err, crate::ui::active_language(cx));
                        this.push_console(
                            "ERROR",
                            ConsoleLevel::Error,
                            format!("{method_lbl} {url_lbl} — {}", fail.message),
                            Some(fail.kind_label.clone()),
                        );
                        if let Some(t) = this.tab_req_response_mut(&tid) {
                            t.failure = Some(fail);
                        }
                    }
                }
                cx.notify();
            },
        );
        cx.notify();
    }

    pub fn send_and_save_to_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let suggested = self
            .active_req()
            .map(|t| response_suggested_file_name(&t.draft.name))
            .unwrap_or_else(|| "response.bin".into());
        let spec = SaveFileSpec {
            title: Some(crate::ui::tr(cx).requests().act_send_save_title().into()),
            file_name: Some(suggested),
            filters: Vec::new(),
            starting_dir: None,
        };
        if let Some(path) = RfdDialog.save_file(&spec) {
            self.send_active_request(None, Some(path), window, cx);
        }
    }

    /// Cancels any active HTTP, AI, Compare, or Collection Runner execution owned by `tab`.
    pub(super) fn cancel_tab_execution(&self, tab: &OpenTab, cx: &Context<Self>) -> bool {
        match tab {
            OpenTab::Request(t) => {
                let Some(tok) = t.cancel_token.clone() else {
                    return false;
                };
                let rt = runtime(cx);
                let st = rt.state();
                if t.is_ai() || t.ai_compare_running {
                    ai_request_cancel_impl(st, tok);
                } else {
                    execution_cancel_impl(st, tok);
                }
                true
            }
            OpenTab::Runner(r) => {
                let Some(tok) = r.cancel_token.clone() else {
                    return false;
                };
                execution_cancel_impl(runtime(cx).state(), tok);
                true
            }
            _ => false,
        }
    }

    pub fn stop_active_request(&mut self, cx: &mut Context<Self>) {
        let Some(tab) = self.active_tab() else {
            return;
        };
        match tab {
            OpenTab::Request(_) => {
                if self.cancel_tab_execution(tab, cx) {
                    self.status_msg = Some((
                        Tone::Warning,
                        crate::ui::tr(cx).requests().act_stopping_request().into(),
                    ));
                    cx.notify();
                }
            }
            OpenTab::Runner(r) => {
                let tid = r.tab_id.clone();
                self.stop_collection_run(&tid, cx);
            }
            _ => {}
        }
    }

    pub fn set_http_response_format(
        &mut self,
        format: ResponseBodyFormat,
        pretty: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.active_req_mut() else {
            return;
        };
        let tid = tab.tab_id.clone();
        tab.http_format = format;
        tab.http_pretty = pretty;
        tab.http_jsonpath_result = None;
        let Some(resp) = tab.last_http.clone() else {
            cx.notify();
            return;
        };
        let win = window.window_handle();
        let task_id = tid.clone();
        let task = spawn_blocking_into(
            cx,
            move |state| {
                if !pretty {
                    let raw = SharedString::from(raw_response_text(state, &resp));
                    let cache = resp.body_handle.is_some().then(|| raw.clone());
                    (raw, cache)
                } else {
                    match response_format_body_impl(state, body_source_of(&resp), format) {
                        Ok(fmt) => {
                            let s = SharedString::from(fmt.text);
                            (s.clone(), Some(s))
                        }
                        Err(_) => (SharedString::from(raw_response_text(state, &resp)), None),
                    }
                }
            },
            move |this, (text, cache), cx| {
                this.response_tasks.remove(&tid);
                if let Some(t) = this.tab_req_response_mut(&tid) {
                    t.http_formatted_text = cache;
                }
                if this.active_tab_id.as_deref() == Some(tid.as_str()) {
                    let _ = win.update(cx, |_, window, cx| {
                        this.set_response_editor_value(
                            text,
                            Some(crate::ui::highlighter_for_format(format)),
                            None,
                            window,
                            cx,
                        );
                    });
                }
                cx.notify();
            },
        );
        self.response_tasks.insert(task_id, task);
    }

    pub fn toggle_http_response_wrap(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.active_req_mut() else {
            return;
        };
        tab.http_soft_wrap = !tab.http_soft_wrap;
        let wrap = tab.http_soft_wrap;
        self.response_editor
            .update(cx, |e, cx| e.set_soft_wrap(wrap, window, cx));
        cx.notify();
    }

    pub fn apply_jsonpath_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let expr = self.resp_filter_input.read(cx).value().trim().to_owned();
        let Some(tab) = self.active_req_mut() else {
            return;
        };
        let tid = tab.tab_id.clone();
        tab.http_jsonpath_query = expr.clone();
        if expr.is_empty() {
            tab.http_jsonpath_result = None;
        }
        let cached_fmt = tab.http_formatted_text.clone();
        let Some(resp) = tab.last_http.clone() else {
            return;
        };
        self.response_tasks.remove(&tid);
        if expr.is_empty() {
            if let Some(text) = cached_fmt {
                self.set_response_editor_value(text, None, None, window, cx);
                cx.notify();
                return;
            }
            let win = window.window_handle();
            let task_id = tid.clone();
            let task = spawn_blocking_into(
                cx,
                move |state| SharedString::from(raw_response_text(state, &resp)),
                move |this, text, cx| {
                    this.response_tasks.remove(&tid);
                    if this.active_tab_id.as_deref() == Some(tid.as_str()) {
                        let _ = win.update(cx, |_, window, cx| {
                            this.set_response_editor_value(text, None, None, window, cx);
                        });
                    }
                    cx.notify();
                },
            );
            self.response_tasks.insert(task_id, task);
            return;
        }
        let win = window.window_handle();
        let lang = crate::ui::active_language(cx);
        let task_id = tid.clone();
        let task = spawn_blocking_into(
            cx,
            move |state| {
                if expr.starts_with('$') {
                    match response_filter_jsonpath_impl(state, body_source_of(&resp), &expr) {
                        Ok(JsonPathFilterOutcomeDto::Filtered { text, mode }) => {
                            (true, text, mode, true)
                        }
                        Ok(JsonPathFilterOutcomeDto::Error { message }) => {
                            (false, String::new(), message, false)
                        }
                        Err(err) => (false, String::new(), err.message().to_owned(), false),
                    }
                } else {
                    let source_owned;
                    let source: &str = match &cached_fmt {
                        Some(s) => s.as_ref(),
                        None => {
                            source_owned = raw_response_text(state, &resp);
                            &source_owned
                        }
                    };
                    let q = expr.to_lowercase();
                    let matched: Vec<&str> = source
                        .lines()
                        .filter(|ln| contains_case_insensitive(ln, &q))
                        .collect();
                    let mode = crate::ui::Tr(lang)
                        .requests()
                        .act_lines_matched(matched.len());
                    let out = matched.join("\n");
                    (true, out, mode, false)
                }
            },
            move |this, (ok, text, mode, is_jsonpath), cx| {
                this.response_tasks.remove(&tid);
                if let Some(t) = this.tab_req_response_mut(&tid) {
                    t.http_jsonpath_result = Some((ok, text.clone(), mode));
                }
                if ok && this.active_tab_id.as_deref() == Some(tid.as_str()) {
                    let _ = win.update(cx, |_, window, cx| {
                        this.set_response_editor_value(
                            text,
                            is_jsonpath.then_some("json"),
                            None,
                            window,
                            cx,
                        );
                    });
                }
                cx.notify();
            },
        );
        self.response_tasks.insert(task_id, task);
    }

    pub fn save_response_body_to_file(&mut self, cx: &mut Context<Self>) {
        let Some(tab) = self.active_req() else {
            return;
        };
        let Some(resp) = tab.last_http.clone() else {
            return;
        };
        let suggested = response_suggested_file_name(&tab.draft.name);
        let spec = SaveFileSpec {
            title: Some(crate::ui::tr(cx).requests().act_save_resp_title().into()),
            file_name: Some(suggested),
            filters: Vec::new(),
            starting_dir: None,
        };
        let Some(path) = RfdDialog.save_file(&spec) else {
            return;
        };
        self.run_blocking(
            cx,
            move |st| {
                if let Some(handle) = &resp.body_handle {
                    response_save_handle_to_path_impl(st, handle, Some(path))
                } else if let Some(b64) = &resp.body_base64 {
                    let cap = st.settings().data.response_body_cap();
                    response_save_to_path_impl(
                        st,
                        cap,
                        b64.clone(),
                        ResponseBodyEncoding::Base64,
                        Some(path),
                    )
                } else {
                    let cap = st.settings().data.response_body_cap();
                    response_save_to_path_impl(
                        st,
                        cap,
                        resp.body_text.clone(),
                        ResponseBodyEncoding::Text,
                        Some(path),
                    )
                }
            },
            |this, res, cx| {
                match res {
                    Ok(saved) if saved.saved => {
                        this_status(
                            this,
                            Tone::Success,
                            crate::ui::tr(cx)
                                .requests()
                                .act_saved_to(saved.path.unwrap_or_default()),
                        );
                    }
                    Ok(_) => {}
                    Err(err) => this_status(this, Tone::Danger, err.message().to_owned()),
                }
                cx.notify();
            },
        );
    }

    // ── Binary / Multipart file pickers & validation ─────────────────────────
}

pub(super) fn this_status(view: &mut RequestsView, tone: Tone, msg: String) {
    view.status_msg = Some((tone, msg));
}

pub(super) fn raw_response_text(
    state: &spanbay_desktop::core::app::AppState,
    resp: &ExecutionResult,
) -> String {
    if resp.body_handle.is_some() {
        response_format_body_impl(state, body_source_of(resp), ResponseBodyFormat::Text)
            .map(|f| f.text)
            .unwrap_or_else(|_| resp.body_text.clone())
    } else {
        resp.body_text.clone()
    }
}

pub(super) fn body_source_of(resp: &ExecutionResult) -> BodySource {
    if let Some(handle) = &resp.body_handle {
        BodySource::Handle(handle.clone())
    } else if let Some(b64) = &resp.body_base64 {
        BodySource::Base64(b64.clone())
    } else {
        BodySource::Text(resp.body_text.clone())
    }
}

pub(super) fn classify_error(
    err: &AppError,
    lang: spanbay_desktop::core::model::settings::Language,
) -> RequestFailureInfo {
    let r = crate::ui::Tr(lang).requests();
    match err {
        AppError::Cancelled { bytes_received, .. } => RequestFailureInfo {
            kind_label: r.act_cancelled_kind().into(),
            message: match bytes_received {
                Some(b) if *b > 0 => r.act_stopped_with_bytes(b),
                _ => r.act_stopped_no_bytes().into(),
            },
            attempt_count: None,
            connect_phase: None,
            unresolved_keys: Vec::new(),
            history_unsaved: false,
            is_cancelled: true,
        },
        AppError::Validation {
            message,
            detail,
            keys,
        } => RequestFailureInfo {
            kind_label: r.act_validation_kind().into(),
            message: message.clone(),
            attempt_count: None,
            connect_phase: None,
            unresolved_keys: keys.as_deref().cloned().unwrap_or_default(),
            history_unsaved: detail.history_unsaved.unwrap_or(false),
            is_cancelled: false,
        },
        AppError::Network {
            message,
            connect_phase,
            attempt_count,
            detail,
            ..
        } => RequestFailureInfo {
            kind_label: r.act_network_kind().into(),
            message: message.clone(),
            attempt_count: *attempt_count,
            connect_phase: *connect_phase,
            unresolved_keys: Vec::new(),
            history_unsaved: detail.history_unsaved.unwrap_or(false),
            is_cancelled: false,
        },
        other => RequestFailureInfo {
            kind_label: r.act_exec_fail_kind().into(),
            message: other.message().to_owned(),
            attempt_count: None,
            connect_phase: None,
            unresolved_keys: Vec::new(),
            history_unsaved: false,
            is_cancelled: false,
        },
    }
}

#[cfg(test)]
#[cfg(feature = "test-support")]
mod response_line_count_tests {
    use std::sync::Arc;
    use std::time::Duration;

    use gpui_kit::{TestAppContext, VisualTestContext};
    use spanbay_desktop::core::app::settings_get_impl;
    use spanbay_desktop::core::executor::{CookieReport, ExecutionResult, SuggestedView};
    use spanbay_desktop::core::model::Workspace;
    use spanbay_desktop::core::response_viewer::ResponseBodyFormat;
    use spanbay_desktop::runtime::DesktopRuntime;
    use spanbay_desktop::theme::PaletteId;

    use super::RequestsView;
    use crate::bridge::CoreBridge;
    use crate::ui::{apply_palette, editor_line_count};
    use crate::views::requests::model::NewRequestKind;

    fn mock_json_response(body: &str) -> ExecutionResult {
        ExecutionResult {
            status_code: 200,
            status_text: "OK".into(),
            url: "https://example.test/items".into(),
            elapsed_ms: 8,
            attempt_count: 1,
            headers: Vec::new(),
            cookies: Vec::new(),
            body_text: body.to_owned(),
            body_size_bytes: body.len(),
            raw_body: None,
            body_handle: None,
            suggested_view: SuggestedView::default(),
            body_truncated: false,
            body_total_bytes: None,
            body_incomplete: None,
            saved_body_path: None,
            body_base64: None,
            raw_body_available: false,
            sent_request: None,
            assertion_results: Vec::new(),
            script_tests: Vec::new(),
            console: Vec::new(),
            script_error: None,
            next_request: None,
            stop_run: false,
            timing: Default::default(),
            call_chain: Default::default(),
            history_id: None,
            history_saved: false,
            ai: None,
            cookie_report: CookieReport::default(),
        }
    }

    #[gpui_kit::test]
    fn cached_response_line_count_tracks_format_filter_reset_and_tab_switch(
        cx: &mut TestAppContext,
    ) {
        cx.background_executor.allow_parking();
        let rt = Arc::new(DesktopRuntime::open_in_memory().unwrap());
        rt.state()
            .db()
            .write(|tx| {
                spanbay_desktop::core::store::workspace::save_workspace(
                    tx,
                    &Workspace::new("resp-lines-ws", "RespLines").unwrap(),
                )
            })
            .unwrap();
        let settings = settings_get_impl(rt.state());
        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(CoreBridge::new(Arc::clone(&rt)));
            apply_palette(PaletteId::Slate, false, &settings.appearance, cx);
        });
        let (view, visual) = cx.add_window_view(|window, cx| {
            RequestsView::new(Some("resp-lines-ws".into()), window, cx)
        });
        let wait_for =
            |visual: &mut VisualTestContext,
             pred: &dyn Fn(&RequestsView, &gpui_kit::App) -> bool| {
                for _ in 0..80 {
                    visual.run_until_parked();
                    if visual.update(|_, cx| pred(view.read(cx), cx)) {
                        return true;
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
                false
            };
        assert!(wait_for(visual, &|v, _| v.active_req().is_some()));

        // 1. Initial placeholder line count matches editor.
        let first_tab = visual.update(|_, cx| {
            let v = view.read(cx);
            assert_eq!(
                v.response_line_count,
                editor_line_count(&v.response_editor, cx)
            );
            v.active_tab_id.clone().unwrap()
        });

        // 2. Pretty JSON formatting updates cached line count (> 1 line).
        visual.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.active_req_mut().unwrap().last_http =
                    Some(mock_json_response(r#"{"a":1,"b":[2,3]}"#));
                v.set_http_response_format(ResponseBodyFormat::Json, true, window, cx);
            });
        });
        assert!(wait_for(visual, &|v, cx| {
            v.response_line_count > 1
                && v.response_line_count == editor_line_count(&v.response_editor, cx)
        }));
        let pretty_lines = visual.update(|_, cx| view.read(cx).response_line_count);

        // 3. Raw formatting drops cached line count back to 1.
        visual.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.set_http_response_format(ResponseBodyFormat::Json, false, window, cx);
            });
        });
        assert!(wait_for(visual, &|v, cx| {
            v.response_line_count == 1 && editor_line_count(&v.response_editor, cx) == 1
        }));

        // 4. JSONPath filter updates cached line count; clearing filter restores raw body count.
        visual.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.resp_filter_input
                    .update(cx, |i, cx| i.set_value("$.b", window, cx));
                v.apply_jsonpath_filter(window, cx);
            });
        });
        assert!(wait_for(visual, &|v, cx| {
            v.response_line_count == 4 && editor_line_count(&v.response_editor, cx) == 4
        }));
        visual.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.resp_filter_input
                    .update(cx, |i, cx| i.set_value("", window, cx));
                v.apply_jsonpath_filter(window, cx);
            });
        });
        assert!(wait_for(visual, &|v, cx| {
            v.response_line_count == 1 && editor_line_count(&v.response_editor, cx) == 1
        }));

        // 5. Switching to a fresh tab and back re-hydrates cached line count accurately.
        visual.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.set_http_response_format(ResponseBodyFormat::Json, true, window, cx);
            });
        });
        assert!(wait_for(visual, &|v, _| v.response_line_count == pretty_lines));
        visual.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.open_new_request_tab(NewRequestKind::Http, None, None, window, cx);
                assert_eq!(
                    v.response_line_count,
                    editor_line_count(&v.response_editor, cx)
                );
                v.switch_to_tab(&first_tab, window, cx);
                assert_eq!(v.response_line_count, pretty_lines);
                assert_eq!(
                    v.response_line_count,
                    editor_line_count(&v.response_editor, cx)
                );
            });
        });
        rt.shutdown_blocking();
    }
}
