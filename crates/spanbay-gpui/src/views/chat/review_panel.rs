//! Right-side inline Changes & Unified Diff Review Panel (`⌘⇧D`) view rendering for AI Chat.

use std::sync::Arc;

use gpui_kit::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, div, list, px,
};
use spanbay_desktop::core::agent::model::FileChangeStatus;
use spanbay_desktop::services::clipboard;

use crate::ui::{
    Disableable as _, ScrollableElement as _, StatusShape, Tone, UiIcon, alert_banner, badge,
    btn_danger, btn_ghost, btn_icon, btn_primary, btn_secondary, empty_inline, h_row,
    mono_font_family, palette, segmented_toggle, status_indicator, text_input, to_hsla, v_col,
};
use crate::views::runs::status::file_change_status_label;

use super::ChatView;
use super::review_actions::{DiffLineKind, GroupedFileChange, ReviewDiffRow};
use super::types::{ReviewDiffMode, ReviewScope};
use super::welcome::{render_tool_output_panel, render_undo_precheck};

pub fn render_review_panel(view: &ChatView, cx: &mut Context<ChatView>) -> impl IntoElement {
    if let Some(out) = &view.review_tool_output {
        return render_tool_output_panel(out, cx).into_any_element();
    }
    let p = palette(cx);
    let ch = crate::ui::tr(cx).chat();
    let groups = view.grouped_review_files();
    let pending_all_ids: Vec<String> = view
        .scoped_changes()
        .into_iter()
        .filter(|c| {
            matches!(
                c.status,
                FileChangeStatus::Pending | FileChangeStatus::Conflict
            )
        })
        .map(|c| c.id.clone())
        .collect();
    let scope_labels = [ch.rv_scope_turn(), ch.rv_scope_all()];
    let ent_sc = cx.entity().clone();
    let scope_seg = segmented_toggle(
        "chat-rv-scope",
        &scope_labels,
        usize::from(view.review_scope == ReviewScope::All),
        move |idx, _, cx| {
            let sc = if idx == 1 {
                ReviewScope::All
            } else {
                ReviewScope::Turn
            };
            ent_sc.update(cx, |this, cx| this.set_review_scope(sc, cx));
        },
        cx,
    );

    let keep_ids = pending_all_ids.clone();
    let header = h_row()
        .w_full()
        .h(px(40.0))
        .flex_shrink_0()
        .justify_between()
        .gap(px(6.0))
        .px(px(12.0))
        .border_b_1()
        .border_color(to_hsla(p.line.composite_over(p.surface)))
        .bg(to_hsla(p.surface))
        .child(
            h_row()
                .gap(px(6.0))
                .min_w_0()
                .child(
                    div()
                        .text_xs()
                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                        .text_color(to_hsla(p.ink))
                        .child(ch.rv_title()),
                )
                .child(badge(groups.len().to_string(), Tone::Neutral, cx))
                .child(scope_seg),
        )
        .child(
            h_row()
                .gap(px(4.0))
                .flex_shrink_0()
                .children((!pending_all_ids.is_empty()).then(|| {
                    btn_ghost("chat-rv-keep-all", ch.changes_keep_all()).on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.keep_changes(keep_ids.clone(), cx);
                        },
                    ))
                }))
                .children((!pending_all_ids.is_empty()).then(|| {
                    btn_ghost("chat-rv-undo-all", ch.rv_undo_all()).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.open_undo_precheck(cx);
                        },
                    ))
                }))
                .child(
                    btn_icon("chat-rv-close", UiIcon::Close)
                        .tooltip(crate::ui::tr(cx).common().close())
                        .on_click(cx.listener(|this, _, _, cx| this.close_review(cx))),
                ),
        );

    if groups.is_empty() {
        return v_col()
            .id("chat-review-panel")
            .size_full()
            .min_w_0()
            .bg(to_hsla(p.pane))
            .border_l_1()
            .border_color(to_hsla(p.line.composite_over(p.pane)))
            .child(header)
            .child(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(empty_inline(
                        ch.inspector_no_file_edits_recorded_in(),
                        None,
                        None,
                        cx,
                    )),
            )
            .into_any_element();
    }

    let selected_group = view
        .review_selected_path
        .as_ref()
        .and_then(|path| groups.iter().find(|g| &g.path == path))
        .unwrap_or(&groups[0]);

    let mut file_list = v_col()
        .w_full()
        .max_h(px(148.0))
        .overflow_y_scrollbar()
        .id("chat-rv-files")
        .p(px(6.0))
        .gap(px(2.0))
        .border_b_1()
        .border_color(to_hsla(p.line.composite_over(p.pane)))
        .bg(to_hsla(p.pane));

    for (ix, g) in groups.iter().enumerate() {
        let is_sel = g.path == selected_group.path;
        let path_click = g.path.clone();
        let (shape, tone) = match g.status {
            FileChangeStatus::Kept => (StatusShape::Ok, Tone::Success),
            FileChangeStatus::Undone => (StatusShape::Stopped, Tone::Neutral),
            FileChangeStatus::Conflict => (StatusShape::Bad, Tone::Danger),
            _ => (StatusShape::Warn, Tone::Warning),
        };
        file_list = file_list.child(
            h_row()
                .id(SharedString::from(format!("chat-rv-file-{ix}")))
                .w_full()
                .justify_between()
                .gap(px(6.0))
                .px(px(8.0))
                .py(px(4.5))
                .rounded(px(6.0))
                .cursor_pointer()
                .bg(to_hsla(if is_sel { p.accent_soft } else { p.pane }))
                .border_1()
                .border_color(to_hsla(if is_sel {
                    p.accent_line.composite_over(p.accent_soft)
                } else {
                    p.line.composite_over(p.pane)
                }))
                .hover(|s| s.bg(to_hsla(p.hover.composite_over(p.pane))))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.select_review_file(path_click.clone(), cx);
                }))
                .child(
                    h_row()
                        .flex_1()
                        .min_w_0()
                        .gap(px(6.0))
                        .child(status_indicator(shape, cx))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .font_family(mono_font_family(cx))
                                .text_xs()
                                .font_weight(if is_sel {
                                    gpui_kit::FontWeight::SEMIBOLD
                                } else {
                                    gpui_kit::FontWeight::MEDIUM
                                })
                                .text_color(to_hsla(p.ink))
                                .truncate()
                                .child(SharedString::from(g.path.clone())),
                        ),
                )
                .child(
                    h_row()
                        .flex_shrink_0()
                        .gap(px(5.0))
                        .child(badge(file_change_status_label(g.status, cx), tone, cx))
                        .child(
                            div()
                                .text_xs()
                                .text_color(to_hsla(p.ok))
                                .child(format!("+{}", g.added)),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(to_hsla(p.bad))
                                .child(format!("−{}", g.removed)),
                        ),
                ),
        );
    }

    let edit_count = selected_group.change_ids.len();
    let file_keep_ids = selected_group.active_ids.clone();
    let file_undo_ids = selected_group.change_ids.clone();
    let is_conflict = selected_group.status == FileChangeStatus::Conflict;
    let actionable = matches!(
        selected_group.status,
        FileChangeStatus::Pending | FileChangeStatus::Conflict
    );
    let path_copy = selected_group.path.clone();
    let path_ext = selected_group.path.clone();
    let has_ws_dir = view
        .session
        .as_ref()
        .is_some_and(|s| s.workspace_dir.is_some());

    let toolbar = h_row()
        .w_full()
        .flex_shrink_0()
        .justify_between()
        .gap(px(6.0))
        .px(px(10.0))
        .py(px(6.0))
        .border_b_1()
        .border_color(to_hsla(p.line.composite_over(p.surface)))
        .bg(to_hsla(p.surface))
        .child({
            let mode_labels = [
                ch.rv_net_diff().to_owned(),
                ch.rv_per_edit_count(edit_count),
            ];
            let ent_dm = cx.entity().clone();
            segmented_toggle(
                "chat-rv-mode",
                &mode_labels,
                usize::from(view.review_diff_mode == ReviewDiffMode::PerEdit),
                move |idx, _, cx| {
                    let mode = if idx == 1 {
                        ReviewDiffMode::PerEdit
                    } else {
                        ReviewDiffMode::Net
                    };
                    ent_dm.update(cx, |this, cx| this.set_review_diff_mode(mode, cx));
                },
                cx,
            )
        })
        .child(
            h_row()
                .gap(px(4.0))
                .child(
                    btn_icon("chat-rv-copy-path", UiIcon::Copy)
                        .tooltip(ch.trace_copy_path())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let _ = clipboard::set_text(&path_copy);
                            this.status_msg =
                                Some((Tone::Success, ch.trace_copied_path().to_owned()));
                            cx.notify();
                        })),
                )
                .children(has_ws_dir.then(|| {
                    btn_icon("chat-rv-open-ext", UiIcon::ExternalLink)
                        .tooltip(ch.trace_open_external())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.open_workspace_file_external(path_ext.clone(), cx);
                        }))
                }))
                .child(
                    btn_secondary("chat-rv-keep-file", ch.changes_keep())
                        .disabled(!actionable)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.keep_changes(file_keep_ids.clone(), cx);
                        })),
                )
                .child(
                    btn_danger(
                        "chat-rv-undo-file",
                        if is_conflict {
                            crate::ui::tr(cx).common().change_force_undo()
                        } else {
                            ch.inspector_undo()
                        },
                    )
                    .disabled(selected_group.status == FileChangeStatus::Undone)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.undo_changes_with_force(file_undo_ids.clone(), is_conflict, cx);
                    })),
                ),
        );

    let precheck_card = view
        .review_undo_precheck
        .then(|| render_undo_precheck(view, &groups, cx));
    let diff_area = render_diff_body(view, selected_group, cx);

    v_col()
        .id("chat-review-panel")
        .size_full()
        .min_w_0()
        .bg(to_hsla(p.surface))
        .border_l_1()
        .border_color(to_hsla(p.line.composite_over(p.surface)))
        .child(header)
        .children(precheck_card)
        .child(file_list)
        .child(toolbar)
        .child(diff_area)
        .into_any_element()
}

fn render_diff_body(
    view: &ChatView,
    selected: &GroupedFileChange,
    cx: &mut Context<ChatView>,
) -> AnyElement {
    let p = palette(cx);
    let ch = crate::ui::tr(cx).chat();
    let cfg = crate::ui::code_editor_config(cx);
    let mono = cfg.font_family;
    let code_px = f32::from(cfg.font_size_px);
    let show_ln = cfg.line_numbers;
    let active_change_id = selected
        .active_ids
        .first()
        .or_else(|| selected.change_ids.first())
        .cloned();
    let can_revert_hunk = view.can_revert_hunk_in_current_view(&selected.path);

    let mut container = v_col()
        .id("chat-rv-diff-scroll")
        .flex_1()
        .min_h_0()
        .w_full()
        .p(px(10.0))
        .gap(px(8.0))
        .children((selected.status == FileChangeStatus::Conflict).then(|| {
            alert_banner(
                Tone::Warning,
                crate::ui::tr(cx).common().change_conflict_hint(),
                None,
                cx,
            )
        }));
    let expected_key = view.expected_review_diff_key(selected, cfg.tab_size);
    if let Some((err_key, err)) = &view.review_diff_error
        && expected_key.as_deref() == Some(err_key.as_str())
    {
        return container
            .child(alert_banner(Tone::Danger, err.clone(), None, cx))
            .into_any_element();
    }
    let Some(cached) = view
        .review_diff_cache
        .as_ref()
        .filter(|c| expected_key.as_deref() == Some(c.key.as_str()))
    else {
        return container
            .child(empty_inline(
                crate::ui::tr(cx).common().loading(),
                None,
                None,
                cx,
            ))
            .into_any_element();
    };
    if cached.binary {
        return container
            .child(
                div()
                    .text_xs()
                    .text_color(to_hsla(p.muted))
                    .child(ch.modals_binary_file_changed()),
            )
            .into_any_element();
    }

    let rows = Arc::clone(&cached.rows);
    let list_state = cached.list_state.clone();
    let scrollbar_state = list_state.clone();
    let selected_path = selected.path.clone();
    let cid_hunk = active_change_id.unwrap_or_default();
    let ent = cx.entity().clone();
    let vlist = list(list_state, move |row_ix, _window, cx| {
        let Some(row) = rows.get(row_ix) else {
            return div().into_any_element();
        };
        let p = palette(cx);
        let ch = crate::ui::tr(cx).chat();
        match row {
            ReviewDiffRow::HunkHeader { hunk_ix, header } => {
                let hunk_ix = *hunk_ix;
                let cid = cid_hunk.clone();
                let ent_btn = ent.clone();
                h_row()
                    .w_full()
                    .mt(if row_ix > 0 { px(8.0) } else { px(0.0) })
                    .justify_between()
                    .px(px(10.0))
                    .py(px(4.0))
                    .bg(to_hsla(p.pane))
                    .border_1()
                    .border_color(to_hsla(p.line.composite_over(p.pane)))
                    .rounded_t(px(6.0))
                    .font_family(mono.clone())
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(to_hsla(p.accent_ink))
                            .truncate()
                            .child(header.clone()),
                    )
                    .children(can_revert_hunk.then(|| {
                        btn_ghost(
                            SharedString::from(format!("chat-rv-revert-hunk-{hunk_ix}")),
                            format!("{} ↺", ch.rv_revert_hunk()),
                        )
                        .on_click(move |_, _, cx| {
                            ent_btn.update(cx, |this, cx| {
                                this.revert_change_hunk(cid.clone(), hunk_ix, cx);
                            });
                        })
                    }))
                    .into_any_element()
            }
            ReviewDiffRow::Line {
                hunk_ix,
                line_ix,
                kind,
                line_no,
                text,
            } => {
                let (bg, fg) = match kind {
                    DiffLineKind::Add => (
                        to_hsla(p.diff_add_bg.composite_over(p.surface)),
                        to_hsla(p.diff_add),
                    ),
                    DiffLineKind::Del => (
                        to_hsla(p.diff_del_bg.composite_over(p.surface)),
                        to_hsla(p.diff_del),
                    ),
                    DiffLineKind::Context => (to_hsla(p.surface), to_hsla(p.ink_2)),
                };
                let ln = *line_no;
                let path_for_line = selected_path.clone();
                let ent_click = ent.clone();
                let (is_commenting, comment_input) = {
                    let v = ent.read(cx);
                    (
                        v.review_comment_target
                            .as_ref()
                            .is_some_and(|(cp, cl)| cp == &selected_path && *cl == ln),
                        v.review_comment_input.clone(),
                    )
                };
                let line_el = h_row()
                    .id(SharedString::from(format!(
                        "chat-rv-line-{hunk_ix}-{line_ix}"
                    )))
                    .w_full()
                    .bg(bg)
                    .border_x_1()
                    .border_color(to_hsla(p.line.composite_over(p.surface)))
                    .font_family(mono.clone())
                    .px(px(8.0))
                    .py(px(1.5))
                    .gap(px(8.0))
                    .cursor_pointer()
                    .on_click(move |_, window, cx| {
                        let path = path_for_line.clone();
                        ent_click.update(cx, |this, cx| {
                            this.review_comment_target = Some((path, ln));
                            this.review_comment_input
                                .update(cx, |inp, cx| inp.set_value("", window, cx));
                            if let Some(cache) = &this.review_diff_cache {
                                cache.list_state.remeasure_items(0..cache.rows.len());
                            }
                            cx.notify();
                        });
                    })
                    .children(show_ln.then(|| {
                        div()
                            .w(px(38.0))
                            .flex_shrink_0()
                            .text_right()
                            .text_size(px((code_px - 1.0).max(9.0)))
                            .text_color(to_hsla(p.faint))
                            .child(format!("+ {ln}"))
                    }))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(code_px))
                            .text_color(fg)
                            .child(text.clone()),
                    );
                if is_commenting {
                    let ent_cancel = ent.clone();
                    let ent_save = ent.clone();
                    v_col()
                        .w_full()
                        .child(line_el)
                        .child(
                            h_row()
                                .w_full()
                                .gap(px(6.0))
                                .p(px(8.0))
                                .bg(to_hsla(p.pane))
                                .border_1()
                                .border_color(to_hsla(p.line.composite_over(p.pane)))
                                .child(div().flex_1().child(text_input(&comment_input)))
                                .child(
                                    btn_ghost(
                                        "chat-rv-comment-cancel",
                                        crate::ui::tr(cx).common().cancel(),
                                    )
                                    .on_click(
                                        move |_, _, cx| {
                                            ent_cancel.update(cx, |this, cx| {
                                                this.review_comment_target = None;
                                                if let Some(cache) = &this.review_diff_cache {
                                                    cache
                                                        .list_state
                                                        .remeasure_items(0..cache.rows.len());
                                                }
                                                cx.notify();
                                            });
                                        },
                                    ),
                                )
                                .child(
                                    btn_primary("chat-rv-comment-save", ch.rv_comment_add())
                                        .on_click(move |_, _, cx| {
                                            ent_save.update(cx, |this, cx| {
                                                this.submit_review_comment(cx);
                                            });
                                        }),
                                ),
                        )
                        .into_any_element()
                } else {
                    line_el.into_any_element()
                }
            }
            ReviewDiffRow::Omitted(n) => div()
                .py(px(6.0))
                .text_xs()
                .text_color(to_hsla(p.muted))
                .child(ch.trace_more_lines(*n))
                .into_any_element(),
        }
    })
    .flex_1()
    .size_full();

    container = container.child(
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(vlist)
            .vertical_scrollbar(&scrollbar_state),
    );
    container.into_any_element()
}
