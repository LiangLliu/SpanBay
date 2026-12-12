//! Complete Flows orchestration module (`NavModule::Flows`) powered by the unified
//! ProcessView Engine:
//! - Left sidebar with search, step counts, and last-run pass/fail/cancelled badges
//! - Top bar with environment picker, history playback switcher (`[‹] [#N ▾] [›]`), captured
//!   variables inspector modal, options/swimlanes, save, and run/stop
//! - Unified 3-view workspace (`Steps | Graph | Timeline`) with `LR / TB / Wrap`, swimlanes,
//!   auto `{{var}}` dataflow arcs, hoverable `+` edge insertion, hybrid drag-to-reposition,
//!   and a docked slide-out dual-mode `Node Inspector`.

pub mod actions;
pub mod actions_delete;
pub mod actions_topology;
pub mod graph;
pub mod graph_cards;
pub mod inspector;
pub mod inspector_exec;
pub mod inspector_topology;
pub mod modals;
pub mod sidebar;
pub mod state;
pub mod steps_pane;
pub mod timeline;
pub mod toolbar;

use std::cell::Cell;
use std::collections::HashMap;

use gpui_kit::{
    AppContext as _, Context, IntoElement, ParentElement as _, Render, SharedString, Styled as _,
    Window, div, px,
};
use spanbay_desktop::core::app::{execution_cancel_impl, settings_get_impl};
use spanbay_desktop::core::model::items::FlowExtractionSource;
use spanbay_desktop::i18n::Tr;
use spanbay_desktop::i18n::resolve_language;
use spanbay_desktop::state::flow_graph::flow_graph_layout_fingerprint;
use spanbay_desktop::state::{FlowViewMode, build_flow_graph_layout};

use crate::bridge::runtime;
use crate::ui::{
    Anchor, InputEvent, InputState, StatusShape, Tone, badge, dismissible_banner, h_resizable,
    h_row, menu_divider, menu_option, meta_pill, no_workspace_state, palette, popover,
    popover_header, progress_bar, resizable_panel, select_pill_with_dot, status_indicator,
    text_input, to_hsla, toolbar_strip, v_col,
};
use crate::views::global_ref_picker::{env_color_dot, env_color_hsla};

use state::{FlowModal, FlowStepTab};
pub use state::{FlowsHandoff, FlowsView};

impl FlowsView {
    pub fn new(workspace_id: Option<String>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let settings = settings_get_impl(runtime(cx).state());
        let lang = resolve_language(settings.general.language);
        let f_tr = crate::ui::tr(cx).flows();
        let mk_in = |ph: &'static str, w: &mut Window, cx: &mut Context<Self>| {
            cx.new(|cx| InputState::new(w, cx).placeholder(ph))
        };
        let search_input = mk_in(f_tr.ph_filter_flows(), window, cx);
        let flow_name_input = mk_in(f_tr.ph_flow_name(), window, cx);
        let flow_desc_input = mk_in(f_tr.ph_desc(), window, cx);
        let step_name_input = mk_in(f_tr.ph_step_name(), window, cx);
        let step_url_input = mk_in("https://api.example.com/...", window, cx);
        let step_body_editor =
            crate::ui::new_code_editor_state(crate::ui::CodeLanguage::Json, window, cx);
        step_body_editor.update(cx, |ed, cx| {
            ed.set_placeholder(f_tr.ph_body_override(), window, cx);
        });
        let step_delay_input = mk_in("0", window, cx);
        let step_timeout_input = mk_in(f_tr.ph_inherit(), window, cx);
        let step_cond_input = mk_in(f_tr.ph_condition_example(), window, cx);
        let step_retries_input = mk_in("0", window, cx);
        let step_retry_wait_input = mk_in("500", window, cx);
        let kv_key_input = mk_in(f_tr.ph_header_name(), window, cx);
        let kv_val_input = mk_in(f_tr.ph_header_value(), window, cx);
        let ext_var_input = mk_in("var_name", window, cx);
        let ext_expr_input = mk_in(f_tr.ph_extract_expr(), window, cx);
        let assert_path_input = mk_in(f_tr.ph_assert_path(), window, cx);
        let assert_val_input = mk_in(f_tr.ph_expected_value(), window, cx);
        let seed_key_input = mk_in(f_tr.ph_variable_key(), window, cx);
        let seed_val_input = mk_in(f_tr.ph_seed_value(), window, cx);
        let lane_name_input = mk_in(f_tr.ph_lane_name(), window, cx);
        let branch_label_input = mk_in(f_tr.ph_branch_label(), window, cx);
        let branch_expr_input = mk_in(f_tr.ph_branch_condition(), window, cx);
        let req_picker_search = mk_in(f_tr.ph_search_requests(), window, cx);
        let new_flow_name_input = mk_in(f_tr.ph_new_flow_name(), window, cx);

        let mut subs = Vec::new();
        for inp in [
            &flow_name_input,
            &flow_desc_input,
            &step_name_input,
            &step_url_input,
            &step_delay_input,
            &step_timeout_input,
            &step_cond_input,
            &step_retries_input,
            &step_retry_wait_input,
        ] {
            subs.push(cx.subscribe(inp, |this, _, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) && !this.syncing {
                    this.dirty = true;
                    cx.notify();
                }
            }));
        }
        subs.push(
            cx.subscribe(&step_body_editor, |this, _, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) && !this.syncing {
                    this.dirty = true;
                    cx.notify();
                }
            }),
        );
        for filter_inp in [&search_input, &req_picker_search] {
            subs.push(cx.subscribe(filter_inp, |_, _, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    cx.notify();
                }
            }));
        }
        subs.push(
            cx.subscribe(&new_flow_name_input, |this, _, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::PressEnter { .. })
                    && matches!(this.active_modal, Some(FlowModal::CreateFlow))
                {
                    let name = this.new_flow_name_input.read(cx).value().trim().to_owned();
                    this.active_modal = None;
                    this.create_flow_named((!name.is_empty()).then_some(name), cx);
                }
            }),
        );

        let mut view = Self {
            workspace_id: workspace_id.clone(),
            lang,
            entries: Vec::new(),
            requests: Vec::new(),
            environments: Vec::new(),
            selected_flow_id: None,
            draft: None,
            dirty: false,
            selected_step_id: None,
            selected_env_id: None,
            workspace_active_env_id: None,
            env_pinned: false,
            view_mode: FlowViewMode::Graph,
            step_tab: FlowStepTab::Request,
            inspector_open: false,
            graph_zoom: 1.0,
            drag_state: None,
            alignment_guides: Vec::new(),
            drag_suppress_click: false,
            running: false,
            running_flow_key: None,
            cancel_token: None,
            live_total: 0,
            live_steps: HashMap::new(),
            last_result: None,
            past_runs: Vec::new(),
            active_history_run_id: None,
            new_ext_source: FlowExtractionSource::BodyJsonPath,
            new_ext_secret: false,
            new_assert_kind_idx: 0,
            search_input,
            flow_name_input,
            flow_desc_input,
            step_name_input,
            step_url_input,
            step_body_editor,
            step_delay_input,
            step_timeout_input,
            step_cond_input,
            step_retries_input,
            step_retry_wait_input,
            kv_key_input,
            kv_val_input,
            ext_var_input,
            ext_expr_input,
            assert_val_input,
            assert_path_input,
            seed_key_input,
            seed_val_input,
            lane_name_input,
            branch_label_input,
            branch_expr_input,
            req_picker_search,
            new_flow_name_input,
            active_modal: None,
            status_msg: None,
            load: Default::default(),
            delete_undo: None,
            delete_undo_timer: None,
            pending_sync: false,
            syncing: false,
            pending_handoff: Cell::new(None),
            graph_layout_cache: None,
            reload_task: None,
            past_runs_task: None,
            flow_stream_task: None,
            flow_run_task: None,
            _subscriptions: subs,
            pending_tasks: crate::bridge::TaskBag::default(),
        };
        if let Some(ws) = workspace_id {
            view.reload(ws, cx);
        }
        view
    }

    pub fn set_workspace(&mut self, workspace_id: Option<String>, cx: &mut Context<Self>) {
        if self.workspace_id == workspace_id {
            return;
        }
        if let Some(tok) = self.cancel_token.take() {
            let _ = execution_cancel_impl(runtime(cx).state(), tok);
        }
        self.flow_run_task = None;
        self.flow_stream_task = None;
        self.load.reset();
        self.delete_undo = None;
        self.delete_undo_timer = None;
        self.running = false;
        self.running_flow_key = None;
        self.live_total = 0;
        self.live_steps.clear();
        self.reload_task = None;
        self.past_runs_task = None;
        self.graph_layout_cache = None;
        self.workspace_id = workspace_id.clone();
        self.entries.clear();
        self.requests.clear();
        self.environments.clear();
        self.selected_flow_id = None;
        self.draft = None;
        self.dirty = false;
        self.selected_step_id = None;
        self.inspector_open = false;
        self.selected_env_id = None;
        self.workspace_active_env_id = None;
        self.env_pinned = false;
        self.last_result = None;
        self.active_history_run_id = None;
        self.drag_state = None;
        self.alignment_guides.clear();
        self.active_modal = None;
        if let Some(ws) = workspace_id {
            self.reload(ws, cx);
        }
        cx.notify();
    }

    pub fn refresh_catalog(&mut self, cx: &mut Context<Self>) {
        self.lang = resolve_language(settings_get_impl(runtime(cx).state()).general.language);
        if let Some(ws) = self.workspace_id.clone() {
            self.reload(ws, cx);
        }
    }

    /// Layered `Esc` dismissal: closes an open dialog first, then collapses the Node Inspector.
    pub fn dismiss_modal_if_open(&mut self, cx: &mut Context<Self>) -> bool {
        if self.active_modal.take().is_some() {
            cx.notify();
            return true;
        }
        if self.inspector_open {
            self.inspector_open = false;
            self.selected_step_id = None;
            cx.notify();
            return true;
        }
        false
    }

    #[must_use]
    pub fn take_pending_handoff(&self) -> Option<FlowsHandoff> {
        self.pending_handoff.take()
    }

    pub fn set_active_environment(&mut self, env_id: Option<String>, cx: &mut Context<Self>) {
        self.workspace_active_env_id = env_id.clone();
        if !self.env_pinned && self.selected_env_id != env_id {
            self.selected_env_id = env_id;
            cx.notify();
        }
    }
}

impl Render for FlowsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.lang = crate::ui::active_language(cx);
        if self.workspace_id.is_none() {
            // shortcut: a per-frame handle only anchors the dispatch; store one if Flows needs focus.
            return no_workspace_state(&cx.focus_handle(), cx).into_any_element();
        }
        if self.pending_sync {
            self.sync_inputs(window, cx);
        }
        let p = palette(cx);
        let fl = Tr(self.lang).flows();
        let left = sidebar::render_sidebar(self, cx);

        if let Some(flow) = self.draft.as_ref() {
            let overlay = self.active_overlay_source();
            let fp = flow_graph_layout_fingerprint(
                flow,
                &self.requests,
                overlay,
                self.is_selected_flow_running(),
            );
            if self
                .graph_layout_cache
                .as_ref()
                .is_none_or(|(cached_fp, _)| *cached_fp != fp)
            {
                let built = std::sync::Arc::new(build_flow_graph_layout(
                    flow,
                    &self.requests,
                    overlay,
                    self.is_selected_flow_running(),
                ));
                self.graph_layout_cache = Some((fp, built));
            }
        } else {
            self.graph_layout_cache = None;
        }

        let right = if let (Some(flow), Some((_, graph_layout))) = (
            self.draft.as_ref(),
            self.graph_layout_cache
                .as_ref()
                .map(|(fp, l)| (*fp, std::sync::Arc::clone(l))),
        ) {
            let fid_del = flow.id.clone();
            let fname_del = flow.name.clone();

            let ent_env = cx.entity().clone();
            let sel_env_id = self.selected_env_id.clone();
            let is_pinned = self.env_pinned;
            let sel_env = sel_env_id
                .as_deref()
                .and_then(|id| self.environments.iter().find(|e| e.id == id));
            let sel_dot = sel_env.map(|e| env_color_hsla(e.color, cx));
            let env_label = if !is_pinned {
                match sel_env {
                    Some(e) => fl.env_follow_active(&e.name),
                    None => fl.env_follow_active_none().to_owned(),
                }
            } else {
                sel_env
                    .map(|e| {
                        if e.confirm_before_send {
                            format!("{} ({})", e.name, fl.flows_guard())
                        } else {
                            e.name.clone()
                        }
                    })
                    .unwrap_or_else(|| fl.flows_no_env().to_owned())
            };

            let env_picker = popover("flow-env-pop")
                .p(px(6.0))
                .rounded(px(10.0))
                .anchor(Anchor::TopRight)
                .trigger(select_pill_with_dot(
                    "flow-env-trig",
                    sel_dot,
                    SharedString::from(env_label),
                    sel_env_id.is_some(),
                    cx,
                ))
                .content(move |_, _, pop_cx| {
                    let fl_pop = crate::ui::tr(pop_cx).flows();
                    let req_pop = crate::ui::tr(pop_cx).requests();
                    let mut col = v_col().w(px(244.0)).gap(px(2.0));
                    col = col.child(popover_header(
                        req_pop.toolbar_url_environment(),
                        None,
                        pop_cx,
                    ));
                    let ef = ent_env.clone();
                    let phf = pop_cx.entity().clone();
                    col = col.child(
                        menu_option("fl-env-follow", !is_pinned, pop_cx, move |_, w, cx| {
                            ef.update(cx, |this, cx| {
                                this.env_pinned = false;
                                this.selected_env_id = this.workspace_active_env_id.clone();
                                cx.notify();
                            });
                            phf.update(cx, |s, cx| s.dismiss(w, cx));
                        })
                        .gap(px(6.0))
                        .child(status_indicator(StatusShape::Live, pop_cx))
                        .child(div().text_xs().child(fl_pop.env_follow_option())),
                    );
                    let e0 = ent_env.clone();
                    let ph0 = pop_cx.entity().clone();
                    col = col.child(
                        menu_option(
                            "fl-env-none",
                            is_pinned && sel_env_id.is_none(),
                            pop_cx,
                            move |_, w, cx| {
                                e0.update(cx, |this, cx| {
                                    this.env_pinned = true;
                                    this.selected_env_id = None;
                                    cx.notify();
                                });
                                ph0.update(cx, |s, cx| s.dismiss(w, cx));
                            },
                        )
                        .gap(px(6.0))
                        .child(status_indicator(StatusShape::Idle, pop_cx))
                        .child(div().text_xs().child(fl_pop.flows_no_environment())),
                    );
                    let envs_pop = ent_env.read(pop_cx).environments.clone();
                    if !envs_pop.is_empty() {
                        col = col.child(menu_divider(pop_cx));
                    }
                    for env in &envs_pop {
                        let eid = env.id.clone();
                        let sel = is_pinned && sel_env_id.as_deref() == Some(env.id.as_str());
                        let ent_i = ent_env.clone();
                        let ph = pop_cx.entity().clone();
                        col = col.child(
                            menu_option(
                                SharedString::from(format!("fl-env-{eid}")),
                                sel,
                                pop_cx,
                                move |_, w, cx| {
                                    ent_i.update(cx, |this, cx| {
                                        this.env_pinned = true;
                                        this.selected_env_id = Some(eid.clone());
                                        cx.notify();
                                    });
                                    ph.update(cx, |s, cx| s.dismiss(w, cx));
                                },
                            )
                            .justify_between()
                            .child(
                                h_row()
                                    .gap(px(6.0))
                                    .min_w_0()
                                    .child(env_color_dot(env.color, 7.0, pop_cx))
                                    .child(div().text_xs().truncate().child(env.name.clone())),
                            )
                            .children(
                                sel.then(|| badge(fl_pop.env_pinned_badge(), Tone::Accent, pop_cx)),
                            )
                            .children(
                                env.confirm_before_send
                                    .then(|| badge(fl_pop.flows_guard_2(), Tone::Warning, pop_cx)),
                            ),
                        );
                    }
                    col
                });

            let top_bar = toolbar_strip(cx)
                .justify_between()
                .child(
                    h_row()
                        .flex_1()
                        .min_w_0()
                        .gap(px(8.0))
                        .child(div().w(px(196.0)).child(text_input(&self.flow_name_input)))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(text_input(&self.flow_desc_input)),
                        ),
                )
                .child(
                    h_row()
                        .gap(px(5.0))
                        .flex_shrink_0()
                        .child(env_picker)
                        .child(toolbar::render_history_switcher(self, cx))
                        .child(toolbar::render_variables_btn(self, cx))
                        .child(toolbar::render_flow_action_buttons(
                            self, fid_del, fname_del, cx,
                        )),
                );

            let view_bar = toolbar::render_view_toolbar(self, flow, &graph_layout, cx);

            let main_stage = match self.view_mode {
                FlowViewMode::Graph => graph::render_flow_graph(self, &graph_layout, cx),
                FlowViewMode::Steps => steps_pane::render_steps_view(self, &graph_layout, cx),
                FlowViewMode::Timeline => timeline::render_flow_timeline(self, &graph_layout, cx),
            };

            let workspace_stage = if self.inspector_open && self.selected_step_id.is_some() {
                h_resizable("flow-stage-split")
                    .child(resizable_panel().child(main_stage))
                    .child(
                        resizable_panel()
                            .size(px(430.0))
                            .size_range(px(340.0)..px(580.0))
                            .child(inspector::render_step_inspector(self, cx)),
                    )
                    .into_any_element()
            } else {
                div().size_full().child(main_stage).into_any_element()
            };

            let mut detail = v_col().size_full().min_h_0().child(top_bar).child(view_bar);
            if self.is_selected_flow_running() {
                let pct = if self.live_total > 0 {
                    (self.live_steps.len() as f32 / self.live_total as f32) * 100.0
                } else {
                    10.0
                };
                detail = detail.child(
                    v_col()
                        .px(px(14.0))
                        .py(px(6.0))
                        .gap(px(4.0))
                        .bg(to_hsla(p.pane))
                        .border_b_1()
                        .border_color(to_hsla(p.line.composite_over(p.pane)))
                        .child(
                            h_row()
                                .justify_between()
                                .child(div().text_xs().text_color(to_hsla(p.ink)).child(
                                    SharedString::from(fl.flows_running_flow_steps_complete(
                                        self.live_steps.len(),
                                        self.live_total,
                                    )),
                                ))
                                .child(meta_pill("HistoryOnly", cx)),
                        )
                        .child(progress_bar("flow-live-prog", pct)),
                );
            }
            if let Some((tone, msg)) = &self.status_msg {
                detail = detail.child(div().px(px(12.0)).pt(px(8.0)).child(dismissible_banner(
                    "flow-banner-close",
                    *tone,
                    msg.clone(),
                    cx.listener(|this, _, _, cx| {
                        this.status_msg = None;
                        cx.notify();
                    }),
                    cx,
                )));
            }
            detail
                .child(div().flex_1().min_h_0().w_full().child(workspace_stage))
                .child(
                    h_row()
                        .flex_shrink_0()
                        .justify_between()
                        .px(px(14.0))
                        .py(px(4.0))
                        .bg(to_hsla(p.pane))
                        .border_t_1()
                        .border_color(to_hsla(p.line.composite_over(p.pane)))
                        .text_size(px(10.5))
                        .text_color(to_hsla(p.faint))
                        .child(fl.flows_persistence_historyonly_writes_history_doe())
                        .child(SharedString::from(fl.footer_hint())),
                )
        } else {
            v_col()
                .size_full()
                .child(sidebar::render_no_selection(self, cx))
        };
        let right = sidebar::with_undo_banner(self, right, cx);

        div()
            .relative()
            .size_full()
            .bg(to_hsla(p.surface))
            .child(
                h_resizable("flow-main-split")
                    .child(
                        resizable_panel()
                            .size(px(240.0))
                            .size_range(px(200.0)..px(340.0))
                            .child(left),
                    )
                    .child(resizable_panel().child(right)),
            )
            .children(modals::render_modal(self, window, cx))
            .into_any_element()
    }
}

#[cfg(all(test, feature = "test-support"))]
mod workspace_cancel_tests {
    use std::sync::Arc;

    use gpui_kit::TestAppContext;
    use spanbay_desktop::core::app::{settings_get_impl, workspace_create_impl};
    use spanbay_desktop::runtime::DesktopRuntime;
    use spanbay_desktop::theme::PaletteId;

    use crate::bridge::CoreBridge;
    use crate::ui::apply_palette;
    use crate::views::flows::FlowsView;

    #[gpui_kit::test]
    fn switching_workspace_cancels_active_flow_and_unlocks_new_workspace(cx: &mut TestAppContext) {
        cx.background_executor.allow_parking();
        let rt = Arc::new(DesktopRuntime::open_in_memory().unwrap());
        workspace_create_impl(rt.state(), "ws-a".into(), "A".into()).unwrap();
        workspace_create_impl(rt.state(), "ws-b".into(), "B".into()).unwrap();
        let guard = rt
            .state()
            .cancellations
            .register(Some("flow-run-ws-a"))
            .unwrap();
        let settings = settings_get_impl(rt.state());
        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(CoreBridge::new(Arc::clone(&rt)));
            apply_palette(PaletteId::Slate, false, &settings.appearance, cx);
        });
        let (view, visual) =
            cx.add_window_view(|window, cx| FlowsView::new(Some("ws-a".into()), window, cx));
        visual.update(|_, cx| {
            view.update(cx, |this, cx| {
                this.running = true;
                this.running_flow_key = Some(("ws-a".into(), "flow-1".into()));
                this.cancel_token = Some("flow-run-ws-a".into());
                this.set_workspace(Some("ws-b".into()), cx);
                assert!(
                    !this.running,
                    "set_workspace must reset running so new workspace is not locked"
                );
                assert!(this.running_flow_key.is_none());
                assert!(this.cancel_token.is_none());
            });
        });
        assert!(
            guard.token().is_cancelled(),
            "set_workspace must cancel the in-flight flow run token"
        );
    }
}
