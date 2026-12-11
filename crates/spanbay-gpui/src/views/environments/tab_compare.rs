//! Environment Compare diff sub-tab for `EnvironmentsView`.

use gpui_kit::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    Styled as _, div, px,
};
use spanbay_desktop::core::app::CompareState;
use spanbay_desktop::i18n::Tr;

use crate::ui::{
    Anchor, ScrollableElement as _, Tone, badge, card, data_row, empty_inline, h_row, palette,
    section_header, select_dropdown_with_dot, table_header, to_hsla, toggle_switch,
};
use crate::views::global_ref_picker::env_color_hsla;

use super::state::EnvironmentsView;

pub fn render_compare_tab(
    view: &EnvironmentsView,
    cx: &mut Context<EnvironmentsView>,
) -> AnyElement {
    let ev = Tr(view.lang).environments();
    let p = palette(cx);
    let current_id = view.selected_env_id.as_deref().unwrap_or_default();
    let others: Vec<_> = view
        .environments
        .iter()
        .filter(|e| e.id != current_id)
        .collect();

    if others.is_empty() {
        return div()
            .p(px(16.0))
            .child(empty_inline(
                ev.tab_analysis_create_a_second_environment_to(),
                None,
                None,
                cx,
            ))
            .into_any_element();
    }

    let cmp_opts: Vec<_> = others
        .iter()
        .map(|o| {
            (
                Some(env_color_hsla(o.color, cx)),
                SharedString::from(o.name.clone()),
                o.id.clone(),
            )
        })
        .collect();
    let active_other = view
        .compare_target_id
        .as_deref()
        .and_then(|id| others.iter().find(|e| e.id == id).copied())
        .or_else(|| others.first().copied());
    let (cmp_dot, cmp_lbl, cmp_cur) = active_other.map_or_else(
        || (None, SharedString::from("—"), String::new()),
        |e| {
            (
                Some(env_color_hsla(e.color, cx)),
                e.name.clone().into(),
                e.id.clone(),
            )
        },
    );
    let ent_cmp = cx.entity().clone();
    let picker = h_row()
        .gap(px(8.0))
        .child(
            div()
                .text_xs()
                .text_color(to_hsla(p.muted))
                .child(ev.tab_analysis_compare_with()),
        )
        .child(
            select_dropdown_with_dot(
                "env-cmp",
                cmp_dot,
                cmp_lbl,
                view.compare_target_id.is_some(),
                220.0,
                cmp_opts,
                cmp_cur,
                move |oid, _, cx| {
                    ent_cmp.update(cx, |this, cx| {
                        this.compare_target_id = Some(oid);
                        this.refresh_env_analysis(cx);
                        cx.notify();
                    });
                },
                cx,
            )
            .anchor(Anchor::TopLeft),
        );

    let include_glob_btn = h_row()
        .gap(px(6.0))
        .child(
            div()
                .text_xs()
                .text_color(to_hsla(p.ink_2))
                .child(ev.tab_analysis_include_globals_fallback()),
        )
        .child(
            toggle_switch("env-cmp-glob", view.compare_include_globals).on_click(cx.listener(
                |this, _, _, cx| {
                    this.compare_include_globals = !this.compare_include_globals;
                    this.refresh_env_analysis(cx);
                    cx.notify();
                },
            )),
        );

    let mut tbl = card(cx)
        .p(px(14.0))
        .gap(px(6.0))
        .child(section_header(
            ev.tab_analysis_environment_diff_secrets_compared_constant(),
            Some(include_glob_btn.into_any_element()),
            cx,
        ))
        .child(picker)
        .child(table_header(
            &[
                (ev.cmp_state(), Some(92.0)),
                (ev.tab_analysis_key(), Some(160.0)),
                (ev.tab_analysis_current(), None),
                (ev.tab_analysis_target(), None),
            ],
            cx,
        ));

    if view.compare_rows.is_empty() {
        tbl = tbl.child(empty_inline(
            ev.tab_analysis_no_enabled_variables_to_compare(),
            None,
            None,
            cx,
        ));
    } else {
        for row in &view.compare_rows {
            let (lbl, tone) = match row.state {
                CompareState::Same => (ev.tab_analysis_same(), Tone::Success),
                CompareState::Differs => (ev.tab_analysis_differs(), Tone::Warning),
                CompareState::OnlyLeft => (ev.tab_analysis_left_only(), Tone::Accent),
                CompareState::OnlyRight => (ev.tab_analysis_right_only(), Tone::Danger),
            };
            let fmt_side = |val: &Option<String>, sec: bool, glob: bool| {
                let base = if sec {
                    "••••••••".to_owned()
                } else {
                    val.clone().unwrap_or_else(|| "—".to_owned())
                };
                if glob {
                    format!("{base} (global)")
                } else {
                    base
                }
            };
            let mut cmp_row = data_row(cx)
                .child(div().w(px(92.0)).child(badge(lbl, tone, cx)))
                .child(
                    div()
                        .w(px(160.0))
                        .text_xs()
                        .font_weight(gpui_kit::FontWeight::MEDIUM)
                        .text_color(to_hsla(p.ink))
                        .truncate()
                        .child(row.key.clone()),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_xs()
                        .text_color(to_hsla(p.ink_2))
                        .truncate()
                        .child(fmt_side(&row.left, row.left_secret, row.left_global)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_xs()
                        .text_color(to_hsla(p.ink_2))
                        .truncate()
                        .child(fmt_side(&row.right, row.right_secret, row.right_global)),
                );
            if row.state == CompareState::Differs {
                cmp_row = cmp_row.rounded(px(5.0)).bg(to_hsla(p.warn_soft));
            } else if matches!(row.state, CompareState::OnlyLeft | CompareState::OnlyRight) {
                cmp_row = cmp_row.rounded(px(5.0)).bg(to_hsla(p.accent_soft));
            }
            tbl = tbl.child(cmp_row);
        }
    }

    div()
        .id("env-compare-scroll")
        .size_full()
        .overflow_y_scrollbar()
        .p(px(16.0))
        .child(tbl)
        .into_any_element()
}
