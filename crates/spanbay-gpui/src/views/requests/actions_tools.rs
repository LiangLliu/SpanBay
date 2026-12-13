//! Binary/multipart file pickers & validation, OAuth 2.0 token card actions,
//! saved response examples, cURL/code snippet generation, and Ask Agent handoff builders.

use gpui_kit::{Context, Window};

use spanbay_desktop::core::app::request_code_snippet_impl;
use spanbay_desktop::core::app::{
    DefineVariableInput, OAuthTokenInput, VariableScope, environment_variable_define,
    oauth_token_clear_impl, oauth_token_fetch_impl, oauth_token_refresh_impl,
    oauth_token_status_impl, oauth_token_store_as_impl,
    request_body_validate_file_path_with_context_impl,
};
use spanbay_desktop::core::model::models::RequestExample;
use spanbay_desktop::core::model::{FormPart, KeyValue, Request, RequestBody};
use spanbay_desktop::core::snippets::{SnippetLanguage, SnippetMode, SnippetOptions};
use spanbay_desktop::services::FilePickerSpec;

use super::RequestsView;
use super::model::{ActiveModal, RequestsHandoff};
use crate::bridge::spawn_blocking_into;
use crate::ui::{Tone, tr};
use crate::views::chat::facts_context;

impl RequestsView {
    pub fn pick_binary_body_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tid) = self.active_req().map(|t| t.tab_id.clone()) else {
            return;
        };
        let spec = FilePickerSpec {
            title: Some(crate::ui::tr(cx).requests().act_pick_binary_title().into()),
            ..Default::default()
        };
        // The OS sheet is async: the result belongs to the tab that opened it.
        crate::ui::prompt_pick_file_in(window, cx, spec, move |this, path, window, cx| {
            let path_str = path.to_string_lossy().to_string();
            let Some(tab) = this.tab_req_mut(&tid) else {
                return;
            };
            tab.draft.body = RequestBody::Binary {
                file_path: path_str.clone(),
                content_type: None,
            };
            tab.recompute_dirty();
            if this.active_tab_id.as_deref() == Some(tid.as_str()) {
                this.binary_path_input
                    .update(cx, |i, cx| i.set_value(path_str, window, cx));
                this.validate_binary_body_file(cx);
            }
            cx.notify();
        });
    }

    pub fn validate_binary_body_file(&mut self, cx: &mut Context<Self>) {
        let Some(ws_id) = self.workspace_id.clone() else {
            return;
        };
        let Some(tab) = self.active_req() else {
            return;
        };
        let tid = tab.tab_id.clone();
        let path = self.binary_path_input.read(cx).value().to_string();
        let env_id = self.active_env_id.clone();
        let req_id = tab
            .saved_request_id
            .clone()
            .unwrap_or_else(|| tab.draft.id.as_str().to_owned());
        self.run_blocking(
            cx,
            move |state| {
                request_body_validate_file_path_with_context_impl(
                    state, ws_id, req_id, env_id, path,
                )
            },
            move |this, res, cx| {
                if let Some(t) = this.tab_req_mut(&tid) {
                    if let Ok(v) = res {
                        t.binary_validation = Some(v);
                    }
                    cx.notify();
                }
            },
        );
    }

    pub fn pick_multipart_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let spec = FilePickerSpec {
            title: Some(
                crate::ui::tr(cx)
                    .requests()
                    .act_pick_multipart_title()
                    .into(),
            ),
            ..Default::default()
        };
        let tid = self.active_tab_id.clone();
        crate::ui::prompt_pick_file_in(window, cx, spec, move |this, path, window, cx| {
            // The shared part-file input now edits another tab: drop the stale pick.
            if this.active_tab_id != tid {
                return;
            }
            let s = path.to_string_lossy().to_string();
            this.kv_file_input
                .update(cx, |i, cx| i.set_value(s, window, cx));
        });
    }

    pub fn add_multipart_part(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let key = self.kv_key_input.read(cx).value().trim().to_owned();
        let val = self.kv_val_input.read(cx).value().to_string();
        let fp = self.kv_file_input.read(cx).value().trim().to_owned();
        if key.is_empty() {
            return;
        }
        if let Some(tab) = self.active_req_mut()
            && let RequestBody::Multipart { parts } = &mut tab.draft.body
        {
            parts.push(FormPart {
                key,
                value: val,
                file_path: (!fp.is_empty()).then_some(fp),
                enabled: true,
            });
            tab.recompute_dirty();
        }
        self.kv_key_input
            .update(cx, |i, cx| i.set_value("", window, cx));
        self.kv_val_input
            .update(cx, |i, cx| i.set_value("", window, cx));
        self.kv_file_input
            .update(cx, |i, cx| i.set_value("", window, cx));
        cx.notify();
    }

    // ── OAuth 2.0 Token Card ─────────────────────────────────────────────────

    fn build_oauth_input(&self, _cx: &Context<Self>) -> Option<(String, OAuthTokenInput)> {
        let ws = self.workspace_id.clone()?;
        let tab = self.active_req()?;
        Some((
            tab.tab_id.clone(),
            OAuthTokenInput {
                workspace_id: ws,
                environment_id: self.active_env_id.clone(),
                collection_id: tab
                    .draft
                    .collection_id
                    .as_ref()
                    .map(|c| c.as_str().to_owned()),
                request_id: tab.saved_request_id.clone(),
                auth: tab.draft.auth.clone(),
            },
        ))
    }

    pub fn oauth_refresh_status(&mut self, cx: &mut Context<Self>) {
        self.snapshot_active_tab(cx);
        let Some((tid, input)) = self.build_oauth_input(cx) else {
            return;
        };
        self.run_blocking(
            cx,
            move |state| oauth_token_status_impl(state, &input).ok().flatten(),
            move |this, info, cx| {
                if let Some(t) = this.tab_req_mut(&tid) {
                    t.oauth_token_info = info;
                    cx.notify();
                }
            },
        );
    }

    pub fn oauth_fetch_token(&mut self, is_refresh: bool, cx: &mut Context<Self>) {
        self.snapshot_active_tab(cx);
        let Some((tid, input)) = self.build_oauth_input(cx) else {
            return;
        };
        if let Some(t) = self.tab_req_mut(&tid) {
            t.oauth_busy = true;
        }
        cx.notify();
        self.run_async(
            cx,
            move |state| async move {
                if is_refresh {
                    oauth_token_refresh_impl(&state, input, None).await
                } else {
                    oauth_token_fetch_impl(&state, input, None).await
                }
            },
            move |this, res, cx| {
                if let Some(t) = this.tab_req_mut(&tid) {
                    t.oauth_busy = false;
                    match res {
                        Ok(info) => {
                            t.oauth_token_info = Some(info);
                            crate::ui::push_toast(
                                spanbay_desktop::state::ToastKind::Success,
                                crate::ui::tr(cx).requests().act_oauth_fetched(),
                                cx,
                            );
                        }
                        Err(err) => {
                            this.status_msg = Some((Tone::Danger, err.message().to_owned()));
                        }
                    }
                }
                cx.notify();
            },
        );
    }

    pub fn oauth_clear_token(&mut self, cx: &mut Context<Self>) {
        self.snapshot_active_tab(cx);
        let Some((tid, input)) = self.build_oauth_input(cx) else {
            return;
        };
        self.run_blocking(
            cx,
            move |state| oauth_token_clear_impl(state, &input),
            move |this, res, cx| {
                if res.is_ok()
                    && let Some(t) = this.tab_req_mut(&tid)
                {
                    t.oauth_token_info = None;
                    crate::ui::push_toast(
                        spanbay_desktop::state::ToastKind::Success,
                        crate::ui::tr(cx).requests().act_oauth_cleared(),
                        cx,
                    );
                }
                cx.notify();
            },
        );
    }

    pub fn oauth_store_token_as_var(&mut self, cx: &mut Context<Self>) {
        self.snapshot_active_tab(cx);
        let var_name = self.oauth_var_input.read(cx).value().trim().to_owned();
        if var_name.is_empty() {
            return;
        }
        let Some((_, input)) = self.build_oauth_input(cx) else {
            return;
        };
        self.run_blocking(
            cx,
            move |state| oauth_token_store_as_impl(state, &input, &var_name),
            move |this, res, cx| {
                match res {
                    Ok(()) => {
                        crate::ui::push_toast(
                            spanbay_desktop::state::ToastKind::Success,
                            crate::ui::tr(cx).requests().act_oauth_saved_var(),
                            cx,
                        );
                        this.reload_resolved_vars(cx);
                    }
                    Err(err) => this.status_msg = Some((Tone::Danger, err.message().to_owned())),
                }
                cx.notify();
            },
        );
    }

    // ── Response Examples & Ask Agent Handoff ────────────────────────────────

    pub fn save_current_response_as_example(&mut self, cx: &mut Context<Self>) {
        let Some(tab) = self.active_req_mut() else {
            return;
        };
        let Some(resp) = &tab.last_http else {
            return;
        };
        let (example, _) = RequestExample {
            name: format!("{} {}", resp.status_code, resp.status_text),
            status: resp.status_code,
            headers: resp
                .headers
                .iter()
                .map(|h| KeyValue {
                    key: h.key.clone(),
                    value: h.value.clone(),
                    enabled: true,
                    description: None,
                })
                .collect(),
            body: resp.body_text.clone(),
        }
        .capped();
        if tab.draft.examples.len() >= 20 {
            tab.draft.examples.remove(0);
        }
        tab.draft.examples.push(example);
        tab.recompute_dirty();
        crate::ui::push_toast(
            spanbay_desktop::state::ToastKind::Success,
            crate::ui::tr(cx).requests().act_added_example(),
            cx,
        );
        cx.notify();
    }

    pub fn handoff_ask_agent_http(&self, cx: &mut Context<Self>) {
        let Some(tab) = self.active_req() else {
            return;
        };
        let method = tab.draft.method.as_str();
        let mut facts = vec![("request", format!("{method} {}", tab.draft.url))];
        let mut exchange = None;
        let mut outcome = String::new();
        if let Some(resp) = &tab.last_http {
            outcome = resp.status_code.to_string();
            facts.push(("status", format!("{outcome} {}", resp.status_text)));
            facts.push(("final_url", resp.url.clone()));
            let size = format!("{} ms, {} bytes", resp.elapsed_ms, resp.body_size_bytes);
            facts.push(("timing", size));
            // The core cuts the body to the "Ask agent" budget.
            exchange = Some(resp.body_text.clone());
        } else if let Some(fail) = &tab.failure {
            outcome.clone_from(&fail.kind_label);
            facts.push(("failure", format!("{}: {}", fail.kind_label, fail.message)));
        }
        let title = format!("Response: {method} {} {outcome}", tab.draft.name)
            .trim_end()
            .to_owned();
        self.emit_handoff(
            RequestsHandoff::AskAgent {
                context: facts_context(&title, &facts, exchange),
                title,
                prompt: tr(cx).requests().act_ask_agent_http_intro(),
            },
            cx,
        );
    }

    pub fn handoff_ask_agent_ai(&self, cx: &mut Context<Self>) {
        let Some(tab) = self.active_req() else {
            return;
        };
        let mut facts = vec![("request", tab.draft.name.clone())];
        let mut exchange = None;
        let mut title = format!("AI response: {}", tab.draft.name);
        if let Some(ai) = &tab.last_ai {
            title = format!("AI response: {} {}", ai.model, ai.status.label());
            facts.push(("model", ai.model.clone()));
            facts.push(("status", ai.status.label().to_owned()));
            let http = ai
                .http_status
                .map_or_else(|| "—".to_owned(), |c| c.to_string());
            facts.push(("http_status", http));
            facts.push(("elapsed", format!("{} ms", ai.total_ms)));
            if let Some(message) = &ai.message {
                facts.push(("message", message.clone()));
            }
            exchange = Some(ai.reply.clone());
        }
        self.emit_handoff(
            RequestsHandoff::AskAgent {
                context: facts_context(&title, &facts, exchange),
                title,
                prompt: tr(cx).requests().act_ask_agent_ai_intro(),
            },
            cx,
        );
    }

    // ── Code Snippets ────────────────────────────────────────────────────────

    pub fn copy_request_as_curl(&mut self, req: &Request, cx: &mut Context<Self>) {
        let opts = SnippetOptions {
            mode: SnippetMode::Values,
            environment_id: self.active_env_id.clone(),
        };
        let req_clone = req.clone();
        self.run_blocking(
            cx,
            move |state| {
                request_code_snippet_impl(state, &req_clone, SnippetLanguage::Curl, &opts)
                    .unwrap_or_else(|e| format!("# {}", e.message()))
            },
            |_, code, cx| {
                let msg = tr(cx).requests().act_copied_curl();
                crate::ui::copy_with_feedback(&code, msg, cx);
                cx.notify();
            },
        );
    }

    pub fn copy_saved_request_as_curl(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(workspace_id) = self.workspace_id.clone() else {
            return;
        };
        let environment_id = self.active_env_id.clone();
        self.run_blocking(
            cx,
            move |state| {
                let Some(request) =
                    spanbay_desktop::core::app::request_get_impl(state, &workspace_id, &id)?
                else {
                    return Ok(None);
                };
                let opts = SnippetOptions {
                    mode: SnippetMode::Values,
                    environment_id,
                };
                Ok::<_, spanbay_desktop::core::error::AppError>(Some(
                    request_code_snippet_impl(state, &request, SnippetLanguage::Curl, &opts)
                        .unwrap_or_else(|e| format!("# {}", e.message())),
                ))
            },
            |this, res, cx| match res {
                Ok(Some(code)) => {
                    let msg = tr(cx).requests().act_copied_curl();
                    crate::ui::copy_with_feedback(&code, msg, cx);
                    cx.notify();
                }
                Ok(None) => {}
                Err(err) => {
                    this.status_msg = Some((Tone::Danger, err.message().to_owned()));
                    cx.notify();
                }
            },
        );
    }

    pub fn open_code_snippets_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.snapshot_active_tab(cx);
        self.active_modal = Some(ActiveModal::CodeSnippets { values_mode: true });
        self.refresh_snippet(self.snippet_lang, true, window, cx);
    }

    pub fn refresh_snippet(
        &mut self,
        lang: SnippetLanguage,
        values_mode: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.snippet_lang = lang;
        let Some(tab) = self.active_req() else {
            return;
        };
        let draft = tab.draft.clone();
        let opts = SnippetOptions {
            mode: if values_mode {
                SnippetMode::Values
            } else {
                SnippetMode::Template
            },
            environment_id: self.active_env_id.clone(),
        };
        let hl = match lang {
            SnippetLanguage::Curl => "bash",
            SnippetLanguage::Fetch | SnippetLanguage::Axios => "javascript",
            SnippetLanguage::Python => "python",
            SnippetLanguage::Go => "go",
            SnippetLanguage::Java => "java",
            SnippetLanguage::Csharp => "csharp",
            SnippetLanguage::Ruby => "ruby",
            SnippetLanguage::Php => "php",
        };
        let win = window.window_handle();
        let task = spawn_blocking_into(
            cx,
            move |state| {
                request_code_snippet_impl(state, &draft, lang, &opts)
                    .unwrap_or_else(|e| format!("// {}", e.message()))
            },
            move |this, code, cx| {
                let _ = win.update(cx, |_, window, cx| {
                    this.snippet_editor.update(cx, |e, cx| {
                        e.set_highlighter(hl, cx);
                        e.set_value(code, window, cx);
                    });
                });
                cx.notify();
            },
        );
        self.snippet_task = Some(task);
    }

    pub fn open_extract_variable_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.active_req() else {
            return;
        };
        let val = tab
            .http_jsonpath_result
            .as_ref()
            .filter(|(ok, txt, _)| *ok && !txt.trim().is_empty())
            .map(|(_, txt, _)| txt.trim().trim_matches('"').to_owned())
            .or_else(|| {
                tab.last_http
                    .as_ref()
                    .map(|r| r.body_text.chars().take(200).collect())
            })
            .unwrap_or_default();
        self.focus_modal_name_input("extracted_var".into(), window, cx);
        self.active_modal = Some(ActiveModal::ExtractVariable {
            value: val,
            is_secret: false,
            use_globals: self.active_env_id.is_none(),
        });
        cx.notify();
    }

    pub fn commit_extract_variable(
        &mut self,
        key: String,
        value: String,
        is_secret: bool,
        use_globals: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(ws_id) = self.workspace_id.clone() else {
            return;
        };
        let (scope, owner_id) = if use_globals {
            (VariableScope::Global, None)
        } else {
            (VariableScope::Environment, self.active_env_id.clone())
        };
        let key_label = key.trim().to_owned();
        let input = DefineVariableInput {
            workspace_id: ws_id.clone(),
            scope,
            owner_id,
            key: key_label.clone(),
            value,
            is_secret,
        };
        self.run_blocking(
            cx,
            move |state| environment_variable_define(state, input, "response-extract"),
            move |this, res, cx| {
                match res {
                    Ok(done) => {
                        this.active_modal = None;
                        crate::ui::push_toast(
                            spanbay_desktop::state::ToastKind::Success,
                            crate::ui::tr(cx).requests().act_extracted_var(
                                format!("{{{{{key_label}}}}}"),
                                format!("{:?}", done.scope),
                            ),
                            cx,
                        );
                        this.reload_workspace_no_window(ws_id, cx);
                    }
                    Err(err) => this.status_msg = Some((Tone::Danger, err.message().to_owned())),
                }
                cx.notify();
            },
        );
    }
}
