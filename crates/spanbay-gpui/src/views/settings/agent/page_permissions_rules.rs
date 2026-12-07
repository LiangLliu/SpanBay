//! Remembered permission rules list for Settings › Permissions.

use gpui_kit::{Context, ParentElement as _, SharedString, Styled as _, div, px};
use spanbay_desktop::core::agent::permissions::PermissionAction;
use spanbay_desktop::core::app::{RuleInactive, current_time_ms};
use spanbay_desktop::core::model::settings::Language;

use crate::ui::{
    PaginationBar, Tone, btn_danger, h_row, inline_tag, mono_font_family, page_slice,
    pagination_bar, palette, to_hsla, v_col,
};

use super::AgentSettingsView;
use super::widgets::{
    confirm_strip, render_load_state_card, section_card_flush, section_card_padded,
};
use spanbay_desktop::state::models_settings::format_ago;

pub(super) fn render_remembered_rules(
    view: &AgentSettingsView,
    lang: Language,
    cx: &mut Context<AgentSettingsView>,
) -> gpui_kit::Div {
    let p = palette(cx);
    let now_ms = current_time_ms();
    let title = crate::ui::Tr(lang)
        .settings()
        .sec_permissions_rules()
        .to_owned();
    let desc = div()
        .px(px(4.0))
        .text_xs()
        .text_color(to_hsla(p.muted))
        .child(
            crate::ui::Tr(lang)
                .settings()
                .sec_permissions_rules_d()
                .to_owned(),
        );

    if view.config.is_none() && (view.loading_block || view.load_error().is_some()) {
        return v_col()
            .w_full()
            .gap(px(7.0))
            .child(render_load_state_card(
                title,
                None,
                view.load_error(),
                cx.listener(|this, _, _, cx| this.reload_all(cx)),
                cx,
            ))
            .child(desc);
    }

    if view.permission_rules.is_empty() {
        return v_col()
            .w_full()
            .gap(px(7.0))
            .child(section_card_padded(
                title,
                None,
                div()
                    .text_xs()
                    .text_color(to_hsla(p.muted))
                    .child(crate::ui::Tr(lang).settings().tools_rules_none().to_owned()),
                cx,
            ))
            .child(desc);
    }

    const RULES_PAGE_SIZE: usize = 20;
    let mono = mono_font_family(cx);
    let mut list = v_col();
    let total = view.permission_rules.len();
    let (page_rules, clamped_page, _) =
        page_slice(&view.permission_rules, view.rules_page, RULES_PAGE_SIZE);
    for (idx, rv) in page_rules.iter().enumerate() {
        let r = &rv.rule;
        let rid = r.id.clone();
        let confirming = view.perm_rule_confirm_delete_id.as_deref() == Some(rid.as_str());
        let summary = match &r.arg_pattern {
            Some(arg) => format!("{}  {}", r.tool_pattern, arg),
            None => r.tool_pattern.clone(),
        };
        let scope = r.workspace_dir.clone().unwrap_or_else(|| {
            crate::ui::Tr(lang)
                .settings()
                .tools_rules_any_folder()
                .to_owned()
        });
        let when = format_ago(r.created_at_ms, now_ms, lang);
        let action_tone = match r.action {
            PermissionAction::Allow => Tone::Success,
            PermissionAction::Ask => Tone::Warning,
            PermissionAction::Block => Tone::Danger,
        };
        let action_lbl = match r.action {
            PermissionAction::Allow => crate::ui::Tr(lang).settings().tools_value_allow(),
            PermissionAction::Ask => crate::ui::Tr(lang).settings().tools_value_ask(),
            PermissionAction::Block => crate::ui::Tr(lang).settings().tools_value_block(),
        };

        let row = h_row()
            .justify_between()
            .gap(px(12.0))
            .px(px(12.0))
            .py(px(10.0))
            .child(
                v_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(3.0))
                    .child(
                        h_row()
                            .gap(px(6.0))
                            .flex_wrap()
                            .child(inline_tag(action_lbl.to_owned(), action_tone, cx))
                            .child(
                                div()
                                    .font_family(mono.clone())
                                    .text_xs()
                                    .font_weight(gpui_kit::FontWeight::MEDIUM)
                                    .text_color(to_hsla(p.ink))
                                    .child(SharedString::from(summary)),
                            )
                            .children(r.session_id.as_ref().map(|_| {
                                let s = crate::ui::Tr(lang).settings();
                                let lbl = match rv
                                    .session_title
                                    .as_deref()
                                    .map(str::trim)
                                    .filter(|t| !t.is_empty())
                                {
                                    Some(title) => s.tools_rules_chat(title),
                                    None => s.tools_rules_chat_unnamed().to_owned(),
                                };
                                inline_tag(lbl, Tone::Accent, cx)
                            }))
                            .children((!rv.folder_exists).then(|| {
                                inline_tag(
                                    crate::ui::Tr(lang)
                                        .settings()
                                        .tools_rules_no_folder()
                                        .to_owned(),
                                    Tone::Warning,
                                    cx,
                                )
                            }))
                            .children(rv.inactive.map(|why| {
                                let s = crate::ui::Tr(lang).settings();
                                let label = match why {
                                    RuleInactive::SafetyRule => s.tools_rules_inactive_safety(),
                                    RuleInactive::ChainedCommands => {
                                        s.tools_rules_inactive_chained()
                                    }
                                };
                                inline_tag(label, Tone::Warning, cx)
                            })),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(to_hsla(p.faint))
                            .child(SharedString::from(format!("{scope} · {when}"))),
                    ),
            )
            .child({
                let rid_ask = rid.clone();
                btn_danger(
                    SharedString::from(format!("perm-rule-del-{idx}")),
                    crate::ui::Tr(lang)
                        .settings()
                        .tools_rules_remove()
                        .to_owned(),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.perm_rule_confirm_delete_id = Some(rid_ask.clone());
                    cx.notify();
                }))
            });
        let mut item_wrap = v_col().child(row);
        if confirming {
            let rid_go = rid.clone();
            item_wrap = item_wrap.child(confirm_strip(
                format!("perm-rule-del-{idx}"),
                true,
                crate::ui::Tr(lang)
                    .settings()
                    .tools_rules_remove_title()
                    .to_owned(),
                crate::ui::Tr(lang)
                    .settings()
                    .tools_rules_remove_body()
                    .to_owned(),
                crate::ui::Tr(lang)
                    .settings()
                    .tools_rules_remove()
                    .to_owned(),
                cx.listener(|this, _, _, cx| {
                    this.perm_rule_confirm_delete_id = None;
                    cx.notify();
                }),
                cx.listener(move |this, _, _, cx| {
                    this.delete_permission_rule(rid_go.clone(), cx);
                }),
                cx,
            ));
        }
        if idx + 1 < page_rules.len() {
            item_wrap = item_wrap
                .border_b_1()
                .border_color(to_hsla(p.line.composite_over(p.surface)));
        }
        list = list.child(item_wrap);
    }
    if total > RULES_PAGE_SIZE {
        list = list.child(
            div()
                .px(px(12.0))
                .py(px(8.0))
                .bg(to_hsla(p.pane))
                .border_t_1()
                .border_color(to_hsla(p.line.composite_over(p.pane)))
                .child(pagination_bar(
                    PaginationBar {
                        id_prefix: "perm-rules-pg",
                        page: clamped_page,
                        page_size: RULES_PAGE_SIZE,
                        total,
                        page_sizes: &[],
                        loading: false,
                        compact: false,
                    },
                    |this: &mut AgentSettingsView, next_page, cx| {
                        this.rules_page = next_page;
                        cx.notify();
                    },
                    None::<fn(&mut AgentSettingsView, usize, &mut Context<AgentSettingsView>)>,
                    cx,
                )),
        );
    }

    v_col()
        .w_full()
        .gap(px(7.0))
        .child(section_card_flush(title, None, list, cx))
        .child(desc)
}
