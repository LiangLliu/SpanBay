//! Gateway Fallback Rules tab matching `docs/design/prototype/js/data-subtabs.js`:
//! single unified table card (`Primary Model | Ordered Fallback Chain | Status | Today | Actions`),
//! inline rule editor, and read-only route preview panel.

use gpui_kit::{Context, ParentElement as _, SharedString, Styled as _, div, px};
use spanbay_desktop::core::llm::records::ModelRef;
use spanbay_desktop::state::SettingsSection;

use crate::ui::{
    Anchor, ModelPickerChoice, ModelPickerConfig, ModelPickerItem, Tone, UiIcon, badge, btn_ghost,
    btn_icon, btn_primary, btn_secondary, card, h_row, icon_xs, model_picker_popover, palette,
    section_heading, select_pill, table_header, to_hsla, v_col,
};
use crate::views::providers::format::format_rule_status;

use super::{GatewayHandoff, GatewayView};

pub fn render_rules_tab(view: &GatewayView, cx: &mut Context<GatewayView>) -> gpui_kit::Div {
    let p = palette(cx);
    let pr = crate::ui::tr(cx).providers();
    let cm = crate::ui::tr(cx).common();

    let ent_add_items = cx.entity().clone();
    let mut add_cfg = ModelPickerConfig::new_lazy("gw-rule-add-pop", move |cx| {
        let this = ent_add_items.read(cx);
        let mut add_items: Vec<ModelPickerItem> = Vec::new();
        for m in &this.models {
            let already = this.gateway_rules.iter().any(|r| {
                r.primary.provider_id == m.model.provider_id && r.primary.model == m.model.model_id
            });
            if !already {
                let pname = this.provider_name(&m.model.provider_id);
                add_items.push(ModelPickerItem::from_provider_model_view(&pname, m));
            }
        }
        add_items
    });
    add_cfg.anchor = Anchor::TopRight;
    add_cfg.empty_message = Some(SharedString::from(
        pr.prov_gateway_rules_no_models_available_without_a(),
    ));
    let ent = cx.entity().clone();
    let add_btn = model_picker_popover(
        add_cfg,
        btn_primary("gw-rule-add-trig", pr.prov_gateway_rules_add_rule()),
        &view.model_picker,
        move |choice, _window, cx| {
            if let ModelPickerChoice::Model(item) = choice {
                ent.update(cx, |this, cx| {
                    this.start_edit_rule(
                        ModelRef {
                            provider_id: item.provider_id,
                            model: item.model_id,
                        },
                        Vec::new(),
                        cx,
                    );
                });
            }
        },
        cx,
    );

    let mut table_card = v_col().gap(px(6.0)).child(
        h_row()
            .justify_between()
            .gap(px(10.0))
            .pb(px(4.0))
            .flex_wrap()
            .child(section_heading(
                pr.prov_gateway_rules_gateway_fallback_rules_locked_after(),
                cx,
            ))
            .child(
                h_row()
                    .gap(px(6.0))
                    .child(
                        btn_ghost(
                            "gw-open-routing-settings",
                            pr.prov_gateway_routing_settings_link(),
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.pending_handoff
                                .set(Some(GatewayHandoff::OpenSettings(SettingsSection::Routing)));
                            cx.notify();
                        })),
                    )
                    .child(add_btn),
            ),
    );

    if view.gateway_rules.is_empty() {
        table_card = table_card.child(
            div()
                .py(px(16.0))
                .text_xs()
                .text_color(to_hsla(p.muted))
                .child(pr.prov_gateway_rules_no_fallback_rules_configured_click()),
        );
    } else {
        table_card = table_card.child(table_header(
            &[
                (pr.prov_gateway_rules_col_primary(), Some(195.0)),
                (pr.prov_gateway_rules_col_chain(), None),
                (pr.prov_gateway_rules_col_status(), Some(96.0)),
                (pr.prov_gateway_rules_col_hits(), Some(64.0)),
                (pr.prov_gateway_rules_col_actions(), Some(168.0)),
            ],
            cx,
        ));
        for (idx, rule) in view.gateway_rules.iter().enumerate() {
            let (st_lbl, st_tone) = format_rule_status(rule.status, crate::ui::active_language(cx));
            let primary_disp = format!(
                "{}/{}",
                view.provider_name(&rule.primary.provider_id),
                rule.primary.model
            );
            let mut chain_row = h_row().flex_wrap().gap(px(4.0));
            for (fi, fb) in rule.fallbacks.iter().enumerate() {
                if fi > 0 {
                    chain_row =
                        chain_row.child(div().text_xs().text_color(to_hsla(p.faint)).child("→"));
                }
                let fb_tone = rule.fallback_status.get(fi).map_or(Tone::Neutral, |s| {
                    format_rule_status(*s, crate::ui::active_language(cx)).1
                });
                chain_row = chain_row.child(badge(
                    format!("{}/{}", view.provider_name(&fb.provider_id), fb.model),
                    fb_tone,
                    cx,
                ));
            }
            let primary_for_prev = rule.primary.id_form();
            let primary_for_edit = rule.primary.clone();
            let fallbacks_for_edit = rule.fallbacks.clone();
            let primary_for_del = rule.primary.clone();
            let hits = view.today_hits_for_rule(rule);

            table_card = table_card.child(
                h_row()
                    .w_full()
                    .gap(px(8.0))
                    .px(px(10.0))
                    .py(px(8.0))
                    .border_b_1()
                    .border_color(to_hsla(p.line.composite_over(p.surface)))
                    .child(
                        h_row()
                            .w(px(195.0))
                            .flex_shrink_0()
                            .gap(px(5.0))
                            .min_w_0()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                    .text_color(to_hsla(p.ink))
                                    .truncate()
                                    .child(SharedString::from(primary_disp)),
                            )
                            .children(
                                rule.orphan.then(|| {
                                    badge(pr.prov_gateway_rules_orphan(), Tone::Danger, cx)
                                }),
                            ),
                    )
                    .child(div().flex_1().min_w_0().child(chain_row))
                    .child(
                        div()
                            .w(px(96.0))
                            .flex_shrink_0()
                            .child(badge(st_lbl, st_tone, cx)),
                    )
                    .child(
                        div()
                            .w(px(64.0))
                            .flex_shrink_0()
                            .text_xs()
                            .text_color(to_hsla(p.ink_2))
                            .child(hits.to_string()),
                    )
                    .child(
                        h_row()
                            .w(px(168.0))
                            .flex_shrink_0()
                            .justify_end()
                            .gap(px(4.0))
                            .child(
                                btn_ghost(
                                    SharedString::from(format!("rule-prev-{idx}")),
                                    pr.prov_gateway_rules_preview(),
                                )
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        this.load_route_preview(primary_for_prev.clone(), None, cx);
                                    },
                                )),
                            )
                            .children((!rule.orphan).then(|| {
                                btn_secondary(
                                    SharedString::from(format!("rule-edit-{idx}")),
                                    pr.gwa_routing_rules_edit(),
                                )
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        this.start_edit_rule(
                                            primary_for_edit.clone(),
                                            fallbacks_for_edit.clone(),
                                            cx,
                                        );
                                    },
                                ))
                            }))
                            .child(
                                btn_icon(
                                    SharedString::from(format!("rule-del-{idx}")),
                                    UiIcon::Trash,
                                )
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        this.delete_gateway_rule(primary_for_del.clone(), cx);
                                    },
                                )),
                            ),
                    ),
            );
        }
    }

    let mut root = v_col()
        .gap(px(14.0))
        .child(card(cx).p(px(14.0)).child(table_card));

    if let Some(editor) = &view.rule_editor {
        root = root.child(render_rule_editor_card(view, editor, cx));
    }
    if let Some(preview) = &view.route_preview {
        root = root.child(render_route_preview_card(preview, cx));
    }

    let _ = cm;
    root
}

fn render_rule_editor_card(
    view: &GatewayView,
    editor: &super::RuleEditorState,
    cx: &mut Context<GatewayView>,
) -> gpui_kit::Div {
    let p = palette(cx);
    let pr = crate::ui::tr(cx).providers();
    let cm = crate::ui::tr(cx).common();
    let primary_disp = format!(
        "{}/{}",
        view.provider_name(&editor.primary.provider_id),
        editor.primary.model
    );
    let mut chain_rows = v_col().gap(px(5.0));
    if editor.chain.is_empty() {
        chain_rows = chain_rows.child(
            div()
                .text_xs()
                .text_color(to_hsla(p.muted))
                .child(pr.prov_gateway_rules_no_fallbacks_yet_pick_up()),
        );
    } else {
        for (i, item) in editor.chain.iter().enumerate() {
            let disp = format!("{}/{}", view.provider_name(&item.provider_id), item.model);
            chain_rows =
                chain_rows.child(
                    h_row()
                        .justify_between()
                        .px(px(9.0))
                        .py(px(5.0))
                        .rounded(px(6.0))
                        .bg(to_hsla(p.surface))
                        .border_1()
                        .border_color(to_hsla(p.line.composite_over(p.surface)))
                        .child(
                            h_row()
                                .gap(px(6.0))
                                .child(badge(format!("#{}", i + 1), Tone::Accent, cx))
                                .child(div().text_xs().text_color(to_hsla(p.ink)).child(disp)),
                        )
                        .child(
                            h_row()
                                .gap(px(3.0))
                                .children((i > 0).then(|| {
                                    btn_icon(("rule-up", i), UiIcon::ChevronUp).on_click(
                                        cx.listener(move |this, _, _, cx| {
                                            if let Some(ed) = &mut this.rule_editor
                                                && i > 0
                                                && i < ed.chain.len()
                                            {
                                                ed.chain.swap(i - 1, i);
                                                cx.notify();
                                            }
                                        }),
                                    )
                                }))
                                .children((i + 1 < editor.chain.len()).then(|| {
                                    btn_icon(("rule-dn", i), UiIcon::ChevronDown).on_click(
                                        cx.listener(move |this, _, _, cx| {
                                            if let Some(ed) = &mut this.rule_editor
                                                && i + 1 < ed.chain.len()
                                            {
                                                ed.chain.swap(i, i + 1);
                                                cx.notify();
                                            }
                                        }),
                                    )
                                }))
                                .child(btn_icon(("rule-rm", i), UiIcon::Close).on_click(
                                    cx.listener(move |this, _, _, cx| {
                                        if let Some(ed) = &mut this.rule_editor
                                            && i < ed.chain.len()
                                        {
                                            ed.chain.remove(i);
                                            cx.notify();
                                        }
                                    }),
                                )),
                        ),
                );
        }
    }

    let has_compatible = editor.candidates.iter().any(|c| {
        c.compatible
            && !editor
                .chain
                .iter()
                .any(|x| x.provider_id == c.provider_id && x.model == c.model)
    });
    let ent_fb_items = cx.entity().clone();
    let ent_pick = cx.entity().clone();
    let can_add = editor.chain.len() < 5 && has_compatible;
    let fb_cfg =
        ModelPickerConfig::new_lazy("gw-fb-cand-pop", move |cx| {
            let this = ent_fb_items.read(cx);
            let Some(ed) = &this.rule_editor else {
                return Vec::new();
            };
            ed.candidates
                .iter()
                .filter(|c| {
                    c.compatible
                        && !ed
                            .chain
                            .iter()
                            .any(|x| x.provider_id == c.provider_id && x.model == c.model)
                })
                .map(|c| {
                    let pname = this.provider_name(&c.provider_id);
                    if let Some(mv) = this.models.iter().find(|m| {
                        m.model.provider_id == c.provider_id && m.model.model_id == c.model
                    }) {
                        ModelPickerItem::from_provider_model_view(&pname, mv)
                    } else {
                        ModelPickerItem::new(&c.provider_id, pname, &c.model)
                    }
                })
                .collect()
        });
    let add_fb_pop = model_picker_popover(
        fb_cfg,
        select_pill(
            "gw-fb-cand-trig",
            pr.prov_gateway_rules_add_fallback(),
            false,
            cx,
        ),
        &view.model_picker,
        move |choice, _window, cx| {
            if let ModelPickerChoice::Model(item) = choice {
                ent_pick.update(cx, |this, cx| {
                    if let Some(ed) = &mut this.rule_editor
                        && ed.chain.len() < 5
                    {
                        ed.chain.push(ModelRef {
                            provider_id: item.provider_id,
                            model: item.model_id,
                        });
                        cx.notify();
                    }
                });
            }
        },
        cx,
    );

    card(cx).p(px(14.0)).bg(to_hsla(p.pane)).child(
        v_col()
            .gap(px(10.0))
            .child(
                h_row()
                    .justify_between()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .text_color(to_hsla(p.ink))
                            .child(SharedString::from(
                                pr.prov_gateway_rules_edit_fallbacks_when_fails(primary_disp),
                            )),
                    )
                    .child(
                        btn_icon("rule-ed-close", UiIcon::Close).on_click(cx.listener(
                            |this, _, _, cx| {
                                this.rule_editor = None;
                                cx.notify();
                            },
                        )),
                    ),
            )
            .child(chain_rows)
            .child(
                h_row()
                    .justify_between()
                    .child(div().children(can_add.then_some(add_fb_pop)))
                    .child(
                        h_row()
                            .gap(px(6.0))
                            .child(
                                btn_ghost("rule-ed-cancel", cm.cancel()).on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.rule_editor = None;
                                        cx.notify();
                                    },
                                )),
                            )
                            .child(
                                btn_primary("rule-ed-save", pr.prov_gateway_rules_save_rule())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.save_rule_editor(cx);
                                    })),
                            ),
                    ),
            ),
    )
}

fn render_route_preview_card(
    preview: &spanbay_desktop::core::app::RoutePreview,
    cx: &mut Context<GatewayView>,
) -> gpui_kit::Div {
    let p = palette(cx);
    let pr = crate::ui::tr(cx).providers();
    let mut items_col = v_col().gap(px(5.0));
    if let Some(err) = &preview.error {
        items_col = items_col.child(badge(err.clone(), Tone::Danger, cx));
    }
    for item in &preview.items {
        let (v_lbl, v_tone) = match item.verdict.as_str() {
            "first" => (pr.prov_gateway_rules_first(), Tone::Success),
            "fallback" => (pr.gwa_preview_fallback(), Tone::Accent),
            _ => (pr.prov_gateway_rules_skip(), Tone::Neutral),
        };
        let key_info = if !item.keys_order.is_empty() {
            pr.prov_gateway_rules_keys(item.keys_order.join(" → "))
        } else if let Some(skip) = &item.skip_reason {
            pr.prov_gateway_rules_skipped(skip)
        } else {
            String::new()
        };
        items_col = items_col.child(
            h_row()
                .justify_between()
                .px(px(9.0))
                .py(px(6.0))
                .rounded(px(6.0))
                .bg(to_hsla(p.pane))
                .child(
                    h_row().gap(px(8.0)).child(badge(v_lbl, v_tone, cx)).child(
                        div()
                            .text_xs()
                            .font_weight(gpui_kit::FontWeight::MEDIUM)
                            .text_color(to_hsla(p.ink))
                            .child(SharedString::from(format!(
                                "{}/{}",
                                item.provider_name, item.model
                            ))),
                    ),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(to_hsla(p.muted))
                        .child(SharedString::from(key_info)),
                ),
        );
    }

    card(cx).p(px(14.0)).child(
        v_col()
            .gap(px(8.0))
            .child(
                h_row()
                    .justify_between()
                    .child(h_row().gap(px(6.0)).child(icon_xs(UiIcon::Branch)).child(
                        section_heading(
                            pr.prov_gateway_rules_route_preview_max_attempts_read(
                                &preview.requested,
                                preview.max_attempts,
                            ),
                            cx,
                        ),
                    ))
                    .child(
                        btn_icon("rule-prev-close", UiIcon::Close).on_click(cx.listener(
                            |this, _, _, cx| {
                                this.route_preview = None;
                                cx.notify();
                            },
                        )),
                    ),
            )
            .child(items_col),
    )
}
