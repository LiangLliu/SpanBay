//! Opening saved requests and externally captured drafts.

use gpui_kit::{Context, Window};

use spanbay_desktop::core::id::prefixed_uuid;
use spanbay_desktop::core::model::{NetworkOptions, Request};

use super::RequestsView;
use super::model::OpenTab;

impl RequestsView {
    pub fn open_saved_request_by_id(
        &mut self,
        request_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cancel_pending_open();
        if let Some(tab_id) = self.tabs.iter().find_map(|tab| match tab {
            OpenTab::Request(tab)
                if tab.saved_request_id.as_deref() == Some(request_id.as_str()) =>
            {
                Some(tab.tab_id.clone())
            }
            _ => None,
        }) {
            self.switch_to_tab(&tab_id, window, cx);
            return;
        }
        let expected_workspace = self.workspace_id.clone();
        let known_here = self.requests.iter().any(|row| row.id == request_id);
        let generation = self.open_request_generation;
        let win = window.window_handle();
        let task = crate::bridge::spawn_blocking_into(
            cx,
            move |state| {
                let known_ws = known_here
                    .then_some(expected_workspace.as_deref())
                    .flatten();
                spanbay_desktop::core::app::request_get_any_workspace_impl(
                    state,
                    &request_id,
                    known_ws,
                )
            },
            {
                let expected_workspace = self.workspace_id.clone();
                move |this,
                      found: Result<Option<Request>, spanbay_desktop::core::error::AppError>,
                      cx| {
                    if this.open_request_generation != generation
                        || this.workspace_id != expected_workspace
                    {
                        return;
                    }
                    let req = match found {
                        Ok(Some(req)) => req,
                        Ok(None) => {
                            this.status_msg = Some((
                                crate::ui::Tone::Warning,
                                crate::ui::tr(cx).requests().act_request_not_found().into(),
                            ));
                            cx.notify();
                            return;
                        }
                        Err(err) => {
                            this.status_msg =
                                Some((crate::ui::Tone::Danger, err.message().to_owned()));
                            cx.notify();
                            return;
                        }
                    };
                    if this.workspace_id.as_deref() != Some(req.workspace_id.as_str()) {
                        this.emit_handoff(
                            super::model::RequestsHandoff::OpenRequestInWorkspace {
                                workspace_id: req.workspace_id.as_str().to_owned(),
                                request_id: req.id.as_str().to_owned(),
                            },
                            cx,
                        );
                        return;
                    }
                    this.upsert_sidebar_request(&req);
                    let target_workspace = this.workspace_id.clone();
                    let generation = this.open_request_generation;
                    let weak = cx.entity().downgrade();
                    cx.defer(move |cx| {
                        let _ = win.update(cx, |_, window, cx| {
                            if let Some(view) = weak.upgrade() {
                                view.update(cx, |this, cx| {
                                    if this.workspace_id == target_workspace
                                        && this.open_request_generation == generation
                                    {
                                        this.open_request_tab(&req, window, cx);
                                    }
                                });
                            }
                        });
                    });
                }
            },
        );
        self.open_request_task = Some(task);
    }
    pub fn open_ai_client_draft(
        &mut self,
        draft: spanbay_desktop::core::llm::capture::ApiClientDraft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ws_id) = self.workspace_id.clone() else {
            return;
        };
        let req = match draft.target {
            spanbay_desktop::core::llm::capture::ApiClientTarget::Provider {
                provider_id,
                model,
            } => {
                let mut r = super::model::default_ai_request(
                    &ws_id,
                    &draft.title,
                    Some((
                        &provider_id,
                        &model,
                        draft.protocol.as_str(),
                        "/chat/completions",
                    )),
                )
                .or_else(|| {
                    Request::new(prefixed_uuid("req-ai"), &ws_id, draft.title.clone(), "").ok()
                });
                if let Some(ref mut req) = r
                    && !draft.body.trim().is_empty()
                {
                    req.body = spanbay_desktop::core::model::RequestBody::Json {
                        content: draft.body,
                    };
                }
                r
            }
            spanbay_desktop::core::llm::capture::ApiClientTarget::Custom { url } => {
                Request::new(prefixed_uuid("req-ai"), &ws_id, draft.title, url)
                    .ok()
                    .map(|mut r| {
                        r.method = spanbay_desktop::core::model::HttpMethod::Post;
                        if !draft.body.trim().is_empty() {
                            r.body = spanbay_desktop::core::model::RequestBody::Json {
                                content: draft.body,
                            };
                        }
                        r
                    })
            }
        };
        if let Some(mut r) = req {
            r.network_options = NetworkOptions::from(&self.settings.network);
            self.open_external_draft_request(r, window, cx);
        }
    }
}
