//! Complete Execution History module (`NavModule::History`).
//!
//! Server-side filtered, keyset-paginated audit & replay browser backed by
//! `spanbay_core::app::misc_logic_service` and `history_cookies_service`:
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
use spanbay_desktop::core::app::settings_get_impl;
use spanbay_desktop::core::model::HistoryFilter;

use crate::bridge::runtime;
use crate::ui::{
    InputEvent, InputState, PayloadViewer, Tone, btn_danger, btn_secondary, h_resizable, h_row,
    palette, resizable_panel, to_hsla, toned_modal_dialog,
};

use state::{HistoryDetailTab, HistoryModal};
pub use state::{HistoryHandoff, HistoryView};

impl HistoryView {
    pub fn new(workspace_id: Option<String>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let lang =
            crate::ui::resolve_language(settings_get_impl(runtime(cx).state()).general.language);
        let ph = crate::ui::tr(cx).history().search_placeholder();
        let search_input = cx.new(|cx| InputState::new(window, cx).placeholder(ph));
        let sub = cx.subscribe(&search_input, |this, _, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change | InputEvent::PressEnter { .. }) {
                this.reload_page(true, cx);
            }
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
            search_input,
            loading: false,
            selected_id: None,
            selected_entry: None,
            run_children: Vec::new(),
            run_children_next_cursor: None,
            run_children_total: None,
            run_children_loading: false,
            detail_tab: HistoryDetailTab::Body,
            body_viewer,
            body_viewer_sig: None,
            last_undo: None,
            active_modal: None,
            status_msg: None,
            pending_handoff: Cell::new(None),
            _subscriptions: vec![sub],
            _tasks: Vec::new(),
        };
        if workspace_id.is_some() {
            view.reload_page(true, cx);
        }
        view
    }

    pub fn sync_settings(
        &mut self,
        settings: &spanbay_desktop::core::model::settings::Settings,
        cx: &mut Context<Self>,
    ) {
        self.lang = crate::ui::resolve_language(settings.general.language);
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
        self.entries.clear();
        self.page_cursors = vec![None];
        self.page_index = 0;
        self.next_cursor = None;
        self.total = None;
        self.workspace_total = None;
        self.mock_dropped = None;
        self.environments.clear();
        self.filter = HistoryFilter::default();
        self.selected_id = None;
        self.selected_entry = None;
        self.run_children.clear();
        self.run_children_next_cursor = None;
        self.run_children_total = None;
        self.run_children_loading = false;
        self.last_undo = None;
        self.active_modal = None;
        if workspace_id.is_some() {
            self.reload_page(true, cx);
        }
        cx.notify();
    }

    pub fn refresh_catalog(&mut self, cx: &mut Context<Self>) {
        self.reload_page(true, cx);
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
        if let Some(entry) = self.active_entry() {
            let sig = (
                entry.id.as_str().to_owned(),
                entry.response_body_preview.len(),
            );
            if self.body_viewer_sig.as_ref() != Some(&sig) {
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

        if let Some(HistoryModal::ClearFiltered { count }) = &self.active_modal {
            let count = *count;
            let entity = cx.entity().clone();
            let on_close = move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                entity.update(cx, |this, cx| {
                    this.active_modal = None;
                    cx.notify();
                });
            };
            let body = div()
                .text_sm()
                .text_color(to_hsla(p.ink))
                .child(
                    crate::ui::Tr(self.lang)
                        .history()
                        .history_permanently_clear_matching_history_entries(count),
                )
                .into_any_element();
            let footer = h_row()
                .gap(px(8.0))
                .child(
                    btn_secondary(
                        "hist-clr-cancel",
                        crate::ui::Tr(self.lang).common().cancel(),
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.active_modal = None;
                        cx.notify();
                    })),
                )
                .child(
                    btn_danger(
                        "hist-clr-confirm",
                        crate::ui::Tr(self.lang).history().history_clear_history(),
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.clear_filtered(cx))),
                )
                .into_any_element();
            root = root.child(toned_modal_dialog(
                "hist-clear-modal",
                crate::ui::Tr(self.lang)
                    .history()
                    .history_clear_filtered_history(),
                Some(Tone::Danger),
                440.0,
                body,
                footer,
                window,
                cx,
                on_close,
            ));
        }

        root
    }
}
