//! Row rendering helpers (inline edit, display row, reference impact badge, local override reset)
//! for `tab_vars.rs`.

use gpui_kit::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, div, px,
};

use spanbay_desktop::core::app::EnvironmentVariableInput;
use spanbay_desktop::i18n::Tr;

use crate::ui::{
    Tone, UiIcon, badge, btn_icon, btn_primary, checkbox, data_row, h_row, palette, text_input,
    text_tooltip, to_hsla,
};

use super::state::{EditableVarRow, EnvModal, EnvironmentsView, VarEditTarget};

pub(super) fn render_var_row(
    view: &EnvironmentsView,
    target: VarEditTarget,
    idx: usize,
    row: &EditableVarRow,
    show_refs: bool,
    supports_local: bool,
    cx: &mut Context<EnvironmentsView>,
) -> gpui_kit::Div {
    let p = palette(cx);
    let ev = Tr(view.lang).environments();
    let common = Tr(view.lang).common();
    let slug = target.slug();

    if view.inline_edit_row == Some((target, idx)) && !row.is_secret {
        let mut erow = data_row(cx)
            .gap(px(6.0))
            .child(div().w(px(26.0)))
            .child(div().w(px(170.0)).child(text_input(&view.inline_key_input)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(text_input(&view.inline_val_input)),
            );
        if supports_local {
            erow = erow.child(
                div()
                    .w(px(150.0))
                    .child(text_input(&view.inline_local_input)),
            );
        } else if show_refs {
            erow = erow.child(div().w(px(110.0)));
        }
        return erow
            .child(
                div()
                    .w(px(110.0))
                    .child(text_input(&view.inline_note_input)),
            )
            .child(
                h_row()
                    .w(px(106.0))
                    .justify_end()
                    .gap(px(4.0))
                    .child(
                        btn_primary(
                            SharedString::from(format!("var-in-ok-{slug}-{idx}")),
                            common.save(),
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.commit_inline_edit(cx))),
                    )
                    .child(
                        btn_icon(
                            SharedString::from(format!("var-in-cancel-{slug}-{idx}")),
                            UiIcon::Close,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.inline_edit_row = None;
                            cx.notify();
                        })),
                    ),
            );
    }

    let val_display = if row.is_secret {
        if let Some(new_v) = &row.value
            && !new_v.is_empty()
        {
            ev.tab_vars_pending_save().to_owned()
        } else if let Some(hint) = &row.secret_hint {
            hint.clone()
        } else if row.has_secret {
            "••••••••".to_owned()
        } else {
            ev.tab_vars_empty_secret().to_owned()
        }
    } else {
        row.value.clone().unwrap_or_default()
    };

    let var_id_copy = row.id.clone();
    let is_sec = row.is_secret;
    let can_copy_sec = row.is_secret && row.has_secret && var_id_copy.is_some();
    let row_key_edit = row.key.clone();
    let row_val_edit = if row.is_secret {
        String::new()
    } else {
        row.value.clone().unwrap_or_default()
    };
    let row_local_edit = row.local_value.clone().unwrap_or_default();
    let row_note_edit = row.note.clone();

    let mut drow = data_row(cx)
        .child(
            div().w(px(26.0)).child(
                checkbox(
                    SharedString::from(format!("var-en-{slug}-{idx}")),
                    row.enabled,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(item) = this.vars_for_mut(target).get_mut(idx) {
                        item.enabled = !item.enabled;
                        this.mark_target_dirty(target);
                        cx.notify();
                    }
                })),
            ),
        )
        .child(
            h_row()
                .w(px(170.0))
                .gap(px(4.0))
                .flex_shrink_0()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_xs()
                        .font_weight(gpui_kit::FontWeight::MEDIUM)
                        .text_color(if row.enabled {
                            to_hsla(p.ink)
                        } else {
                            to_hsla(p.muted)
                        })
                        .truncate()
                        .child(row.key.clone()),
                )
                .children(
                    row.is_secret
                        .then(|| badge(ev.type_secret(), Tone::Warning, cx)),
                ),
        )
        .child({
            let val_div = div()
                .id(SharedString::from(format!("var-val-click-{slug}-{idx}")))
                .flex_1()
                .min_w_0()
                .text_xs()
                .text_color(to_hsla(p.ink_2))
                .truncate()
                .child(val_display);
            if row.is_secret {
                val_div
            } else {
                val_div
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.start_inline_edit(target, idx, window, cx);
                    }))
            }
        });

    if show_refs {
        let usage = view
            .app_globals_dto
            .as_ref()
            .and_then(|dto| dto.references.get(&row.key));
        let ref_el: AnyElement = match usage {
            Some(u) if u.total > 0 => {
                let tip =
                    ev.global_refs_detail(u.providers.len(), u.mcp_servers.len(), u.requests.len());
                div()
                    .id(SharedString::from(format!("var-ref-{idx}")))
                    .w(px(110.0))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .tooltip(text_tooltip(tip))
                    .child(badge(ev.global_refs_summary(u.total), Tone::Accent, cx))
                    .into_any_element()
            }
            _ => div()
                .w(px(110.0))
                .text_size(px(11.0))
                .text_color(to_hsla(p.faint))
                .child(ev.global_refs_none())
                .into_any_element(),
        };
        drow = drow.child(ref_el);
    } else if supports_local {
        let has_local = row.local_value.as_deref().is_some_and(|v| !v.is_empty());
        let local_cell = h_row()
            .w(px(150.0))
            .flex_shrink_0()
            .gap(px(4.0))
            .children(has_local.then(|| badge(ev.vars_local_override_badge(), Tone::Accent, cx)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_xs()
                    .text_color(to_hsla(if has_local { p.ink } else { p.faint }))
                    .truncate()
                    .child(row.local_value.clone().unwrap_or_else(|| "—".to_owned())),
            )
            .children(has_local.then(|| {
                btn_icon(
                    SharedString::from(format!("var-loc-rst-{slug}-{idx}")),
                    UiIcon::RotateCcw,
                )
                .tooltip(ev.vars_local_override_reset())
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(item) = this.vars_for_mut(target).get_mut(idx) {
                        item.local_value = None;
                        this.mark_target_dirty(target);
                        cx.notify();
                    }
                }))
            }));
        drow = drow.child(local_cell);
    }

    drow.child(
        div()
            .w(px(110.0))
            .flex_shrink_0()
            .text_xs()
            .text_color(to_hsla(p.muted))
            .truncate()
            .child(if row.note.is_empty() {
                "—".to_owned()
            } else {
                row.note.clone()
            }),
    )
    .child(
        h_row()
            .w(px(106.0))
            .flex_shrink_0()
            .justify_end()
            .gap(px(2.0))
            .children(can_copy_sec.then(|| {
                let vid = var_id_copy.clone().unwrap_or_default();
                let env_for_copy = view.selected_env_id.clone();
                let prof_for_copy = view.selected_profile_id.clone();
                btn_icon(
                    SharedString::from(format!("var-cpsec-{slug}-{idx}")),
                    UiIcon::Copy,
                )
                .tooltip(ev.tab_vars_copy_secret_to_clipboard())
                .on_click(cx.listener(move |this, _, _, cx| match target {
                    VarEditTarget::WorkspaceEnv => {
                        this.copy_secret_variable(env_for_copy.clone(), vid.clone(), cx);
                    }
                    VarEditTarget::WorkspaceGlobals => {
                        this.copy_secret_variable(None, vid.clone(), cx);
                    }
                    VarEditTarget::GlobalProfile => {
                        this.copy_global_secret_variable(prof_for_copy.clone(), vid.clone(), cx);
                    }
                    VarEditTarget::AppGlobals => {
                        this.copy_global_secret_variable(None, vid.clone(), cx);
                    }
                }))
            }))
            .child(
                btn_icon(
                    SharedString::from(format!("var-ed-{slug}-{idx}")),
                    UiIcon::Pencil,
                )
                .tooltip(ev.tab_vars_edit_variable())
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.edit_var_key.update(cx, |s, cx| {
                        s.set_value(row_key_edit.clone(), window, cx);
                    });
                    this.edit_var_val.update(cx, |s, cx| {
                        s.set_value(row_val_edit.clone(), window, cx);
                    });
                    this.edit_var_local.update(cx, |s, cx| {
                        s.set_value(row_local_edit.clone(), window, cx);
                    });
                    this.edit_var_note.update(cx, |s, cx| {
                        s.set_value(row_note_edit.clone(), window, cx);
                    });
                    this.active_modal = Some(EnvModal::EditVar {
                        target,
                        index: idx,
                        is_secret: is_sec,
                    });
                    cx.notify();
                })),
            )
            .child(
                btn_icon(
                    SharedString::from(format!("var-rm-{slug}-{idx}")),
                    UiIcon::Trash,
                )
                .tooltip(ev.tab_vars_delete_variable())
                .on_click(cx.listener(move |this, _, _, cx| {
                    let list = this.vars_for_mut(target);
                    if idx < list.len() {
                        list.remove(idx);
                        this.mark_target_dirty(target);
                        this.inline_edit_row = None;
                        cx.notify();
                    }
                })),
            ),
    )
}

pub fn row_to_input(row: &EditableVarRow) -> EnvironmentVariableInput {
    EnvironmentVariableInput {
        id: row.id.clone(),
        key: row.key.clone(),
        value: if row.is_secret {
            row.value.clone().filter(|v| !v.is_empty())
        } else {
            Some(row.value.clone().unwrap_or_default())
        },
        local_value: if row.is_secret {
            None
        } else {
            row.local_value.clone().filter(|v| !v.is_empty())
        },
        is_secret: row.is_secret,
        enabled: row.enabled,
        note: row.note.clone(),
    }
}
