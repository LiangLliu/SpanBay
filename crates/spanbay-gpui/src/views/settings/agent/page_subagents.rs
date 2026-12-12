//! Settings › 智能体 › 子智能体与角色 (`SettingsSection::Subagents`, prototype `ai/subagents`):
//! sub-agent and board concurrency, the model-role registry (base roles with fallback chains,
//! purpose roles that follow a base role) and the board node function templates.

use gpui_kit::{Context, IntoElement, ParentElement as _, SharedString, Styled as _, div, px};
use spanbay_desktop::core::app::{AgentRoleStatus, RoleWarning};
use spanbay_desktop::core::model::agent::{
    AgentModelRole, NODE_FUNCTIONS, NodeFunction, ToolSubset,
};
use spanbay_desktop::core::model::settings::Language;
use spanbay_desktop::i18n::Tr;

use crate::ui::{
    Tone, UiIcon, alert_banner, btn_ghost, btn_secondary, h_row, icon_xs, inline_tag, is_compact,
    palette, settings_sub_well, to_hsla, v_col,
};

use super::AgentSettingsView;
use super::widgets::{
    model_picker_popover, num_box, render_fallback_chain, render_load_state_card, section_card,
    set_row, set_row_err,
};

/// A role's title and one-line purpose.
fn role_text(role: AgentModelRole, lang: Language) -> (&'static str, &'static str) {
    let s = Tr(lang).settings();
    match role {
        AgentModelRole::Fast => (s.agent_roles_fast(), s.agent_roles_fast_d()),
        AgentModelRole::Deep => (s.agent_roles_deep(), s.agent_roles_deep_d()),
        AgentModelRole::Vision => (s.agent_roles_vision(), s.agent_roles_vision_d()),
        AgentModelRole::Task => (s.agent_roles_task(), s.agent_roles_task_d()),
        AgentModelRole::Image => (s.agent_roles_image(), s.agent_roles_image_d()),
        AgentModelRole::Pdf => (s.agent_roles_pdf(), s.agent_roles_pdf_d()),
        AgentModelRole::Small => (s.agent_roles_small(), s.agent_roles_small_d()),
    }
}

/// A node function's title and one-line purpose.
fn function_text(function: NodeFunction, lang: Language) -> (&'static str, &'static str) {
    let s = Tr(lang).settings();
    match function {
        NodeFunction::Planner => (s.sub_fn_planner(), s.sub_fn_planner_d()),
        NodeFunction::Researcher => (s.sub_fn_researcher(), s.sub_fn_researcher_d()),
        NodeFunction::Implementer => (s.sub_fn_implementer(), s.sub_fn_implementer_d()),
        NodeFunction::Reviewer => (s.sub_fn_reviewer(), s.sub_fn_reviewer_d()),
        NodeFunction::Tester => (s.sub_fn_tester(), s.sub_fn_tester_d()),
        NodeFunction::Docs => (s.sub_fn_docs(), s.sub_fn_docs_d()),
    }
}

/// One role row: title, purpose, model picker, availability, warnings and (base roles) the
/// fallback chain.
fn role_row(
    view: &AgentSettingsView,
    role: AgentModelRole,
    status: Option<&AgentRoleStatus>,
    lang: Language,
    cx: &mut Context<AgentSettingsView>,
) -> gpui_kit::Div {
    let p = palette(cx);
    let s_tr = Tr(lang).settings();
    let (title_text, desc_text) = role_text(role, lang);
    let active_ref = status.and_then(|s| s.model.clone());
    let trigger_label = status
        .and_then(|s| s.model_label.clone())
        .or_else(|| {
            let st = status?;
            let base = role_text(AgentModelRole::from(st.follows?), lang).0;
            Some(s_tr.agent_roles_follows(base, st.follows_label.as_deref().unwrap_or("")))
        })
        .unwrap_or_else(|| s_tr.page_subagents_follows_chat_model_2().to_owned());

    let ent_loader = cx.entity().clone();
    let ent = cx.entity().clone();
    let picker = model_picker_popover(
        format!("role-pop-{}", role.as_str()),
        format!("role-btn-{}", role.as_str()),
        trigger_label,
        active_ref.clone(),
        Some(SharedString::from(
            s_tr.page_subagents_not_set_use_chat_model(),
        )),
        move |app| {
            ent_loader
                .read(app)
                .model_choices
                .iter()
                .map(super::widgets::ModelChoice::to_picker_item)
                .collect()
        },
        &view.model_picker,
        move |picked, cx| {
            let next_ref = picked.map(|c| c.id);
            ent.update(cx, |this, cx| this.set_role_model(role, next_ref, cx));
        },
        cx,
    );

    let suggestion = status.and_then(|s| {
        if s.model.is_none() {
            s.suggestion_label
                .as_ref()
                .map(|lbl| inline_tag(s_tr.page_subagents_suggested(lbl), Tone::Accent, cx))
        } else {
            None
        }
    });
    let purpose_tag = role
        .as_base()
        .is_none()
        .then(|| inline_tag(s_tr.agent_roles_purpose_tag(), Tone::Neutral, cx));
    let pad_y = if is_compact(cx) { 9.0 } else { 12.5 };
    let mut row = v_col()
        .w_full()
        .py(px(pad_y))
        .gap(px(10.0))
        .border_b_1()
        .border_color(to_hsla(p.line.composite_over(p.surface)))
        .child(
            h_row()
                .justify_between()
                .gap(px(20.0))
                .child(
                    v_col()
                        .flex_1()
                        .min_w_0()
                        .gap(px(2.5))
                        .child(
                            h_row()
                                .gap(px(6.0))
                                .child(
                                    div()
                                        .text_size(px(13.5))
                                        .font_weight(gpui_kit::FontWeight::MEDIUM)
                                        .text_color(to_hsla(p.ink))
                                        .child(title_text),
                                )
                                .children(purpose_tag)
                                .children(suggestion),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(to_hsla(p.muted))
                                .child(desc_text),
                        ),
                )
                .child(div().flex_shrink_0().child(picker)),
        );

    if let Some(st) = status {
        if let Some(unavail) = &st.unavailable {
            row = row.child(alert_banner(Tone::Danger, unavail.clone(), None, cx));
        }
        if !st.warnings.is_empty() {
            let mut warn_row = h_row().gap(px(6.0)).flex_wrap();
            for w in &st.warnings {
                let w_lbl = match w {
                    RoleWarning::VisionUntested => s_tr.agent_roles_warn_vision_untested(),
                    RoleWarning::PdfUntested => s_tr.agent_roles_warn_pdf_untested(),
                    RoleWarning::ToolsUntested => s_tr.agent_roles_warn_tools_untested(),
                    RoleWarning::NoPrice => s_tr.agent_roles_warn_no_price(),
                    RoleWarning::NoTools => s_tr.agent_roles_warn_no_tools(),
                };
                warn_row = warn_row.child(inline_tag(w_lbl, Tone::Warning, cx));
            }
            row = row.child(warn_row);
        }
    }

    // Only a base role owns a fallback chain; a purpose role uses its base role's.
    if let Some(base) = role.as_base() {
        let providers = view
            .config
            .as_ref()
            .map(|c| c.providers.as_slice())
            .unwrap_or(&[]);
        let fb_chain = view.settings.ai.agent.fallbacks.for_role(Some(base));
        if active_ref.is_some() || !fb_chain.is_empty() {
            row = row.child(
                settings_sub_well(cx).py(px(8.0)).px(px(12.0)).child(
                    h_row()
                        .w_full()
                        .justify_between()
                        .gap(px(10.0))
                        .child(
                            div()
                                .text_xs()
                                .text_color(to_hsla(p.muted))
                                .child(s_tr.page_subagents_fallbacks()),
                        )
                        .child(render_fallback_chain(
                            view,
                            base.as_str(),
                            fb_chain,
                            providers,
                            cx,
                        )),
                ),
            );
        }
    }
    row
}

pub(super) fn render_subagents(
    view: &AgentSettingsView,
    lang: Language,
    cx: &mut Context<AgentSettingsView>,
) -> gpui_kit::Div {
    let p = palette(cx);
    let s_tr = Tr(lang).settings();

    // ── Section 1: Concurrency & built-in subagent kinds ─────────────────────
    let reset_btn = btn_ghost(
        "agent-sub-reset",
        crate::ui::tr(cx).settings().page_defaults_reset(),
    )
    .icon(icon_xs(UiIcon::RotateCcw))
    .on_click(cx.listener(|this, _, window, cx| {
        this.reset_ai_keys(
            &["agent.max_subagents", "agent.board_concurrency"],
            window,
            cx,
        );
    }))
    .into_any_element();

    let fast_label = view
        .roles
        .iter()
        .find(|r| r.role == AgentModelRole::Fast)
        .and_then(|r| r.model_label.clone());
    let local_only = || Some(SharedString::from(s_tr.page_defaults_local_only()));

    let sec_kinds = section_card(
        s_tr.page_subagents_concurrency_built_in_kinds(),
        Some(reset_btn),
        v_col()
            .w_full()
            .child(set_row_err(
                s_tr.page_subagents_max_sub_agents_per_run(),
                local_only(),
                Some(SharedString::from(
                    s_tr.page_subagents_concurrent_sub_agents_one_run(),
                )),
                num_box(
                    &view.max_subagents_input,
                    Some(s_tr.agent_unit_agents()),
                    84.0,
                    cx,
                ),
                view.field_errors.get("max_subagents").map(String::as_str),
                cx,
            ))
            .child(set_row_err(
                s_tr.page_subagents_board_concurrency(),
                local_only(),
                Some(SharedString::from(
                    s_tr.page_subagents_board_concurrency_d(),
                )),
                num_box(
                    &view.board_concurrency_input,
                    Some(s_tr.agent_unit_agents()),
                    84.0,
                    cx,
                ),
                view.field_errors
                    .get("board_concurrency")
                    .map(String::as_str),
                cx,
            ))
            .child(set_row(
                s_tr.page_subagents_explore_read_only(),
                Some(SharedString::from(s_tr.perm_order_builtin())),
                Some(SharedString::from(s_tr.sub_kind_explore_d())),
                inline_tag(
                    fast_label
                        .unwrap_or_else(|| s_tr.page_subagents_follows_chat_model().to_owned()),
                    Tone::Neutral,
                    cx,
                ),
                cx,
            ))
            .child(set_row(
                s_tr.page_subagents_general(),
                Some(SharedString::from(s_tr.perm_order_builtin())),
                Some(SharedString::from(s_tr.sub_kind_general_d())),
                inline_tag(s_tr.page_subagents_chat_model_or_role(), Tone::Neutral, cx),
                cx,
            )),
        cx,
    );

    // ── Section 2: Model roles: base roles with fallbacks, then purpose roles ──
    let suggest_btn = btn_secondary("agent-roles-suggest", s_tr.agent_roles_suggest().to_owned())
        .icon(icon_xs(UiIcon::Sparkles))
        .on_click(cx.listener(|this, _, _, cx| this.apply_role_suggestions(cx)));
    let reset_roles_btn = btn_ghost(
        "agent-roles-reset",
        crate::ui::tr(cx).settings().page_defaults_reset(),
    )
    .icon(icon_xs(UiIcon::RotateCcw))
    .on_click(cx.listener(|this, _, window, cx| {
        this.reset_ai_keys(
            &[
                "agent.role_models",
                "agent.fallbacks.fast",
                "agent.fallbacks.deep",
                "agent.fallbacks.vision",
            ],
            window,
            cx,
        );
    }));
    let roles_actions = h_row()
        .gap(px(6.0))
        .child(suggest_btn)
        .child(reset_roles_btn)
        .into_any_element();

    let mut roles_rows = v_col().w_full();
    for role in AgentModelRole::ALL {
        if role == AgentModelRole::Task {
            roles_rows = roles_rows.child(
                div()
                    .pt(px(12.0))
                    .text_xs()
                    .text_color(to_hsla(p.muted))
                    .child(s_tr.agent_roles_purpose_hint()),
            );
        }
        let status = view.roles.iter().find(|r| r.role == role);
        roles_rows = roles_rows.child(role_row(view, role, status, lang, cx));
    }

    let sec_roles = if view.config.is_none() && (view.loading_block || view.load_error().is_some())
    {
        render_load_state_card(
            s_tr.sec_subagents_roles().to_owned(),
            Some(roles_actions),
            view.load_error(),
            cx.listener(|this, _, _, cx| this.reload_all(cx)),
            cx,
        )
    } else {
        section_card(
            s_tr.sec_subagents_roles().to_owned(),
            Some(roles_actions),
            roles_rows,
            cx,
        )
    };

    // ── Section 3: Board node functions (read-only templates) ─────────────────
    let mut fn_rows = v_col().w_full();
    for template in NODE_FUNCTIONS {
        let (title, desc) = function_text(template.function, lang);
        let tools = match template.tools {
            ToolSubset::ReadOnly => s_tr.sub_tools_read_only(),
            ToolSubset::All => s_tr.sub_tools_all(),
            ToolSubset::NoFileWrites => s_tr.sub_tools_no_file_writes(),
            ToolSubset::FileReadWrite => s_tr.sub_tools_file_read_write(),
        };
        let role = role_text(template.default_role, lang).0;
        fn_rows = fn_rows.child(set_row(
            title,
            Some(SharedString::from(s_tr.perm_order_builtin())),
            Some(SharedString::from(desc)),
            inline_tag(format!("{role} · {tools}"), Tone::Neutral, cx),
            cx,
        ));
    }
    fn_rows = fn_rows.child(
        div()
            .pt(px(8.0))
            .text_xs()
            .text_color(to_hsla(p.muted))
            .child(s_tr.sub_fn_note()),
    );
    let sec_functions = section_card(s_tr.sec_subagents_functions(), None, fn_rows, cx);

    v_col()
        .w_full()
        .gap(px(20.0))
        .child(sec_kinds)
        .child(sec_roles)
        .child(sec_functions)
}
