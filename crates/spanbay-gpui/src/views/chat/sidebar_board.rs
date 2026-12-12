//! Shared sidebar section heading (`group_label`), the board-fed Needs you flags with rows for
//! waiting chats outside the loaded page, and the Recently Deleted (`最近删除`) list.

use std::collections::{HashMap, HashSet};

use gpui_kit::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, Styled as _, div, px,
};
use spanbay_desktop::core::agent::dto::AgentBoardRow;
use spanbay_desktop::core::model::agent::AgentRunStatus;

use crate::ui::{
    Disableable as _, ScrollableElement as _, StatusShape, btn_ghost, btn_secondary, empty_inline,
    h_row, list_row, palette, section_heading, status_indicator, to_hsla, track_test_bounds, v_col,
};

use super::ChatView;

/// What the board feed says about each chat.
pub struct NeedsYouFlags<'a> {
    /// Chats waiting for the user (approval, question, plan, cost pause or timed-out approval).
    pub waiting: HashSet<&'a str>,
    /// Chats whose ended run failed or was interrupted and nobody has opened it.
    pub failed_unseen: HashMap<&'a str, AgentRunStatus>,
    /// Waiting chats missing from the loaded page (paged out or filtered by the search), one row
    /// per chat, ordered by approval request time (run start when none), then chat id.
    pub off_page: Vec<&'a AgentBoardRow>,
}

/// Reads the board's Needs you lane, which covers every chat, not only the loaded page.
pub fn needs_you_flags(view: &ChatView) -> NeedsYouFlags<'_> {
    let mut flags = NeedsYouFlags {
        waiting: HashSet::new(),
        failed_unseen: HashMap::new(),
        off_page: Vec::new(),
    };
    let Some(board) = &view.board else {
        return flags;
    };
    let mut page: Option<HashSet<&str>> = None;
    for r in &board.needs_you {
        let sid = r.run.session_id.as_str();
        if matches!(
            r.run.status,
            AgentRunStatus::Failed | AgentRunStatus::Interrupted
        ) {
            let seen = flags.failed_unseen.entry(sid).or_insert(r.run.status);
            if r.run.status == AgentRunStatus::Failed {
                *seen = AgentRunStatus::Failed;
            }
        } else if (r.wait.is_some()
            || r.run.status == AgentRunStatus::WaitingApproval
            || (r.approval_timed_out && r.run.status.is_active()))
            && flags.waiting.insert(sid)
            && !page
                .get_or_insert_with(|| view.sessions.iter().map(|s| s.id.as_str()).collect())
                .contains(sid)
        {
            flags.off_page.push(r);
        }
    }
    flags.off_page.sort_by_key(|r| {
        let at = r
            .pending_approval
            .as_ref()
            .map_or(r.run.started_at_ms, |a| a.requested_ms);
        (at, r.run.session_id.as_str())
    });
    flags
}

/// A waiting chat outside the loaded page: warning mark and title; a click opens the chat.
pub fn render_off_page_row(
    view: &ChatView,
    row: &AgentBoardRow,
    cx: &mut Context<ChatView>,
) -> AnyElement {
    let p = palette(cx);
    let sid = row.run.session_id.clone();
    let sel = view.thread.session_id == sid;
    let title = if row.title.trim().is_empty() {
        crate::ui::tr(cx).chat().header_new_chat().to_owned()
    } else {
        row.title.clone()
    };
    let key = format!("chat-s-{sid}");
    let open = cx.listener(move |this, _, _, cx| this.open_session(sid.clone(), cx));
    let row = list_row(SharedString::from(key.clone()), sel, cx, open)
        .items_center()
        .py(px(6.0))
        .gap(px(5.0))
        .child(status_indicator(StatusShape::Warn, cx))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(px(13.0))
                .font_weight(if sel {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::MEDIUM
                })
                .text_color(to_hsla(if sel { p.ink } else { p.ink_2 }))
                .truncate()
                .child(SharedString::from(title)),
        );
    track_test_bounds(row, move || key).into_any_element()
}

pub fn group_label(
    title: &'static str,
    count: Option<usize>,
    shape: Option<StatusShape>,
    cx: &gpui_kit::App,
) -> gpui_kit::Div {
    let p = palette(cx);
    h_row()
        .justify_between()
        .px(px(8.0))
        .pt(px(8.0))
        .pb(px(3.0))
        .child(
            h_row()
                .gap(px(5.0))
                .children(shape.map(|s| status_indicator(s, cx)))
                .child(section_heading(title, cx)),
        )
        .children(count.map(|c| {
            div()
                .text_xs()
                .text_color(to_hsla(p.faint))
                .child(SharedString::from(c.to_string()))
        }))
}

pub fn render_trash_list(view: &ChatView, cx: &mut Context<ChatView>) -> AnyElement {
    let p = palette(cx);
    let mut list = v_col().w_full().gap(px(4.0)).p(px(8.0));
    if view.trash_sessions.is_empty() {
        list = list.child(empty_inline(
            crate::ui::tr(cx).chat().sidebar_board_trash_is_empty(),
            None,
            None,
            cx,
        ));
    } else {
        let untitled = crate::ui::tr(cx).chat().header_new_chat();
        for s in &view.trash_sessions {
            let sid = s.id.clone();
            let title = if s.title.trim().is_empty() {
                untitled.to_owned()
            } else {
                s.title.clone()
            };
            list = list.child(
                h_row()
                    .justify_between()
                    .gap(px(6.0))
                    .px(px(8.0))
                    .py(px(6.0))
                    .rounded(px(7.0))
                    .bg(to_hsla(p.surface))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .text_color(to_hsla(p.ink))
                            .truncate()
                            .child(title),
                    )
                    .child(
                        btn_ghost(
                            SharedString::from(format!("chat-tr-res-{}", s.id)),
                            crate::ui::tr(cx).chat().pane_deleted_restore(),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.restore_session(sid.clone(), cx);
                        })),
                    ),
            );
        }
        if view.trash_next_cursor.is_some() {
            list = list.child(
                h_row().w_full().justify_center().pt(px(6.0)).child(
                    btn_secondary(
                        "chat-trash-load-more",
                        if view.trash_loading_more {
                            crate::ui::tr(cx).common().loading()
                        } else {
                            crate::ui::tr(cx).chat().sidebar_board_load_more_trash()
                        },
                    )
                    .disabled(view.trash_loading_more)
                    .on_click(cx.listener(|this, _, _, cx| this.load_more_trash(cx))),
                ),
            );
        }
    }
    div()
        .id("chat-trash-scroll")
        .size_full()
        .overflow_y_scrollbar()
        .child(list)
        .into_any_element()
}
