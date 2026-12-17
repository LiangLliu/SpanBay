//! Unified Workspace Import / Export Modal (`ImportExportModal`):
//! single source of truth shared by the Workspace menu, Requests module, and `⌘K` palette.
//!
//! 3 tabs:
//! 1. Import (cURL / Postman / OpenAPI / HAR / Insomnia / Bruno / Hoppscotch / Env JSON)
//!    with preview, 4 conflict strategies, and live workspace refresh;
//! 2. Sanitized Export (Postman v2.1 Collection or Environment JSON without plaintext secrets);
//! 3. Plaintext Export with Secrets (danger banner + mandatory acknowledgment checkbox).

use std::cell::Cell;

use gpui_kit::{
    AnyElement, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    SharedString, Styled as _, Task, Window, div, px,
};
use spanbay_desktop::core::app::{
    CollectionDto, EnvironmentDto, ImportConflict, ImportPreviewDto, UndoToken, collection_list,
    environment_list,
};
use spanbay_desktop::core::model::Request;

use crate::bridge::spawn_blocking_into;
use crate::ui::{
    CodeLanguage, Disableable as _, EditorState, ScrollableElement as _, Tone, badge, btn_primary,
    btn_secondary, h_row, modal_dialog, new_code_editor_state, palette, tab_bar_segmented,
    tab_item, to_hsla, tr, v_col,
};

use super::import_export_tabs::{render_export_tab, render_import_tab};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum IoTab {
    #[default]
    Import,
    SanitizedExport,
    SecretsExport,
}

impl IoTab {
    #[must_use]
    pub const fn index(self) -> usize {
        match self {
            Self::Import => 0,
            Self::SanitizedExport => 1,
            Self::SecretsExport => 2,
        }
    }

    #[must_use]
    pub const fn from_index(i: usize) -> Self {
        match i {
            1 => Self::SanitizedExport,
            2 => Self::SecretsExport,
            _ => Self::Import,
        }
    }
}

/// Cross-shell side effect emitted when an import or export completes.
#[derive(Debug, Clone)]
pub enum ImportExportOutcome {
    OpenCurlDraft {
        request: Box<Request>,
        message: String,
    },
    WorkspaceImported {
        message: String,
        undo_token: Option<UndoToken>,
    },
    Exported {
        message: String,
    },
}

pub(super) const IMPORT_FORMATS: [(&str, &str); 8] = [
    ("curl", "cURL"),
    ("postman", "Postman"),
    ("openapi", "OpenAPI"),
    ("har", "HAR"),
    ("insomnia", "Insomnia"),
    ("bruno", "Bruno"),
    ("hoppscotch", "Hoppscotch"),
    ("environment", "Env JSON"),
];

pub struct ImportExportModal {
    pub(super) workspace_id: Option<String>,
    pub(super) active_env_id: Option<String>,
    pub(super) workspace_name: String,
    pub(super) dismissed: Cell<bool>,
    pub(super) pending_outcome: Cell<Option<ImportExportOutcome>>,
    pub payload_input: Entity<EditorState>,
    pub io_tab: IoTab,
    pub io_format: String,
    pub io_conflict: ImportConflict,
    pub io_preview: Option<ImportPreviewDto>,
    pub io_export_col_id: Option<String>,
    pub io_export_env_id: Option<String>,
    pub io_ack_secrets: bool,
    pub collections: Vec<CollectionDto>,
    pub environments: Vec<EnvironmentDto>,
    pub status_note: Option<(Tone, String)>,
    pub(super) preview_task: Option<Task<()>>,
    pub(super) catalog_task: Option<Task<()>>,
    pub(super) pending_tasks: crate::bridge::TaskBag,
}

impl ImportExportModal {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let io_ph = tr(cx).utility().io_input_placeholder();
        let payload_input = new_code_editor_state(CodeLanguage::Bash, window, cx);
        payload_input.update(cx, |ed, cx| ed.set_placeholder(io_ph, window, cx));

        Self {
            workspace_id: None,
            active_env_id: None,
            workspace_name: String::new(),
            dismissed: Cell::new(false),
            pending_outcome: Cell::new(None),
            payload_input,
            io_tab: IoTab::Import,
            io_format: "curl".to_owned(),
            io_conflict: ImportConflict::Update,
            io_preview: None,
            io_export_col_id: None,
            io_export_env_id: None,
            io_ack_secrets: false,
            collections: Vec::new(),
            environments: Vec::new(),
            status_note: None,
            preview_task: None,
            catalog_task: None,
            pending_tasks: crate::bridge::TaskBag::default(),
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "import/export modal opener takes workspace id/name, active environment, initial tab, preselected collection, and window"
    )]
    pub fn open(
        &mut self,
        workspace_id: Option<String>,
        workspace_name: String,
        active_env_id: Option<String>,
        initial_tab: IoTab,
        preselect_col_id: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.workspace_id = workspace_id;
        self.workspace_name = workspace_name;
        self.active_env_id = active_env_id;
        self.io_tab = initial_tab;
        self.io_preview = None;
        self.io_ack_secrets = false;
        self.status_note = None;
        if preselect_col_id.is_some() {
            self.io_export_col_id = preselect_col_id;
        }
        self.dismissed.set(false);
        self.payload_input
            .update(cx, |t, cx| t.set_value("", window, cx));
        self.reload_catalog(cx);
        cx.notify();
    }

    pub fn has_pending_signal(&self) -> bool {
        if self.dismissed.get() {
            return true;
        }
        let val = self.pending_outcome.take();
        let has = val.is_some();
        self.pending_outcome.set(val);
        has
    }

    pub fn take_dismissed_flag(&self) -> bool {
        self.dismissed.replace(false)
    }

    pub fn take_pending_outcome(&self) -> Option<ImportExportOutcome> {
        self.pending_outcome.take()
    }

    pub(super) fn reload_catalog(&mut self, cx: &mut Context<Self>) {
        let Some(ws_id) = self.workspace_id.clone() else {
            self.collections.clear();
            self.environments.clear();
            return;
        };
        let task = spawn_blocking_into(
            cx,
            move |state| {
                let cols = collection_list(state, ws_id.clone()).unwrap_or_default();
                let envs = environment_list(state, ws_id).unwrap_or_default();
                (cols, envs)
            },
            |this, (cols, envs), cx| {
                if this
                    .io_export_col_id
                    .as_deref()
                    .is_none_or(|id| !cols.iter().any(|c| c.id.as_str() == id))
                {
                    this.io_export_col_id = cols.first().map(|c| c.id.as_str().to_owned());
                }
                if this
                    .io_export_env_id
                    .as_deref()
                    .is_none_or(|id| !envs.iter().any(|e| e.id == id))
                {
                    this.io_export_env_id = envs.first().map(|e| e.id.clone());
                }
                this.collections = cols;
                this.environments = envs;
                cx.notify();
            },
        );
        self.catalog_task = Some(task);
    }

    pub(super) fn run_blocking<T, Work, Done>(
        &mut self,
        cx: &mut Context<Self>,
        work: Work,
        done: Done,
    ) where
        T: Send + 'static,
        Work: FnOnce(&spanbay_desktop::core::app::AppState) -> T + Send + 'static,
        Done: FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    {
        self.pending_tasks.spawn_blocking(cx, work, done);
    }
}

impl Render for ImportExportModal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let t = tr(cx);
        let u = t.utility();
        let c = t.common();
        let sh = t.shell();

        let title = if self.workspace_name.trim().is_empty() {
            sh.util_import_export().to_owned()
        } else {
            format!("{} · {}", sh.util_import_export(), self.workspace_name)
        };

        let tabs = tab_bar_segmented("util-io-tabs")
            .selected_index(self.io_tab.index())
            .child(tab_item(u.io_tab_import()))
            .child(tab_item(u.io_tab_sanitized()))
            .child(tab_item(u.io_tab_secrets()))
            .on_click(cx.listener(|this, idx: &usize, _, cx| {
                this.io_tab = IoTab::from_index(*idx);
                this.status_note = None;
                cx.notify();
            }));

        let tab_body: AnyElement = match self.io_tab {
            IoTab::Import => render_import_tab(self, cx),
            IoTab::SanitizedExport => render_export_tab(self, false, cx),
            IoTab::SecretsExport => render_export_tab(self, true, cx),
        };

        let mut body = v_col().w_full().gap(px(12.0)).child(
            h_row()
                .w_full()
                .justify_between()
                .gap(px(8.0))
                .flex_wrap()
                .child(tabs)
                .children(
                    self.status_note
                        .clone()
                        .map(|(tone, msg)| badge(SharedString::from(msg), tone, cx)),
                ),
        );
        let vp = window.viewport_size();
        let (_, max_card_h) =
            crate::ui::responsive_modal_bounds(680.0, f32::from(vp.width), f32::from(vp.height));
        let scroll_max_h = (max_card_h - 176.0).max(240.0);
        body = body
            .child(
                div()
                    .id("util-io-scroll")
                    .w_full()
                    .max_h(px(scroll_max_h))
                    .overflow_y_scrollbar()
                    .child(tab_body),
            )
            .text_color(to_hsla(p.ink));

        let footer_left = div()
            .flex_1()
            .min_w_0()
            .text_xs()
            .text_color(to_hsla(p.faint))
            .truncate()
            .child(u.io_footer_hint());

        let mut footer_right = h_row().gap(px(8.0)).flex_shrink_0().child(
            btn_secondary("uio-cancel", c.close()).on_click(cx.listener(|this, _, _, cx| {
                this.dismissed.set(true);
                cx.notify();
            })),
        );
        if self.io_tab == IoTab::Import {
            let no_ws = self.workspace_id.is_none();
            footer_right = footer_right
                .child(
                    btn_secondary("uio-preview", u.io_preview_btn())
                        .disabled(no_ws)
                        .on_click(cx.listener(|this, _, _, cx| this.run_io_preview(cx))),
                )
                .child(
                    btn_primary("uio-commit", u.io_commit_btn())
                        .disabled(no_ws)
                        .on_click(cx.listener(|this, _, _, cx| this.run_io_import(cx))),
                );
        }

        let footer = h_row()
            .w_full()
            .justify_between()
            .gap(px(12.0))
            .child(footer_left)
            .child(footer_right);

        let ent = cx.entity().clone();
        modal_dialog(
            "workspace-io-modal",
            title,
            680.0,
            body.into_any_element(),
            footer.into_any_element(),
            window,
            cx,
            move |_, _, cx| {
                ent.update(cx, |this, cx| {
                    this.dismissed.set(true);
                    cx.notify();
                });
            },
        )
    }
}
