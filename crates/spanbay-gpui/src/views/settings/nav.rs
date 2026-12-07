//! Left sidebar navigation rail for [`SettingsView`] with grouped typography hierarchy,
//! live bilingual search, and MCP attention indicator.

use gpui_kit::{Context, IntoElement as _, ParentElement as _, SharedString, Styled as _, div, px};
use spanbay_desktop::core::model::settings::Language;
use spanbay_desktop::state::{SettingsGroup, SettingsSection};

use crate::ui::{
    ScrollableElement as _, StatusShape, UiIcon, btn_ghost, btn_secondary, empty_inline, h_row,
    icon_xs, is_compact, list_row, palette, search_input_with_kbd, status_indicator, to_hsla,
    v_col,
};

use super::input_subs;
use super::state_inputs::{SettingsModal, section_matches_query};
use super::{SettingsView, agent};

pub(super) fn render_settings_header(
    view: &SettingsView,
    lang: Language,
    cx: &mut Context<SettingsView>,
) -> gpui_kit::Div {
    let p = palette(cx);
    let group_lbl = view.active.group().label(lang);
    let page_lbl = view.active.label(lang);
    let show_group_crumb = group_lbl != page_lbl;
    let sub_crumb = if view.active == SettingsSection::Mcp {
        view.agent_view
            .as_ref()
            .and_then(|ag| ag.read(cx).mcp_sub_breadcrumb(cx))
    } else if view.active == SettingsSection::Catalog {
        view.catalog_view
            .as_ref()
            .and_then(|cat| cat.read(cx).sub_breadcrumb(cx))
    } else {
        None
    };
    let page_crumb_text = match sub_crumb {
        Some(sub) => format!("{page_lbl} › {sub}"),
        None => page_lbl.to_owned(),
    };
    let breadcrumb_row = h_row()
        .gap(px(6.0))
        .children(show_group_crumb.then(|| {
            h_row()
                .gap(px(6.0))
                .text_xs()
                .text_color(to_hsla(p.muted))
                .child(group_lbl)
                .child("›")
        }))
        .child(
            div()
                .text_sm()
                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                .text_color(to_hsla(p.ink))
                .child(page_crumb_text),
        );
    let (agent_err, agent_unsaved) = if view.active.group() == SettingsGroup::Agent
        && let Some(ag) = &view.agent_view
    {
        let av = ag.read(cx);
        (av.has_error(cx), av.has_unsaved())
    } else {
        (false, false)
    };
    let status_mark = (!matches!(
        view.active,
        SettingsSection::About | SettingsSection::Catalog
    ))
    .then(|| {
        let (fg, shape, text) = if view.last_save_error || agent_err {
            (
                to_hsla(p.bad),
                StatusShape::Bad,
                crate::ui::tr(cx).settings().settings_save_error(),
            )
        } else if agent_unsaved {
            (
                to_hsla(p.warn),
                StatusShape::Warn,
                crate::ui::tr(cx)
                    .settings()
                    .page_personalization_unsaved_changes(),
            )
        } else {
            (
                to_hsla(p.ink_2),
                StatusShape::Ok,
                crate::ui::tr(cx).settings().settings_auto_saved(),
            )
        };
        h_row()
            .gap(px(6.0))
            .text_xs()
            .font_weight(gpui_kit::FontWeight::MEDIUM)
            .text_color(fg)
            .child(status_indicator(shape, cx))
            .child(text)
    });
    let restore_page_btn = input_subs::can_reset_page(view.active).then(|| {
        let sec = view.active;
        btn_ghost(
            "settings-restore-page",
            crate::ui::tr(cx)
                .settings()
                .settings_restore_page_defaults(),
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            this.modal = Some(SettingsModal::ConfirmRestorePage(sec));
            cx.notify();
        }))
    });
    let header_h = if is_compact(cx) { 42.0 } else { 48.0 };
    h_row()
        .h(px(header_h))
        .flex_shrink_0()
        .justify_between()
        .px(px(16.0))
        .bg(to_hsla(p.surface))
        .border_b_1()
        .border_color(to_hsla(p.line.composite_over(p.surface)))
        .child(breadcrumb_row)
        .child(
            h_row()
                .gap(px(10.0))
                .children(status_mark)
                .children(restore_page_btn),
        )
}

pub(super) fn render_settings_sidebar(
    view: &SettingsView,
    cx: &mut Context<SettingsView>,
) -> gpui_kit::Div {
    let p = palette(cx);
    let lang = crate::ui::active_language(cx);
    let raw_q = view.search_input.read(cx).value();
    let trimmed_q = raw_q.trim();
    let q_lower = (!trimmed_q.is_ascii()).then(|| trimmed_q.to_lowercase());
    let query = q_lower.as_deref().unwrap_or(trimmed_q);
    let mcp_attn = view
        .agent_view
        .as_ref()
        .map(|v| v.read(cx).mcp_attention_count())
        .unwrap_or_else(|| agent::count_mcp_attention(&view.mcp_servers));

    let mut nav = v_col()
        .flex_1()
        .gap(px(2.0))
        .p(px(10.0))
        .overflow_y_scrollbar();

    let mut nav_hits = 0usize;
    let mut group_idx = 0usize;
    for group in SettingsGroup::ALL {
        let matching: Vec<SettingsSection> = SettingsSection::ALL
            .into_iter()
            .filter(|s| s.group() == group && section_matches_query(*s, query))
            .collect();
        if matching.is_empty() {
            continue;
        }
        nav_hits += matching.len();
        let grp_hdr = h_row()
            .px(px(8.0))
            .pt(px(if group_idx == 0 { 4.0 } else { 14.0 }))
            .pb(px(4.0))
            .text_size(px(11.0))
            .font_weight(gpui_kit::FontWeight::MEDIUM)
            .text_color(to_hsla(p.faint))
            .child(group.label(lang));
        group_idx += 1;
        nav = nav.child(grp_hdr);
        for sec in matching {
            let el = sec.label(Language::En);
            let is_active = view.active == sec;
            let show_mcp_warn = sec == SettingsSection::Mcp && mcp_attn > 0;
            nav = nav.child(
                list_row(
                    SharedString::from(format!("set-nav-{el}")),
                    is_active,
                    cx,
                    cx.listener(move |this, _, _, cx| {
                        this.set_section(sec, cx);
                    }),
                )
                .pl(px(14.0))
                .justify_between()
                .child(
                    div()
                        .text_size(px(13.0))
                        .font_weight(if is_active {
                            gpui_kit::FontWeight::SEMIBOLD
                        } else {
                            gpui_kit::FontWeight::MEDIUM
                        })
                        .child(sec.label(lang)),
                )
                .children(show_mcp_warn.then(|| {
                    h_row()
                        .gap(px(4.0))
                        .text_size(px(10.5))
                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                        .text_color(to_hsla(p.warn))
                        .child(status_indicator(StatusShape::Warn, cx))
                        .child(crate::ui::tr(cx).settings().nav_attention())
                })),
            );
        }
    }

    if nav_hits == 0 {
        nav = nav.child(empty_inline(
            crate::ui::tr(cx).settings().nav_no_matching_settings(),
            Some(SharedString::from(
                crate::ui::tr(cx)
                    .settings()
                    .nav_try_proxy_timeout_backup_shortcuts(),
            )),
            Some(
                btn_secondary("set-nav-clear", crate::ui::tr(cx).settings().nav_clear())
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.search_input
                            .update(cx, |i, cx| i.set_value("", window, cx));
                        cx.notify();
                    }))
                    .into_any_element(),
            ),
            cx,
        ));
    }

    let header_h = if is_compact(cx) { 42.0 } else { 48.0 };
    let find_kbd = if cfg!(target_os = "macos") {
        "⌘F"
    } else {
        "Ctrl+F"
    };

    v_col()
        .w(px(256.0))
        .h_full()
        .bg(to_hsla(p.pane))
        .border_r_1()
        .border_color(to_hsla(p.line.composite_over(p.pane)))
        .child(
            h_row()
                .w_full()
                .h(px(header_h))
                .flex_shrink_0()
                .px(px(10.0))
                .border_b_1()
                .border_color(to_hsla(p.line.composite_over(p.pane)))
                .child(
                    btn_ghost("settings-back", crate::ui::tr(cx).settings().nav_back())
                        .icon(icon_xs(UiIcon::ChevronLeft))
                        .on_click(cx.listener(|this, _, _, cx| {
                            if this.active == SettingsSection::Catalog
                                && let Some(cat) = this.catalog_view.clone()
                                && cat.update(cx, |v, cx| v.dismiss_modal_or_route(cx))
                            {
                                return;
                            }
                            this.pending_back.set(true);
                            cx.notify();
                        })),
                ),
        )
        .child(
            div()
                .w_full()
                .px(px(10.0))
                .pt(px(10.0))
                .pb(px(4.0))
                .child(search_input_with_kbd(&view.search_input, find_kbd, cx)),
        )
        .child(nav)
}
