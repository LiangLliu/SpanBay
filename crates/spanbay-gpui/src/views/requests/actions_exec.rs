//! HTTP/GraphQL execution, send-and-save-to-file, cancel, response formatting,
//! JSONPath filtering, save response body, and extract-to-environment.

use std::path::PathBuf;

use gpui_kit::{Context, SharedString, Window};
use spanbay_desktop::core::error::AppError;
use spanbay_desktop::core::model::script_result::ConsoleLevel;
use spanbay_desktop::core::response_viewer::{
    JsonPathFilterOutcomeDto, ResponseBodyFormat, detect_response_format,
};
use spanbay_desktop::core::{
    app::{
        BodySource, ExecuteDraftRequestInput, ResponseBodyEncoding, ai_request_cancel,
        execution_cancel, request_execute_draft, request_execute_draft_to_file,
        response_filter_jsonpath, response_format_body, response_save_handle_to_path,
        response_save_to_path, response_suggested_file_name,
    },
    time,
};
use spanbay_desktop::i18n::Tr;
use spanbay_desktop::services::SaveFileSpec;
use spanbay_desktop::state::palette::contains_case_insensitive;

use crate::bridge::{runtime, spawn_blocking_cancellable};
use crate::ui::Tone;

use super::RequestsView;
use super::exec_support::{ResponseBody, body_source_of, classify_error, this_status};
use super::model::{ActiveModal, OpenTab};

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
        let cancel_id = format!("req-exec-{}-{}", tid, time::now_ms());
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
                        Box::pin(request_execute_draft_to_file(
                            &state,
                            input,
                            Some(cancel_id),
                            path,
                        ))
                        .await
                    }
                    None => Box::pin(request_execute_draft(&state, input, Some(cancel_id))).await,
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
                            t.last_http_at_ms = Some(time::now_ms());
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
                            let pretty = response_format_body(state, body_src, default_fmt)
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
                        let task = spawn_blocking_cancellable(cx, fmt_work, fmt_done);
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
        let Some(tid) = self.active_tab_id.clone() else {
            return;
        };
        crate::ui::prompt_save_file_in(window, cx, spec, move |this, path, window, cx| {
            // Send the tab that asked for the file, even if the user switched meanwhile.
            if this.tab_req_mut(&tid).is_none() {
                return;
            }
            this.switch_to_tab(&tid, window, cx);
            this.send_active_request(None, Some(path), window, cx);
        });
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
                    ai_request_cancel(st, tok);
                } else {
                    execution_cancel(st, tok);
                }
                true
            }
            OpenTab::Runner(r) => {
                let Some(tok) = r.cancel_token.clone() else {
                    return false;
                };
                execution_cancel(runtime(cx).state(), tok);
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
        let Some(body) = tab.last_http.as_ref().map(ResponseBody::of) else {
            cx.notify();
            return;
        };
        let win = window.window_handle();
        let task_id = tid.clone();
        let task = spawn_blocking_cancellable(
            cx,
            move |state| {
                if !pretty {
                    let raw = SharedString::from(body.raw_text(state));
                    let cache = body.is_handle().then(|| raw.clone());
                    (raw, cache)
                } else {
                    match response_format_body(state, body.src.clone(), format) {
                        Ok(fmt) => {
                            let s = SharedString::from(fmt.text);
                            (s.clone(), Some(s))
                        }
                        Err(_) => (SharedString::from(body.raw_text(state)), None),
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
        let Some(body) = tab.last_http.as_ref().map(ResponseBody::of) else {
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
            let task = spawn_blocking_cancellable(
                cx,
                move |state| SharedString::from(body.raw_text(state)),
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
        let task = spawn_blocking_cancellable(
            cx,
            move |state| {
                if expr.starts_with('$') {
                    match response_filter_jsonpath(state, body.src, &expr) {
                        Ok(JsonPathFilterOutcomeDto::Filtered { text, mode }) => {
                            (true, SharedString::from(text), mode, true)
                        }
                        Ok(JsonPathFilterOutcomeDto::Error { message }) => {
                            (false, SharedString::default(), message, false)
                        }
                        Err(err) => (
                            false,
                            SharedString::default(),
                            err.message().to_owned(),
                            false,
                        ),
                    }
                } else {
                    let source_owned;
                    let source: &str = match &cached_fmt {
                        Some(s) => s.as_ref(),
                        None => {
                            source_owned = body.raw_text(state);
                            &source_owned
                        }
                    };
                    let q = expr.to_lowercase();
                    let matched: Vec<&str> = source
                        .lines()
                        .filter(|ln| contains_case_insensitive(ln, &q))
                        .collect();
                    let mode = Tr(lang).requests().act_lines_matched(matched.len());
                    let out = SharedString::from(matched.join("\n"));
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
        let Some(body) = tab.last_http.as_ref().map(ResponseBody::of) else {
            return;
        };
        let suggested = response_suggested_file_name(&tab.draft.name);
        let spec = SaveFileSpec {
            title: Some(crate::ui::tr(cx).requests().act_save_resp_title().into()),
            file_name: Some(suggested),
            filters: Vec::new(),
            starting_dir: None,
        };
        crate::ui::prompt_save_file(cx, spec, move |this, path, cx| {
            this.save_response_body_to(body, path, cx);
        });
    }

    fn save_response_body_to(&mut self, body: ResponseBody, path: PathBuf, cx: &mut Context<Self>) {
        self.run_blocking(
            cx,
            move |st| {
                let cap = st.settings().data.response_body_cap();
                match body.src {
                    BodySource::Handle(handle) => {
                        response_save_handle_to_path(st, &handle, Some(path))
                    }
                    BodySource::Base64(b64) => response_save_to_path(
                        st,
                        cap,
                        b64,
                        ResponseBodyEncoding::Base64,
                        Some(path),
                    ),
                    BodySource::Text(text) => {
                        response_save_to_path(st, cap, text, ResponseBodyEncoding::Text, Some(path))
                    }
                }
            },
            |this, res, cx| {
                match res {
                    Ok(saved) if saved.saved => {
                        crate::ui::push_toast(
                            spanbay_desktop::state::ToastKind::Success,
                            crate::ui::tr(cx)
                                .requests()
                                .act_saved_to(saved.path.unwrap_or_default()),
                            cx,
                        );
                    }
                    Ok(_) => {}
                    Err(err) => this_status(this, Tone::Danger, err.message().to_owned()),
                }
                cx.notify();
            },
        );
    }

    // Binary / Multipart file pickers & validation
}

#[cfg(all(test, feature = "test-support"))]
mod tests;
