//! Native anchored popovers for the Chat composer:
//! unified Execution Mode (`Ask / Auto read-only / Plan / Full access`), and
//! unified Model · Reasoning Effort · Web Search selector.

use gpui_kit::{Context, IntoElement, ParentElement as _, SharedString, Styled as _, div, px};
use spanbay_desktop::core::model::agent::ReasoningEffort;
use spanbay_desktop::core::model::agent::board::BoardMode;
use spanbay_desktop::core::model::settings::ToolApproval;
use spanbay_desktop::state::SettingsSection;

use crate::ui::{
    Anchor, ModelPickerChoice, ModelPickerConfig, ModelPickerItem, UiIcon, btn_ghost, h_row,
    icon_xs, menu_option, model_picker_popover_with_footer, palette, pill_btn, popover,
    section_heading, segmented_toggle, to_hsla, toggle_switch, v_col,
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
                    menu_option(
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
                    .h_auto()
                    .py(px(6.0))
                    .justify_between()
                    .gap(px(8.0))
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
                            .flex_shrink_0()
                            .text_color(to_hsla(pop_p.accent_ink))
                            .child(icon_xs(UiIcon::Check))
                    })),
                );
            }
            let ent_plan = chat_ref.clone();
            let pop_plan = pop_cx.entity().clone();
            box_el = box_el.child(
                menu_option("chat-plan-toggle", plan_on, pop_cx, move |_, window, cx| {
                    ent_plan.update(cx, |this, cx| this.toggle_plan_mode(cx));
                    pop_plan.update(cx, |st, cx| st.dismiss(window, cx));
                })
                .h_auto()
                .py(px(6.0))
                .justify_between()
                .gap(px(8.0))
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
                        .flex_shrink_0()
                        .text_color(to_hsla(pop_p.accent_ink))
                        .child(icon_xs(UiIcon::Check))
                })),
            );
            let ent_link = chat_ref.clone();
            let pop_link = pop_cx.entity().clone();
            box_el.child(
                v_col()
                    .gap(px(4.0))
                    .pt(px(5.0))
                    .border_t_1()
                    .border_color(to_hsla(pop_p.line.composite_over(pop_p.surface)))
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

/// The composer's board switch (D-394): auto, build a board, or no board for the next turn.
pub fn render_board_mode_popover(view: &ChatView, cx: &mut Context<ChatView>) -> impl IntoElement {
    let ch = crate::ui::tr(cx).chat();
    let mode = view.board_mode;
    let label_of = |m: BoardMode| match m {
        BoardMode::Auto => ch.board_mode_auto(),
        BoardMode::Build => ch.board_mode_build(),
        BoardMode::None => ch.board_mode_none(),
    };
    let label = label_of(mode);
    let options = [BoardMode::Auto, BoardMode::Build, BoardMode::None].map(|m| (m, label_of(m)));
    let tip = ch.board_mode_tip();
    let chat_ref = cx.entity().clone();
    popover("chat-board-mode-popover")
        .anchor(Anchor::BottomLeft)
        .trigger(
            pill_btn(
                "chat-board-mode-trigger",
                label,
                Some(UiIcon::Activity),
                mode == BoardMode::Build,
            )
            .tooltip(tip),
        )
        .content(move |_st, _window, pop_cx| {
            let pop_p = palette(pop_cx);
            let mut box_el = v_col().w(px(260.0)).gap(px(4.0)).child(
                div()
                    .px(px(6.0))
                    .pb(px(2.0))
                    .text_xs()
                    .text_color(to_hsla(pop_p.muted))
                    .child(tip),
            );
            for (opt, title) in options {
                let entity = chat_ref.clone();
                let pop_handle = pop_cx.entity().clone();
                box_el = box_el.child(
                    menu_option(
                        SharedString::from(format!("board-mode-{opt:?}")),
                        opt == mode,
                        pop_cx,
                        move |_, window, cx| {
                            entity.update(cx, |this, cx| {
                                this.board_mode = opt;
                                cx.notify();
                            });
                            pop_handle.update(cx, |st, cx| st.dismiss(window, cx));
                        },
                    )
                    .justify_between()
                    .child(div().text_xs().text_color(to_hsla(pop_p.ink)).child(title))
                    .children((opt == mode).then(|| {
                        div()
                            .text_color(to_hsla(pop_p.accent_ink))
                            .child(icon_xs(UiIcon::Check))
                    })),
                );
            }
            box_el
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
    let chat_for_items = cx.entity().clone();
    let active_id = view
        .session
        .as_ref()
        .and_then(|s| match s.target.as_ref()? {
            spanbay_desktop::core::model::agent::AgentTarget::Pinned {
                provider_id, model, ..
            } => Some(format!("{provider_id}/{model}")),
            spanbay_desktop::core::model::agent::AgentTarget::Named { name } => Some(name.clone()),
        });
    let effort = view.session.as_ref().and_then(|s| s.reasoning_effort);
    let web_on = view.session.as_ref().is_some_and(|s| s.web_enabled);
    let missing_reasoning_quirk = view.active_provider_missing_reasoning_quirk();
    let chat_ref = cx.entity().clone();
    let effort_lbl = effort_trigger_label(effort, cx);
    let mut trigger_text = format!("{model_label} · {effort_lbl}");
    if web_on {
        trigger_text.push_str(" · ");
        trigger_text.push_str(crate::ui::tr(cx).chat().composer_web());
    }
    let ch = crate::ui::tr(cx).chat();
    let mut cfg = ModelPickerConfig::new_lazy("chat-model-popover", move |cx| {
        chat_for_items
            .read(cx)
            .available_models
            .iter()
            .filter(|m| m.enabled)
            .map(|m| ModelPickerItem {
                id: format!("{}/{}", m.provider_id, m.model_id),
                provider_id: m.provider_id.clone(),
                provider_name: m.provider_name.clone(),
                model_id: m.model_id.clone(),
                context_tokens: m.context_tokens,
                reasoning: m.reasoning,
                tools: m.tools,
                vision: m.vision,
            })
            .collect()
    });
    cfg.anchor = Anchor::BottomRight;
    cfg.width_px = 380.0;
    cfg.max_list_height_px = 256.0;
    cfg.heading = Some(SharedString::from(ch.composer_popovers_select_model()));
    cfg.empty_message = Some(SharedString::from(
        ch.composer_popovers_no_matching_models_add_one(),
    ));
    cfg.active_id = active_id;

    let trigger = pill_btn(
        "chat-model-trigger",
        SharedString::from(trigger_text),
        Some(if highlight_missing {
            UiIcon::Warning
        } else {
            UiIcon::Sparkles
        }),
        highlight_missing,
    )
    .max_w(px(340.0));

    let chat_pick = chat_ref.clone();
    model_picker_popover_with_footer(
        cfg,
        trigger,
        &view.model_picker,
        move |choice, _window, cx| {
            if let ModelPickerChoice::Model(item) = choice {
                let target = spanbay_desktop::core::model::agent::AgentTarget::Pinned {
                    provider_id: item.provider_id,
                    key_id: None,
                    model: item.model_id,
                };
                chat_pick.update(cx, |this, cx| this.select_model(target, cx));
            }
        },
        move |_window, pop_cx| {
            let pop_p = palette(pop_cx);
            let pch = crate::ui::tr(pop_cx).chat();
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
            let effort_active = effort_opts
                .iter()
                .position(|(val, _)| *val == effort)
                .unwrap_or(0);
            let effort_labels: Vec<&str> = effort_opts.iter().map(|(_, text)| *text).collect();
            let ent_eff = chat_ref.clone();
            let effort_row = segmented_toggle(
                "effort-opt",
                &effort_labels,
                effort_active,
                move |idx, _, cx| {
                    let val = effort_opts.get(idx).map(|(v, _)| *v).unwrap_or(None);
                    ent_eff.update(cx, |this, cx| this.set_reasoning_effort(val, cx));
                },
                pop_cx,
            );
            let ent_web = chat_ref.clone();
            v_col()
                .w_full()
                .gap(px(8.0))
                .pt(px(8.0))
                .pb(px(4.0))
                .px(px(6.0))
                .border_t_1()
                .border_color(to_hsla(pop_p.line.composite_over(pop_p.overlay)))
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
                            h_row()
                                .gap(px(6.0))
                                .child(
                                    div()
                                        .text_color(to_hsla(pop_p.muted))
                                        .child(icon_xs(UiIcon::Globe)),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(to_hsla(pop_p.ink_2))
                                        .child(pch.composer_web()),
                                ),
                        )
                        .child(toggle_switch("chat-web-toggle", web_on).on_click(
                            move |_, _, cx| {
                                ent_web.update(cx, |this, cx| this.toggle_web_enabled(cx));
                            },
                        )),
                )
                .into_any_element()
        },
        cx,
    )
}
