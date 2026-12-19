//! Complete Execution History module (`NavModule::History`).
//!
//! Server-side filtered, keyset-paginated audit & replay browser backed by the core's history
//! use-cases:
//! - Search + source / status-class / failed / environment filters
//! - Delete with 60s undo banner, confirmed Clear Filtered, and redacted HAR 1.2 export
//! - 6-tab inspector (Body, Headers, Sent Request, Request Snapshot, Timing & Call-Chain Trace,
//!   Checks & Run Children) plus 1-click Open in Requests and Ask Agent handoffs.

pub mod actions;
pub mod detail;
pub mod detail_tabs;
pub mod detail_trace;
pub mod sidebar;
pub mod state;

use std::cell::Cell;

use gpui_kit::{
    App, AppContext as _, ClickEvent, Context, IntoElement, ParentElement as _, Render,
    Styled as _, Window, div, px,
};
use spanbay_desktop::core::app::settings_get;
use spanbay_desktop::core::model::HistoryFilter;
use spanbay_desktop::i18n::Tr;
use spanbay_desktop::i18n::resolve_language;

use crate::bridge::runtime;
use crate::ui::{
    DialogFocus, Disableable as _, InputEvent, InputState, PayloadViewer, Tone, alert_banner,
    btn_danger, btn_secondary, h_resizable, h_row, no_workspace_state, palette, resizable_panel,
    to_hsla, toned_modal_dialog, v_col,
};

use state::{HistoryDetailTab, HistoryModal};
pub use state::{HistoryHandoff, HistoryView};

impl HistoryView {
    pub fn new(workspace_id: Option<String>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let lang = resolve_language(settings_get(runtime(cx).state()).general.language);
        let ph = crate::ui::tr(cx).history().search_placeholder();
        let search_input = cx.new(|cx| InputState::new(window, cx).placeholder(ph));
        let sub = cx.subscribe(&search_input, |this, _, ev: &InputEvent, cx| match ev {
            InputEvent::Change => this.on_search_edited(false, cx),
            InputEvent::PressEnter { .. } => this.on_search_edited(true, cx),
            _ => {}
        });

        let body_viewer = cx.new(|cx| PayloadViewer::new("hist-body", true, window, cx));

        let mut view = Self {
            workspace_id: workspace_id.clone(),
            lang,
            entries: Vec::new(),
            page_cursors: vec![None],
            page_index: 0,
            next_cursor: None,
            total: None,
            workspace_total: None,
            mock_dropped: None,
            environments: Vec::new(),
            filter: HistoryFilter::default(),
            history_retention: settings_get(runtime(cx).state()).data.history_retention,
            search_input,
            search_debounce: Default::default(),
            loading: false,
            load: Default::default(),
            selected_id: None,
            selected_entry: None,
            run_children: Vec::new(),
            run_children_next_cursor: None,
            run_children_total: None,
            run_children_loading: false,
            detail_tab: HistoryDetailTab::Body,
            body_viewer,
            body_viewer_sig: None,
            pending_search_clear: false,
            last_undo: None,
            undo_timer: None,
            active_modal: None,
            status_msg: None,
            pending_handoff: Cell::new(None),
            page_seq: 0,
            detail_seq: 0,
            debounce_task: None,
            page_task: None,
            detail_task: None,
            children_task: None,
            focus_handle: cx.focus_handle(),
            _subscriptions: vec![sub],
            pending_tasks: crate::bridge::TaskBag::default(),
        };
        if workspace_id.is_some() {
            view.reload_page_with_envs(true, true, cx);
        }
        view
    }

    pub fn sync_settings(
        &mut self,
        settings: &spanbay_desktop::core::model::settings::Settings,
        cx: &mut Context<Self>,
    ) {
        self.lang = resolve_language(settings.general.language);
        self.history_retention = settings.data.history_retention;
        let spaces = settings.editor.tab_size;
        self.body_viewer
            .update(cx, |v, cx| v.set_tab_size(spaces, cx));
        cx.notify();
    }

    pub fn set_workspace(&mut self, workspace_id: Option<String>, cx: &mut Context<Self>) {
        if self.workspace_id == workspace_id {
            return;
        }
        self.workspace_id = workspace_id.clone();
        self.page_seq = self.page_seq.wrapping_add(1);
        self.detail_seq = self.detail_seq.wrapping_add(1);
        self.page_task = None;
        self.detail_task = None;
        self.children_task = None;
        self.loading = false;
        self.load.reset();
        self.entries.clear();
        self.page_cursors = vec![None];
        self.page_index = 0;
        self.next_cursor = None;
        self.total = None;
        self.workspace_total = None;
        self.mock_dropped = None;
        self.environments.clear();
        self.filter = HistoryFilter::default();
        self.search_debounce.clear();
        self.debounce_task = None;
        self.selected_id = None;
        self.selected_entry = None;
        self.run_children.clear();
        self.run_children_next_cursor = None;
        self.run_children_total = None;
        self.run_children_loading = false;
        self.body_viewer_sig = None;
        self.pending_search_clear = true;
        self.last_undo = None;
        self.undo_timer = None;
        self.active_modal = None;
        if workspace_id.is_some() {
            self.reload_page_with_envs(true, true, cx);
        }
        cx.notify();
    }

    pub fn refresh_catalog(&mut self, cx: &mut Context<Self>) {
        self.reload_page_with_envs(true, true, cx);
    }

    pub fn dismiss_modal_if_open(&mut self, cx: &mut Context<Self>) -> bool {
        if self.active_modal.take().is_some() {
            cx.notify();
            true
        } else {
            false
        }
    }

    #[must_use]
    pub fn take_pending_handoff(&self) -> Option<HistoryHandoff> {
        self.pending_handoff.take()
    }

    pub fn handle_find_shortcut(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.workspace_id.is_none() {
            return false;
        }
        self.search_input.update(cx, |i, cx| {
            i.focus(window, cx);
            i.select_all(window, cx);
        });
        cx.notify();
        true
    }
}

impl Render for HistoryView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.lang = crate::ui::active_language(cx);
        if std::mem::take(&mut self.pending_search_clear) {
            self.search_input
                .update(cx, |inp, cx| inp.set_value("", window, cx));
        }
        if self.workspace_id.is_none() {
            return no_workspace_state(&self.focus_handle, cx).into_any_element();
        }
        if let Some(entry) = self.active_entry() {
            let len = entry.response_body_preview.len();
            let shown = self
                .body_viewer_sig
                .as_ref()
                .is_some_and(|(id, n)| *n == len && id == entry.id.as_str());
            if !shown {
                let sig = (entry.id.as_str().to_owned(), len);
                let preview = entry.response_body_preview.clone();
                let ct = entry
                    .response_headers
                    .iter()
                    .find(|h| h.key.eq_ignore_ascii_case("content-type"))
                    .map(|h| h.value.clone());
                self.body_viewer_sig = Some(sig);
                self.body_viewer.update(cx, |v, cx| {
                    v.set_text(preview, ct.as_deref(), window, cx);
                });
            }
        }
        let p = palette(cx);
        let left = sidebar::render_sidebar(self, cx);
        let right = detail::render_detail(self, cx);

        let mut root = div().relative().size_full().bg(to_hsla(p.surface)).child(
            h_resizable("history-split")
                .child(
                    resizable_panel()
                        .size(px(330.0))
                        .size_range(px(260.0)..px(480.0))
                        .child(left),
                )
                .child(resizable_panel().child(right)),
        );

        if let Some(HistoryModal::ClearFiltered {
            count,
            clearing,
            error,
        }) = &self.active_modal
        {
            let (count, clearing) = (*count, *clearing);
            let entity = cx.entity().clone();
            let on_close = move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                entity.update(cx, |this, cx| {
                    this.active_modal = None;
                    cx.notify();
                });
            };
            let body = v_col()
                .gap(px(10.0))
                .child(
                    div().text_sm().text_color(to_hsla(p.ink)).child(
                        Tr(self.lang)
                            .history()
                            .history_permanently_clear_matching_history_entries(count),
                    ),
                )
                .children(
                    error
                        .as_ref()
                        .map(|msg| alert_banner(Tone::Danger, msg.clone(), None, cx)),
                )
                .into_any_element();
            let footer = h_row()
                .gap(px(8.0))
                .child(
                    btn_secondary("hist-clr-cancel", Tr(self.lang).common().cancel()).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.active_modal = None;
                            cx.notify();
                        }),
                    ),
                )
                .child(
                    btn_danger(
                        "hist-clr-confirm",
                        Tr(self.lang).history().history_clear_history(),
                    )
                    .loading(clearing)
                    .disabled(clearing)
                    .on_click(cx.listener(|this, _, _, cx| this.clear_filtered(cx))),
                )
                .into_any_element();
            root = root.child(toned_modal_dialog(
                "hist-clear-modal",
                Tr(self.lang).history().history_clear_filtered_history(),
                Some(Tone::Danger),
                DialogFocus::Cancel,
                440.0,
                body,
                footer,
                window,
                cx,
                on_close,
            ));
        }

        root.into_any_element()
    }
}

#[cfg(all(test, feature = "test-support"))]
mod ui_tests {
    use std::sync::Arc;
    use std::time::Duration;

    use gpui_kit::{TestAppContext, VisualTestContext};
    use spanbay_desktop::core::app::settings_get;
    use spanbay_desktop::core::model::{ExecutionHistoryEntry, Request, Workspace};
    use spanbay_desktop::runtime::DesktopRuntime;
    use spanbay_desktop::theme::PaletteId;

    use super::{HistoryModal, HistoryView};
    use crate::bridge::CoreBridge;
    use crate::ui::apply_palette;

    #[gpui_kit::test]
    fn search_debounce_keeps_inflight_load_and_recovers_after_backspace(cx: &mut TestAppContext) {
        cx.background_executor.allow_parking();
        let rt = Arc::new(DesktopRuntime::open_in_memory().unwrap());
        let workspace = Workspace::new("ws-hist", "History").unwrap();
        let req = Request::new(
            "req-hist",
            workspace.id.as_str(),
            "Alpha",
            "https://example.test/alpha",
        )
        .unwrap();
        let entry = ExecutionHistoryEntry::from_success(
            "hist-1",
            &req,
            None,
            200,
            "OK",
            "https://example.test/alpha",
            15,
            "{}",
            2,
            1,
            "1700000000000",
        )
        .unwrap();
        {
            let store = rt.state().db().conn().unwrap();
            spanbay_desktop::core::store::write(&store, |tx| {
                spanbay_desktop::core::store::workspace::save_workspace(tx, &workspace)
            })
            .unwrap();
            spanbay_desktop::core::store::write(&store, |tx| {
                spanbay_desktop::core::store::workspace::save_request(tx, &req)
            })
            .unwrap();
            spanbay_desktop::core::store::write(&store, |tx| {
                spanbay_desktop::core::store::workspace::save_execution_history(
                    tx,
                    &entry,
                    spanbay_desktop::core::store::workspace::HISTORY_RETENTION_PER_WORKSPACE,
                )
            })
            .unwrap();
        }
        let settings = settings_get(rt.state());
        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(CoreBridge::new(Arc::clone(&rt)));
            apply_palette(PaletteId::Ming, false, &settings.appearance, cx);
        });
        let (view, visual) =
            cx.add_window_view(|window, cx| HistoryView::new(Some("ws-hist".into()), window, cx));
        let wait_for = |visual: &mut VisualTestContext,
                        predicate: &dyn Fn(&HistoryView) -> bool| {
            for _ in 0..80 {
                visual
                    .background_executor
                    .advance_clock(Duration::from_millis(20));
                visual.run_until_parked();
                if visual.update(|_, cx| predicate(view.read(cx))) {
                    return true;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            false
        };
        assert!(wait_for(visual, &|v| {
            v.page_task.is_none() && v.entries.len() == 1
        }));

        visual.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.entries.clear();
                v.reload_page_with_envs(true, false, cx);
                assert!(v.page_task.is_some());
                v.search_input
                    .update(cx, |inp, cx| inp.set_value("a", window, cx));
                v.on_search_edited(false, cx);
                assert!(
                    v.page_task.is_some(),
                    "debounced keystroke must not cancel in-flight load"
                );
                v.search_input
                    .update(cx, |inp, cx| inp.set_value("", window, cx));
                v.on_search_edited(false, cx);
                assert!(
                    v.page_task.is_some(),
                    "backspacing to committed query must keep in-flight load alive"
                );
            })
        });
        assert!(wait_for(visual, &|v| {
            v.page_task.is_none() && v.entries.len() == 1
        }));

        visual.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.search_input
                    .update(cx, |inp, cx| inp.set_value("nomatch", window, cx));
                v.on_search_edited(false, cx);
            })
        });
        assert!(wait_for(visual, &|v| {
            v.debounce_task.is_none() && v.page_task.is_none() && v.entries.is_empty()
        }));
        visual.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.search_input
                    .update(cx, |inp, cx| inp.set_value("", window, cx));
                v.on_search_edited(false, cx);
            })
        });
        assert!(wait_for(visual, &|v| {
            v.debounce_task.is_none() && v.page_task.is_none() && v.entries.len() == 1
        }));
        rt.shutdown_blocking();
    }

    /// A failed refresh keeps the rows and shows "may be out of date" instead of an empty list,
    /// and a second click on Clear while the first runs clears once and closes the dialog.
    #[gpui_kit::test]
    fn failed_refresh_keeps_rows_and_clear_runs_once(cx: &mut TestAppContext) {
        cx.background_executor.allow_parking();
        let rt = Arc::new(DesktopRuntime::open_in_memory().unwrap());
        let workspace = Workspace::new("ws-hist2", "History").unwrap();
        let req =
            Request::new("req-h2", workspace.id.as_str(), "Beta", "https://e.test/b").unwrap();
        let entry = ExecutionHistoryEntry::from_success(
            "hist-2",
            &req,
            None,
            200,
            "OK",
            "https://e.test/b",
            9,
            "{}",
            2,
            1,
            "1700000000000",
        )
        .unwrap();
        {
            use spanbay_desktop::core::store::{workspace as ws, write};
            let store = rt.state().db().conn().unwrap();
            write(&store, |tx| ws::save_workspace(tx, &workspace)).unwrap();
            write(&store, |tx| ws::save_request(tx, &req)).unwrap();
            write(&store, |tx| {
                ws::save_execution_history(tx, &entry, ws::HISTORY_RETENTION_PER_WORKSPACE)
            })
            .unwrap();
        }
        let settings = settings_get(rt.state());
        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(CoreBridge::new(Arc::clone(&rt)));
            apply_palette(PaletteId::Ming, false, &settings.appearance, cx);
        });
        let (view, visual) =
            cx.add_window_view(|window, cx| HistoryView::new(Some("ws-hist2".into()), window, cx));
        let wait_for = |visual: &mut VisualTestContext,
                        predicate: &dyn Fn(&HistoryView) -> bool| {
            for _ in 0..80 {
                visual
                    .background_executor
                    .advance_clock(Duration::from_millis(20));
                visual.run_until_parked();
                if visual.update(|_, cx| predicate(view.read(cx))) {
                    return true;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            false
        };
        assert!(wait_for(visual, &|v| v.load.is_loaded() && v.entries.len() == 1));

        // An unreadable page cursor makes the next read fail after a successful one.
        visual.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.next_cursor = Some("not-a-cursor".into());
                v.go_next_page(cx);
            });
            window.refresh();
        });
        assert!(wait_for(visual, &|v| v.page_task.is_none()
            && v.load.stale_error().is_some()));
        visual.update(|window, cx| {
            let v = view.read(cx);
            assert_eq!(
                v.entries.len(),
                1,
                "a failed refresh keeps the rows on screen"
            );
            assert!(
                v.load.first_load_error().is_none(),
                "never drawn as a first-load failure"
            );
            window.refresh();
        });

        visual.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.active_modal = Some(HistoryModal::ClearFiltered {
                    count: 1,
                    clearing: false,
                    error: None,
                });
                v.clear_filtered(cx);
                assert!(matches!(
                    v.active_modal,
                    Some(HistoryModal::ClearFiltered { clearing: true, .. })
                ));
                // A second click while the first clear runs is ignored.
                v.clear_filtered(cx);
            });
            window.refresh();
        });
        assert!(wait_for(visual, &|v| v.active_modal.is_none()
            && v.entries.is_empty()));
        rt.shutdown_blocking();
    }
}
