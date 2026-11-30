//! Native anchored popovers for the Chat composer:
//! unified Execution Mode (`Ask / Auto read-only / Plan / Full access`), and
//! unified Model · Reasoning Effort · Web Search selector.

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{Context, IntoElement, ParentElement as _, SharedString, Styled as _, div, px};
use spanbay_desktop::core::agent::model::ReasoningEffort;
use spanbay_desktop::core::app::agent_sandbox_test_impl;
use spanbay_desktop::core::model::settings::ToolApproval;
use spanbay_desktop::state::SettingsSection;

use crate::ui::{
    Anchor, ScrollableElement as _, Tone, UiIcon, badge, btn_ghost, h_row, icon_xs, list_row,
    palette, pill_btn, popover, search_input, section_heading, to_hsla, v_col,
};

use super::ChatView;
use super::types::ChatHandoff;

pub fn render_perm_popover(
    view: &ChatView,
    mode: ToolApproval,
    cx: &mut Context<ChatView>,
) -> impl IntoElement {
    let ch = crate::ui::tr(cx).chat();
    let plan_on = view.plan_mode;
    let (label, glyph) = if plan_on {
        (ch.composer_plan(), UiIcon::ListChecks)
    } else {
        match mode {
            ToolApproval::Ask => (ch.composer_popovers_ask(), UiIcon::Shield),
            ToolApproval::AutoReadOnly => (ch.composer_popovers_auto_reads(), UiIcon::ShieldCheck),
            ToolApproval::AutoAll => (ch.composer_perm_full(), UiIcon::ShieldAlert),
        }
    };
    let chat_ref = cx.entity().clone();
    let options: [(ToolApproval, &str, &str); 3] = [
        (
            ToolApproval::Ask,
            ch.composer_perm_ask(),
            ch.composer_popovers_confirm_before_every_tool_call(),
        ),
        (
            ToolApproval::AutoReadOnly,
            ch.composer_popovers_auto_read_only(),
            ch.composer_popovers_auto_allow_reads_ask_for(),
        ),
        (
            ToolApproval::AutoAll,
            ch.composer_perm_full(),
            ch.composer_popovers_auto_run_tools_hard_blocks(),
        ),
    ];
    let plan_title = ch.plan_region();
    let plan_desc = ch.composer_plan_desc();

    popover("chat-perm-popover")
        .anchor(Anchor::BottomLeft)
        .trigger(
            pill_btn(
                "chat-perm-trigger",
                label,
                Some(glyph),
                plan_on || mode == ToolApproval::AutoAll,
            )
            .tooltip(crate::app::actions::label_with_shortcut(
                label,
                "chat.cycle_mode",
                cx,
            )),
        )
        .content(move |_st, _window, pop_cx| {
            let pop_p = palette(pop_cx);
            let mut box_el = v_col().w(px(284.0)).gap(px(4.0)).child(
                div().px(px(6.0)).pb(px(2.0)).child(section_heading(
                    crate::ui::tr(pop_cx)
                        .chat()
                        .composer_popovers_permission_mode(),
                    pop_cx,
                )),
            );
            for (opt, title, desc) in options {
                let selected = !plan_on && opt == mode;
                let entity = chat_ref.clone();
                let pop_handle = pop_cx.entity().clone();
                box_el = box_el.child(
                    list_row(
                        SharedString::from(format!("perm-opt-{opt:?}")),
                        selected,
                        pop_cx,
                        move |_, window, cx| {
                            entity.update(cx, |this, cx| {
                                if this.plan_mode {
                                    this.toggle_plan_mode(cx);
                                }
                                this.request_permission_mode(opt, cx);
                            });
                            pop_handle.update(cx, |st, cx| st.dismiss(window, cx));
                        },
                    )
                    .child(
                        v_col()
                            .flex_1()
                            .gap(px(1.0))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(gpui_kit::FontWeight::MEDIUM)
                                    .text_color(to_hsla(pop_p.ink))
                                    .child(title),
                            )
                            .child(div().text_xs().text_color(to_hsla(pop_p.muted)).child(desc)),
                    )
                    .children(selected.then(|| {
                        div()
                            .text_color(to_hsla(pop_p.accent))
                            .child(icon_xs(UiIcon::Check))
                    })),
                );
            }
            let ent_plan = chat_ref.clone();
            let pop_plan = pop_cx.entity().clone();
            box_el = box_el.child(
                list_row("chat-plan-toggle", plan_on, pop_cx, move |_, window, cx| {
                    ent_plan.update(cx, |this, cx| this.toggle_plan_mode(cx));
                    pop_plan.update(cx, |st, cx| st.dismiss(window, cx));
                })
                .child(
                    v_col()
                        .flex_1()
                        .gap(px(1.0))
                        .child(
                            div()
                                .text_xs()
                                .font_weight(gpui_kit::FontWeight::MEDIUM)
                                .text_color(to_hsla(pop_p.ink))
                                .child(plan_title),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(to_hsla(pop_p.muted))
                                .child(plan_desc),
                        ),
                )
                .children(plan_on.then(|| {
                    div()
                        .text_color(to_hsla(pop_p.accent))
                        .child(icon_xs(UiIcon::Check))
                })),
            );
            let ent_link = chat_ref.clone();
            let pop_link = pop_cx.entity().clone();
            let sb = agent_sandbox_test_impl();
            box_el.child(
                v_col()
                    .gap(px(4.0))
                    .pt(px(5.0))
                    .border_t_1()
                    .border_color(to_hsla(pop_p.line.composite_over(pop_p.surface)))
                    .child(
                        h_row()
                            .justify_between()
                            .px(px(6.0))
                            .child(
                                div().text_xs().text_color(to_hsla(pop_p.muted)).child(
                                    crate::ui::tr(pop_cx).chat().inspector_tabs_os_sandbox(),
                                ),
                            )
                            .child(badge(format!("{:?}", sb.tier), Tone::Accent, pop_cx)),
                    )
                    .child(
                        btn_ghost(
                            "chat-perm-eval-order",
                            crate::ui::tr(pop_cx)
                                .chat()
                                .composer_popovers_evaluation_order(),
                        )
                        .on_click(move |_, w, cx| {
                            ent_link.update(cx, |this, cx| {
                                this.pending_handoff.set(Some(ChatHandoff::OpenSettings(
                                    SettingsSection::Permissions,
                                )));
                                cx.notify();
                            });
                            pop_link.update(cx, |st, cx| st.dismiss(w, cx));
                        }),
                    ),
            )
        })
}

#[must_use]
pub fn effort_trigger_label(effort: Option<ReasoningEffort>, cx: &gpui_kit::App) -> &'static str {
    let ch = crate::ui::tr(cx).chat();
    match effort {
        None => ch.composer_popovers_effort_auto(),
        Some(ReasoningEffort::Minimal) => ch.composer_popovers_effort_minimal(),
        Some(ReasoningEffort::Low) => ch.composer_popovers_effort_low(),
        Some(ReasoningEffort::Medium) => ch.composer_popovers_effort_medium(),
        Some(ReasoningEffort::High) => ch.composer_popovers_effort_high(),
        Some(ReasoningEffort::Max) => ch.composer_popovers_effort_max(),
    }
}

pub fn render_model_popover(
    view: &ChatView,
    model_label: String,
    highlight_missing: bool,
    cx: &mut Context<ChatView>,
) -> impl IntoElement {
    let models = view.available_models.clone();
    let current_target = view.session.as_ref().and_then(|s| s.target.clone());
    let effort = view.session.as_ref().and_then(|s| s.reasoning_effort);
    let web_on = view.session.as_ref().is_some_and(|s| s.web_enabled);
    let missing_reasoning_quirk = view.active_provider_missing_reasoning_quirk();
    let chat_ref = cx.entity().clone();
    let search_ent = view.model_search_input.clone();
    let effort_lbl = effort_trigger_label(effort, cx);
    let mut trigger_text = format!("{model_label} · {effort_lbl}");
    if web_on {
        trigger_text.push_str(" · ");
        trigger_text.push_str(crate::ui::tr(cx).chat().composer_web());
    }

    popover("chat-model-popover")
        .anchor(Anchor::BottomRight)
        .trigger(
            pill_btn(
                "chat-model-trigger",
                SharedString::from(trigger_text),
                Some(if highlight_missing {
                    UiIcon::Warning
                } else {
                    UiIcon::Sparkles
                }),
                highlight_missing,
            )
            .max_w(px(340.0)),
        )
        .content(move |_st, _window, pop_cx| {
            let pop_p = palette(pop_cx);
            let pch = crate::ui::tr(pop_cx).chat();
            let q = search_ent.read(pop_cx).value().trim().to_ascii_lowercase();
            let filtered: Vec<_> = models
                .iter()
                .filter(|m| {
                    q.is_empty()
                        || m.model_id.to_ascii_lowercase().contains(&q)
                        || m.provider_name.to_ascii_lowercase().contains(&q)
                })
                .collect();

            let header = v_col()
                .gap(px(6.0))
                .px(px(6.0))
                .pb(px(6.0))
                .border_b_1()
                .border_color(to_hsla(pop_p.line.composite_over(pop_p.surface)))
                .child(section_heading(
                    pch.composer_popovers_select_model(),
                    pop_cx,
                ))
                .child(search_input(&search_ent, pop_cx));

            let body: gpui_kit::AnyElement = if filtered.is_empty() {
                div()
                    .px(px(8.0))
                    .py(px(12.0))
                    .text_xs()
                    .text_color(to_hsla(pop_p.muted))
                    .child(pch.composer_popovers_no_matching_models_add_one())
                    .into_any_element()
            } else {
                let scroll_h = ((filtered.len() as f32) * 32.0 + 8.0).clamp(64.0, 240.0);
                let mut rows = v_col().w_full().gap(px(2.0)).py(px(4.0));
                for (i, m) in filtered.iter().enumerate() {
                    let target = m.target();
                    let selected = current_target.as_ref() == Some(&target);
                    let entity = chat_ref.clone();
                    let pop_handle = pop_cx.entity().clone();
                    rows = rows.child(
                        list_row(
                            SharedString::from(format!("model-opt-{i}")),
                            selected,
                            pop_cx,
                            move |_, window, cx| {
                                let t = target.clone();
                                entity.update(cx, |this, cx| this.select_model(t, cx));
                                pop_handle.update(cx, |st, cx| st.dismiss(window, cx));
                            },
                        )
                        .justify_between()
                        .gap(px(8.0))
                        .child(
                            h_row()
                                .flex_1()
                                .min_w_0()
                                .gap(px(4.0))
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .text_xs()
                                        .text_color(to_hsla(pop_p.muted))
                                        .child(SharedString::from(format!(
                                            "{} /",
                                            m.provider_name
                                        ))),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_xs()
                                        .font_weight(if selected {
                                            gpui_kit::FontWeight::SEMIBOLD
                                        } else {
                                            gpui_kit::FontWeight::MEDIUM
                                        })
                                        .text_color(to_hsla(pop_p.ink))
                                        .truncate()
                                        .child(SharedString::from(m.model_id.clone())),
                                ),
                        )
                        .children(selected.then(|| {
                            div()
                                .flex_shrink_0()
                                .text_color(to_hsla(pop_p.accent))
                                .child(icon_xs(UiIcon::Check))
                        })),
                    );
                }
                div()
                    .w_full()
                    .h(px(scroll_h))
                    .overflow_y_scrollbar()
                    .id("chat-model-pop-scroll")
                    .child(rows)
                    .into_any_element()
            };

            let effort_opts: [(Option<ReasoningEffort>, &str); 6] = [
                (None, pch.composer_popovers_auto_model_default()),
                (
                    Some(ReasoningEffort::Minimal),
                    pch.composer_popovers_minimal(),
                ),
                (Some(ReasoningEffort::Low), pch.composer_popovers_low()),
                (
                    Some(ReasoningEffort::Medium),
                    pch.composer_popovers_medium(),
                ),
                (Some(ReasoningEffort::High), pch.composer_popovers_high()),
                (Some(ReasoningEffort::Max), pch.composer_popovers_max()),
            ];
            let mut effort_row = h_row().w_full().gap(px(2.0)).flex_wrap();
            for (val, text) in effort_opts {
                let selected = val == effort;
                let entity = chat_ref.clone();
                effort_row = effort_row.child(
                    btn_ghost(SharedString::from(format!("effort-opt-{val:?}")), text)
                        .when(selected, |b| {
                            b.bg(to_hsla(pop_p.accent_soft))
                                .text_color(to_hsla(pop_p.accent_ink))
                        })
                        .on_click(move |_, _, cx| {
                            entity.update(cx, |this, cx| this.set_reasoning_effort(val, cx));
                        }),
                );
            }
            let ent_web = chat_ref.clone();
            let footer = v_col()
                .w_full()
                .gap(px(6.0))
                .pt(px(6.0))
                .px(px(6.0))
                .border_t_1()
                .border_color(to_hsla(pop_p.line.composite_over(pop_p.surface)))
                .child(effort_row)
                .children(missing_reasoning_quirk.then(|| {
                    div()
                        .text_size(px(11.0))
                        .text_color(to_hsla(pop_p.muted))
                        .child(pch.composer_popovers_custom_provider_has_no_reasoning())
                }))
                .child(
                    h_row()
                        .w_full()
                        .justify_between()
                        .child(
                            div()
                                .text_xs()
                                .text_color(to_hsla(pop_p.ink_2))
                                .child(pch.composer_web()),
                        )
                        .child(
                            pill_btn(
                                "chat-web-toggle",
                                pch.composer_web(),
                                Some(UiIcon::Globe),
                                web_on,
                            )
                            .on_click(move |_, _, cx| {
                                ent_web.update(cx, |this, cx| this.toggle_web_enabled(cx));
                            }),
                        ),
                );

            v_col()
                .w(px(348.0))
                .gap(px(2.0))
                .child(header)
                .child(body)
                .child(footer)
        })
}
