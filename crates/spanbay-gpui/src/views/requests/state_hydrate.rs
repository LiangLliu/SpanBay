//! Hydrates shared GPUI editor widgets whenever the active tab changes.

use gpui_kit::{Context, SharedString, Window};
use spanbay_desktop::core::model::{AuthConfig, NetworkField, RequestBody};

use super::RequestsView;
use super::model::OpenTab;

impl RequestsView {
    /// Hydrates only the widgets used by the active tab, borrowing its data until setters copy it.
    pub fn hydrate_active_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pending_name_hydrate = false;
        self.hydrating = true;
        match self.active_tab() {
            Some(OpenTab::Request(tab)) => {
                self.name_input
                    .update(cx, |i, cx| i.set_value(tab.draft.name.clone(), window, cx));
                self.url_input
                    .update(cx, |i, cx| i.set_value(tab.draft.url.clone(), window, cx));
                self.pre_script_editor.update(cx, |e, cx| {
                    e.set_value(tab.draft.pre_request_script.clone(), window, cx)
                });
                self.post_script_editor.update(cx, |e, cx| {
                    e.set_value(tab.draft.test_script.clone(), window, cx)
                });
                self.docs_input.update(cx, |e, cx| {
                    e.set_value(tab.draft.description.clone(), window, cx)
                });
                self.hydrate_auth_inputs_inner(&tab.draft.auth, window, cx);
                self.hydrate_network_inputs_inner(&tab.draft.network_options, window, cx);
                if tab.is_ai() {
                    let model = tab
                        .draft
                        .ai
                        .as_ref()
                        .map(|a| a.target.model())
                        .unwrap_or_default();
                    let raw = match &tab.draft.body {
                        RequestBody::Json { content } | RequestBody::RawText { content, .. } => {
                            content.as_str()
                        }
                        _ => "",
                    };
                    self.ai_custom_url_input
                        .update(cx, |i, cx| i.set_value(tab.draft.url.clone(), window, cx));
                    self.ai_custom_model_input
                        .update(cx, |i, cx| i.set_value(model.to_owned(), window, cx));
                    self.ai_temp_input.update(cx, |i, cx| {
                        i.set_value(tab.ai_params.temperature.clone(), window, cx)
                    });
                    self.ai_max_tok_input.update(cx, |i, cx| {
                        i.set_value(tab.ai_params.max_tokens.clone(), window, cx)
                    });
                    self.ai_top_p_input.update(cx, |i, cx| {
                        i.set_value(tab.ai_params.top_p.clone(), window, cx)
                    });
                    self.ai_tools_editor.update(cx, |e, cx| {
                        e.set_value(tab.ai_tools_json.clone(), window, cx)
                    });
                    self.ai_raw_editor
                        .update(cx, |e, cx| e.set_value(raw.to_owned(), window, cx));
                } else {
                    let (body, highlighter, gql_vars, binary_path) = match &tab.draft.body {
                        RequestBody::Json { content } => (content.as_str(), "json", "", ""),
                        RequestBody::RawText { content, language } => {
                            let highlighter = match language {
                                Some(spanbay_desktop::core::model::RawLanguage::Javascript) => {
                                    "javascript"
                                }
                                Some(
                                    spanbay_desktop::core::model::RawLanguage::Html
                                    | spanbay_desktop::core::model::RawLanguage::Xml,
                                ) => "html",
                                _ => "plain",
                            };
                            (content.as_str(), highlighter, "", "")
                        }
                        RequestBody::Graphql {
                            query,
                            variables_json,
                            ..
                        } => (
                            query.as_str(),
                            "graphql",
                            variables_json.as_deref().unwrap_or_default(),
                            "",
                        ),
                        RequestBody::Binary { file_path, .. } => {
                            ("", "json", "", file_path.as_str())
                        }
                        _ => ("", "json", "", ""),
                    };
                    self.body_editor.update(cx, |e, cx| {
                        e.set_highlighter(highlighter, cx);
                        e.set_value(body.to_owned(), window, cx);
                    });
                    self.gql_vars_editor
                        .update(cx, |e, cx| e.set_value(gql_vars.to_owned(), window, cx));
                    self.binary_path_input
                        .update(cx, |i, cx| i.set_value(binary_path.to_owned(), window, cx));
                    // A failed filter never replaced the editor text, so it must not on return.
                    let filtered = tab
                        .http_jsonpath_result
                        .as_ref()
                        .filter(|(ok, _, _)| *ok)
                        .map(|(_, text, _)| text.clone());
                    let response: SharedString = if let Some(text) = &filtered {
                        text.clone()
                    } else if let Some(formatted) = &tab.http_formatted_text {
                        formatted.clone()
                    } else if let Some(response) = &tab.last_http {
                        response.body_text.clone().into()
                    } else {
                        crate::ui::tr(cx).requests().ph_resp_init().into()
                    };
                    let resp_hl = if filtered.is_some() && tab.http_jsonpath_query.starts_with('$')
                    {
                        "json"
                    } else {
                        crate::ui::highlighter_for_format(tab.http_format)
                    };
                    let resp_wrap = tab.http_soft_wrap;
                    self.resp_filter_input.update(cx, |i, cx| {
                        i.set_value(tab.http_jsonpath_query.clone(), window, cx)
                    });
                    self.set_response_editor_value(
                        response,
                        Some(resp_hl),
                        Some(resp_wrap),
                        window,
                        cx,
                    );
                }
            }
            Some(OpenTab::Runner(run)) => {
                self.runner_iter_input.update(cx, |i, cx| {
                    i.set_value(run.iterations.to_string(), window, cx)
                });
                self.runner_delay_input.update(cx, |i, cx| {
                    i.set_value(run.delay_ms.to_string(), window, cx)
                });
            }
            Some(OpenTab::Container(container)) => {
                self.container_name_input
                    .update(cx, |i, cx| i.set_value(container.name.clone(), window, cx));
                self.container_desc_input.update(cx, |i, cx| {
                    i.set_value(container.description.clone(), window, cx)
                });
                self.container_pre_editor.update(cx, |e, cx| {
                    e.set_value(container.pre_request_script.clone(), window, cx)
                });
                self.container_post_editor.update(cx, |e, cx| {
                    e.set_value(container.test_script.clone(), window, cx)
                });
                self.hydrate_auth_inputs_inner(&container.auth, window, cx);
            }
            None => {}
        }
        self.hydrating = false;
    }

    pub(super) fn set_response_editor_value(
        &mut self,
        text: impl Into<SharedString>,
        highlighter: Option<&'static str>,
        soft_wrap: Option<bool>,
        window: &mut Window,
        cx: &mut gpui_kit::App,
    ) {
        let text = text.into();
        self.response_editor.update(cx, |e, cx| {
            if let Some(hl) = highlighter {
                e.set_highlighter(hl, cx);
            }
            if let Some(wrap) = soft_wrap {
                e.set_soft_wrap(wrap, window, cx);
            }
            e.set_value(text, window, cx);
        });
        self.response_line_count = crate::ui::editor_line_count(&self.response_editor, cx);
    }

    /// Re-hydrates only the Network tab input boxes from the active request and current global
    /// settings without triggering user-edit un-inheritance.
    pub fn hydrate_network_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(net) = self.active_req().map(|t| t.draft.network_options.clone()) else {
            return;
        };
        let prev = self.hydrating;
        self.hydrating = true;
        self.hydrate_network_inputs_inner(&net, window, cx);
        self.hydrating = prev;
    }

    fn hydrate_network_inputs_inner(
        &self,
        net: &spanbay_desktop::core::model::NetworkOptions,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let global = &self.settings.network;
        let timeout = if net.inherit.contains(&NetworkField::TimeoutMs) {
            global.timeout_ms
        } else {
            net.timeout_ms
        };
        let retries = if net.inherit.contains(&NetworkField::RetryCount) {
            global.retry_count
        } else {
            net.retry_count
        };
        let max_redirs = if net.inherit.contains(&NetworkField::MaxRedirects) {
            global.max_redirects
        } else {
            net.max_redirects
        };
        let proxy = if net.inherit.contains(&NetworkField::ProxyUrl) {
            String::new()
        } else {
            net.proxy_url.clone().unwrap_or_default()
        };
        self.net_timeout_input
            .update(cx, |i, cx| i.set_value(timeout.to_string(), window, cx));
        self.net_total_timeout_input.update(cx, |i, cx| {
            i.set_value(
                net.total_timeout_ms
                    .map(|v| v.to_string())
                    .unwrap_or_default(),
                window,
                cx,
            )
        });
        self.net_retry_input
            .update(cx, |i, cx| i.set_value(retries.to_string(), window, cx));
        self.net_max_redir_input
            .update(cx, |i, cx| i.set_value(max_redirs.to_string(), window, cx));
        self.net_proxy_input
            .update(cx, |i, cx| i.set_value(proxy, window, cx));
    }

    pub fn hydrate_auth_inputs(
        &mut self,
        auth: &AuthConfig,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let prev = self.hydrating;
        self.hydrating = true;
        self.hydrate_auth_inputs_inner(auth, window, cx);
        self.hydrating = prev;
    }

    fn hydrate_auth_inputs_inner(
        &self,
        auth: &AuthConfig,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (v1, v2, v3, v4, v5, v6) = match auth {
            AuthConfig::Bearer { token_ref } => (
                token_ref.clone(),
                String::new(),
                String::new(),
                String::new(),
                String::new(),
                String::new(),
            ),
            AuthConfig::Basic {
                username,
                password_ref,
            } => (
                username.clone(),
                password_ref.clone(),
                String::new(),
                String::new(),
                String::new(),
                String::new(),
            ),
            AuthConfig::ApiKey { key, value_ref, .. } => (
                key.clone(),
                value_ref.clone(),
                String::new(),
                String::new(),
                String::new(),
                String::new(),
            ),
            AuthConfig::OAuth2 {
                access_token_url,
                client_id,
                client_secret_ref,
                username,
                password_ref,
                scope,
                authorization_url,
                ..
            } => (
                if password_ref.is_empty() {
                    username.clone()
                } else {
                    format!("{username}:{password_ref}")
                },
                access_token_url.clone(),
                client_id.clone(),
                client_secret_ref.clone(),
                scope.clone(),
                authorization_url.clone(),
            ),
            AuthConfig::Digest {
                username,
                password_ref,
            } => (
                username.clone(),
                password_ref.clone().unwrap_or_default(),
                String::new(),
                String::new(),
                String::new(),
                String::new(),
            ),
            AuthConfig::AwsSignatureV4 {
                access_key,
                secret_key_ref,
                region,
                service,
                session_token_ref,
            } => (
                access_key.clone(),
                secret_key_ref.clone().unwrap_or_default(),
                region.clone(),
                service.clone(),
                session_token_ref.clone().unwrap_or_default(),
                String::new(),
            ),
            _ => Default::default(),
        };
        self.auth_f1.update(cx, |i, cx| i.set_value(v1, window, cx));
        self.auth_f2.update(cx, |i, cx| i.set_value(v2, window, cx));
        self.auth_f3.update(cx, |i, cx| i.set_value(v3, window, cx));
        self.auth_f4.update(cx, |i, cx| i.set_value(v4, window, cx));
        self.auth_f5.update(cx, |i, cx| i.set_value(v5, window, cx));
        self.auth_f6.update(cx, |i, cx| i.set_value(v6, window, cx));
    }
}
