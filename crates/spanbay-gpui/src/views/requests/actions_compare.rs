//! Multi-model AI comparison: modal setup, preflight cost estimate, and streaming compare run.

use gpui_kit::Context;
use spanbay_desktop::core::app::{
    AiCompareEvent, AiCompareRunInput, ai_compare_estimate_impl, ai_compare_run_impl,
    current_time_ms,
};
use spanbay_desktop::core::model::ai_request::CompareModel;
use spanbay_desktop::core::model::script_result::ConsoleLevel;
use spanbay_desktop::streams::channel_sink;

use crate::bridge::{spawn_blocking_into, subscribe_stream_into};
use crate::ui::Tone;

use super::RequestsView;
use super::model::{ActiveModal, AiRespTab};

impl RequestsView {
    pub fn open_compare_models_modal(&mut self, cx: &mut Context<Self>) {
        self.snapshot_active_tab(cx);
        let Some(tab) = self.active_req() else {
            return;
        };
        let tid = tab.tab_id.clone();
        let mut selected: Vec<(String, String)> = tab
            .draft
            .ai
            .as_ref()
            .map(|a| {
                a.compare_models
                    .iter()
                    .map(|m| (m.provider_id.clone(), m.model.clone()))
                    .collect()
            })
            .unwrap_or_default();
        if selected.is_empty()
            && let Some((pid, _, _, mid)) = self.first_enabled_model_tuple()
        {
            selected.push((pid, mid));
        }
        self.active_modal = Some(ActiveModal::CompareModels {
            tab_id: tid,
            selected,
            concurrency: 3,
            estimate: None,
            error: None,
        });
        self.refresh_compare_estimate(cx);
        cx.notify();
    }

    pub fn toggle_compare_model(&mut self, pid: String, mid: String, cx: &mut Context<Self>) {
        if let Some(ActiveModal::CompareModels { selected, .. }) = &mut self.active_modal {
            if let Some(pos) = selected.iter().position(|(p, m)| *p == pid && *m == mid) {
                selected.remove(pos);
            } else if selected.len() < 12 {
                selected.push((pid, mid));
            }
        }
        self.refresh_compare_estimate(cx);
        cx.notify();
    }

    pub fn refresh_compare_estimate(&mut self, cx: &mut Context<Self>) {
        let Some(ws_id) = self.workspace_id.clone() else {
            return;
        };
        let Some(ActiveModal::CompareModels {
            tab_id,
            selected,
            concurrency,
            ..
        }) = self.active_modal.clone()
        else {
            return;
        };
        if selected.is_empty() {
            if let Some(ActiveModal::CompareModels { estimate, .. }) = &mut self.active_modal {
                *estimate = None;
            }
            return;
        }
        let Some(tab) = self.tabs.iter().find_map(|t| match t {
            super::model::OpenTab::Request(r) if r.tab_id == tab_id => Some(r),
            _ => None,
        }) else {
            return;
        };
        let input = AiCompareRunInput {
            workspace_id: ws_id,
            request_id: None,
            request: Some(tab.to_save_input()),
            environment_id: self.active_env_id.clone(),
            confirmed: Some(true),
            keep_exchange: tab.ai_params.keep_exchange,
            models: selected
                .into_iter()
                .map(|(provider_id, model)| CompareModel { provider_id, model })
                .collect(),
            concurrency,
        };
        let task = spawn_blocking_into(
            cx,
            move |state| ai_compare_estimate_impl(state, &input),
            |this, res, cx| {
                match res {
                    Ok(est) => {
                        if let Some(ActiveModal::CompareModels {
                            estimate, error, ..
                        }) = &mut this.active_modal
                        {
                            *estimate = Some(est);
                            *error = None;
                        }
                    }
                    Err(err) => {
                        if let Some(ActiveModal::CompareModels {
                            estimate, error, ..
                        }) = &mut this.active_modal
                        {
                            *estimate = None;
                            *error = Some(err.message().to_owned());
                        }
                    }
                }
                cx.notify();
            },
        );
        self.compare_est_task = Some(task);
    }

    pub fn start_ai_compare(&mut self, cx: &mut Context<Self>) {
        let Some(ws_id) = self.workspace_id.clone() else {
            return;
        };
        let Some(ActiveModal::CompareModels {
            tab_id,
            selected,
            concurrency,
            ..
        }) = self.active_modal.take()
        else {
            return;
        };
        if selected.is_empty() {
            return;
        }
        let compare_models: Vec<CompareModel> = selected
            .into_iter()
            .map(|(provider_id, model)| CompareModel { provider_id, model })
            .collect();
        let env_id = self.active_env_id.clone();
        let Some(tab) = self.tab_req_mut(&tab_id) else {
            return;
        };
        if tab.sending || tab.ai_compare_running {
            return;
        }
        if let Some(ai) = &mut tab.draft.ai {
            ai.compare_models = compare_models.clone();
        }
        tab.ai_compare_running = true;
        tab.ai_compare_live_rows.clear();
        tab.ai_compare_result = None;
        tab.ai_resp_tab = AiRespTab::Compare;
        let cancel_id = format!("ai-cmp-{}-{}", tab_id, current_time_ms());
        tab.cancel_token = Some(cancel_id.clone());
        let input = AiCompareRunInput {
            workspace_id: ws_id,
            request_id: None,
            request: Some(tab.to_save_input()),
            environment_id: env_id,
            confirmed: Some(true),
            keep_exchange: tab.ai_params.keep_exchange,
            models: compare_models,
            concurrency,
        };

        let (sink, rx) = channel_sink::<AiCompareEvent>();
        let tid_s = tab_id.clone();
        let sub = subscribe_stream_into(cx, rx, 16, move |this, events, cx| {
            for ev in events {
                match ev {
                    AiCompareEvent::RowDone { row, .. } => {
                        if let Some(t) = this.tab_req_response_mut(&tid_s) {
                            t.ai_compare_live_rows.push(*row);
                        }
                    }
                    AiCompareEvent::Done { result } => {
                        if let Some(t) = this.tab_req_response_mut(&tid_s) {
                            t.ai_compare_result = Some(*result);
                        }
                    }
                    _ => {}
                }
            }
            cx.notify();
        });
        self.compare_stream_tasks.insert(tab_id.clone(), sub);

        let tid_r = tab_id.clone();
        self.run_async(
            cx,
            move |state| async move {
                ai_compare_run_impl(&state, input, Some(cancel_id), sink.as_ref()).await
            },
            move |this, res, cx| {
                this.compare_stream_tasks.remove(&tid_r);
                if let Some(t) = this.tab_req_response_mut(&tid_r) {
                    t.ai_compare_running = false;
                    t.cancel_token = None;
                    match res {
                        Ok(done) => {
                            let n = done.rows.len();
                            t.ai_compare_result = Some(done);
                            this.push_console(
                                "AI",
                                ConsoleLevel::Info,
                                crate::ui::tr(cx).requests().act_compare_done(n),
                                None,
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
        cx.notify();
    }
}

#[cfg(all(test, feature = "test-support"))]
mod compare_cancel_tests {
    use std::sync::Arc;

    use gpui_kit::TestAppContext;
    use spanbay_desktop::core::app::{settings_get_impl, workspace_create_impl};
    use spanbay_desktop::runtime::DesktopRuntime;
    use spanbay_desktop::theme::PaletteId;

    use crate::bridge::CoreBridge;
    use crate::ui::apply_palette;
    use crate::views::requests::RequestsView;
    use crate::views::requests::model::{OpenTab, RequestTabState, default_ai_request};

    #[gpui_kit::test]
    fn closing_tab_and_switching_workspace_cancel_active_compare_token(cx: &mut TestAppContext) {
        cx.background_executor.allow_parking();
        let rt = Arc::new(DesktopRuntime::open_in_memory().unwrap());
        workspace_create_impl(rt.state(), "ws-1".into(), "WS 1".into()).unwrap();
        workspace_create_impl(rt.state(), "ws-2".into(), "WS 2".into()).unwrap();
        let settings = settings_get_impl(rt.state());
        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(CoreBridge::new(Arc::clone(&rt)));
            apply_palette(PaletteId::Slate, false, &settings.appearance, cx);
        });
        let (view, visual) =
            cx.add_window_view(|window, cx| RequestsView::new(Some("ws-1".into()), window, cx));

        // 1. force_close_tab cancels active Compare token.
        let g1 = rt
            .state()
            .cancellations
            .register(Some("ai-cmp-close"))
            .unwrap();
        visual.update(|window, cx| {
            view.update(cx, |this, cx| {
                let req = default_ai_request("ws-1", "Cmp", None).unwrap();
                let mut tab = RequestTabState::from_request("tab-cmp-1".into(), req, false);
                tab.ai_compare_running = true;
                tab.cancel_token = Some("ai-cmp-close".into());
                this.tabs.push(OpenTab::Request(Box::new(tab)));
                this.active_tab_id = Some("tab-cmp-1".into());
                // Cmd+. must also recognise running Compare.
                assert!(this.handle_stop_shortcut(cx));
            });
            assert!(
                g1.token().is_cancelled(),
                "Cmd+. must cancel running Compare"
            );

            // Re-register a second Compare token and verify force_close_tab cancels it.
            let g2 = rt
                .state()
                .cancellations
                .register(Some("ai-cmp-close-2"))
                .unwrap();
            view.update(cx, |this, cx| {
                if let Some(t) = this.tab_req_response_mut("tab-cmp-1") {
                    t.cancel_token = Some("ai-cmp-close-2".into());
                }
                this.force_close_tab("tab-cmp-1", window, cx);
            });
            assert!(
                g2.token().is_cancelled(),
                "force_close_tab must cancel Compare"
            );

            // 2. set_workspace cancels active Compare token on open tabs.
            let g3 = rt
                .state()
                .cancellations
                .register(Some("ai-cmp-ws"))
                .unwrap();
            view.update(cx, |this, cx| {
                let req = default_ai_request("ws-1", "Cmp WS", None).unwrap();
                let mut tab = RequestTabState::from_request("tab-cmp-2".into(), req, false);
                tab.ai_compare_running = true;
                tab.cancel_token = Some("ai-cmp-ws".into());
                this.tabs.push(OpenTab::Request(Box::new(tab)));
                this.active_tab_id = Some("tab-cmp-2".into());
                this.set_workspace(Some("ws-2".into()), cx);
            });
            assert!(
                g3.token().is_cancelled(),
                "set_workspace must cancel Compare"
            );
        });
    }
}
