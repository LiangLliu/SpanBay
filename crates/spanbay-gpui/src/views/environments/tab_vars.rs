//! Unified variable table shared across Workspace Environments, Workspace Globals, Global Profiles,
//! and Global Vault — with inline editing for plain rows, Local Overrides, Bulk `.env` mode,
//! masked direct-to-clipboard secrets, and Global Vault reference-impact badges.

use gpui_kit::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    Styled as _, Window, div, px,
};

use crate::ui::{
    PaginationBar, ScrollableElement as _, Tone, UiIcon, alert_banner, badge, btn_primary,
    btn_secondary, card, empty_inline, h_row, icon_xs, meta_pill, page_slice, pagination_bar,
    palette, search_input, section_header, tab_bar_segmented, tab_item, table_header, text_input,
    to_hsla, toggle_switch, toolbar_strip, v_col,
};

use super::bulk_dotenv::render_bulk_dotenv_editor;
use super::state::{EditableVarRow, EnvDetailTab, EnvironmentsView, VarEditTarget};
use super::var_row::render_var_row;

impl EnvironmentsView {
    pub fn start_inline_edit(
        &mut self,
        target: VarEditTarget,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(row) = self.vars_for(target).get(index).cloned() else {
            return;
        };
        if row.is_secret {
            return;
        }
        self.inline_key_input
            .update(cx, |s, cx| s.set_value(row.key, window, cx));
        self.inline_val_input.update(cx, |s, cx| {
            s.set_value(row.value.unwrap_or_default(), window, cx)
        });
        self.inline_local_input.update(cx, |s, cx| {
            s.set_value(row.local_value.unwrap_or_default(), window, cx)
        });
        self.inline_note_input
            .update(cx, |s, cx| s.set_value(row.note, window, cx));
        self.inline_edit_row = Some((target, index));
        cx.notify();
    }

    pub fn commit_inline_edit(&mut self, cx: &mut Context<Self>) {
        let Some((target, index)) = self.inline_edit_row.take() else {
            return;
        };
        let key = self.inline_key_input.read(cx).value().trim().to_owned();
        if key.is_empty() {
            cx.notify();
            return;
        }
        let val = self.inline_val_input.read(cx).value().to_string();
        let local_raw = self.inline_local_input.read(cx).value().to_string();
        let note = self.inline_note_input.read(cx).value().trim().to_owned();
        if let Some(row) = self.vars_for_mut(target).get_mut(index) {
            row.key = key;
            row.value = Some(val);
            row.local_value = (!local_raw.is_empty()).then_some(local_raw);
            row.note = note;
            self.mark_target_dirty(target);
        }
        cx.notify();
    }
}

/// Full scrollable variables panel (used by Workspace Env Variables tab, Workspace Globals, and
/// Global Vault). Standalone resource panels (`WorkspaceGlobals` & `AppGlobals`) include a 44px
/// `toolbar_strip` header so the horizontal hairline aligns flush with the sidebar `pane_header`.
pub fn render_variables_panel(
    view: &EnvironmentsView,
    target: VarEditTarget,
    cx: &mut Context<EnvironmentsView>,
) -> AnyElement {
    let ev = crate::ui::Tr(view.lang).environments();
    let common = crate::ui::Tr(view.lang).common();
    let p = palette(cx);
    let slug = target.slug();
    let mut page = v_col().w_full().p(px(16.0)).gap(px(12.0));

    if target == VarEditTarget::AppGlobals {
        page = page.child(alert_banner(
            Tone::Neutral,
            ev.global_vault_desc(),
            None,
            cx,
        ));
    }

    page = page.child(render_variables_table_section(view, target, cx));

    if target == VarEditTarget::WorkspaceEnv {
        let rows = view.vars_for(target);
        let secret_cnt = rows.iter().filter(|r| r.is_secret).count();
        let unres_cnt = view.unresolved_vars.len();
        page = page.child(
            h_row()
                .w_full()
                .gap(px(10.0))
                .items_stretch()
                .child(
                    card(cx)
                        .flex_1()
                        .min_w_0()
                        .p(px(12.0))
                        .gap(px(6.0))
                        .child(section_header(
                            ev.tab_vars_unresolved_variables(),
                            Some(
                                badge(
                                    unres_cnt.to_string(),
                                    if unres_cnt == 0 {
                                        Tone::Success
                                    } else {
                                        Tone::Warning
                                    },
                                    cx,
                                )
                                .into_any_element(),
                            ),
                            cx,
                        ))
                        .child(div().text_xs().text_color(to_hsla(p.muted)).child(
                            if unres_cnt == 0 {
                                ev.tab_vars_all_references_resolve_cleanly()
                            } else {
                                ev.tab_vars_some_saved_requests_reference_missing()
                            },
                        ))
                        .child(
                            div().pt(px(2.0)).child(
                                btn_secondary(
                                    "env-goto-resolved",
                                    ev.tab_vars_open_resolved_scan(),
                                )
                                .on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.detail_tab = EnvDetailTab::Resolved;
                                        this.refresh_env_analysis(cx);
                                        cx.notify();
                                    },
                                )),
                            ),
                        ),
                )
                .child(
                    card(cx)
                        .flex_1()
                        .min_w_0()
                        .p(px(12.0))
                        .gap(px(6.0))
                        .child(section_header(
                            ev.tab_vars_local_secrets_store(),
                            Some(meta_pill(format!("{secret_cnt} secrets"), cx).into_any_element()),
                            cx,
                        ))
                        .child(
                            div()
                                .text_xs()
                                .text_color(to_hsla(p.muted))
                                .child(ev.tab_vars_secret_values_live_in_owner()),
                        ),
                ),
        );
    }

    if view.is_target_dirty(target) {
        page = page.child(alert_banner(
            Tone::Accent,
            ev.tab_vars_you_have_unsaved_changes_click(),
            None,
            cx,
        ));
    }

    let scroll = div()
        .id(SharedString::from(format!("env-vars-scroll-{slug}")))
        .flex_1()
        .min_h_0()
        .w_full()
        .overflow_y_scrollbar()
        .child(page);

    let header_pair = match target {
        VarEditTarget::WorkspaceGlobals => Some((
            ev.globals_title(),
            if view.globals_dirty {
                btn_primary("glob-save-btn", ev.tab_vars_save_globals())
                    .icon(icon_xs(UiIcon::Check))
                    .on_click(cx.listener(|this, _, _, cx| this.save_globals(cx)))
            } else {
                btn_secondary("glob-save-btn", common.save_saved())
                    .on_click(cx.listener(|this, _, _, cx| this.save_globals(cx)))
            },
        )),
        VarEditTarget::AppGlobals => Some((
            ev.global_vault_title(),
            if view.app_globals_dirty {
                btn_primary("appglob-save-btn", ev.global_save_vault())
                    .icon(icon_xs(UiIcon::Check))
                    .on_click(cx.listener(|this, _, _, cx| this.save_app_globals(false, cx)))
            } else {
                btn_secondary("appglob-save-btn", common.save_saved())
                    .on_click(cx.listener(|this, _, _, cx| this.save_app_globals(false, cx)))
            },
        )),
        VarEditTarget::WorkspaceEnv | VarEditTarget::GlobalProfile => None,
    };

    if let Some((title, save_el)) = header_pair {
        let var_cnt = view.vars_for(target).len();
        let top_bar = toolbar_strip(cx)
            .justify_between()
            .child(
                h_row()
                    .gap(px(8.0))
                    .child(
                        div()
                            .text_sm()
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .text_color(to_hsla(p.ink))
                            .child(title),
                    )
                    .child(meta_pill(ev.sidebar_vars_count(var_cnt), cx)),
            )
            .child(save_el);
        return v_col()
            .size_full()
            .min_h_0()
            .child(top_bar)
            .child(scroll)
            .into_any_element();
    }

    scroll.into_any_element()
}

/// Inner non-scrolling variable toolbar + table (or Bulk `.env` editor) + Add row card, reused by
/// Global Profiles too.
pub fn render_variables_table_section(
    view: &EnvironmentsView,
    target: VarEditTarget,
    cx: &mut Context<EnvironmentsView>,
) -> gpui_kit::Div {
    let p = palette(cx);
    let ev = crate::ui::Tr(view.lang).environments();
    let slug = target.slug();
    let rows = view.vars_for(target);
    let search = view.var_filter_input.read(cx);
    let raw_q = search.value();
    let q = raw_q.trim();
    let show_refs = target == VarEditTarget::AppGlobals;
    let supports_local = matches!(
        target,
        VarEditTarget::WorkspaceEnv | VarEditTarget::WorkspaceGlobals
    );

    let mode_seg = tab_bar_segmented(SharedString::from(format!("var-mode-{slug}")))
        .selected_index(usize::from(view.dotenv_mode))
        .child(tab_item(ev.vars_mode_table()))
        .child(tab_item(ev.vars_mode_dotenv()))
        .on_click(cx.listener(move |this, idx: &usize, window, cx| {
            if *idx == 1 {
                this.enter_dotenv_mode(target, window, cx);
            } else {
                this.dotenv_mode = false;
                cx.notify();
            }
        }));

    let mut right_controls = h_row().gap(px(8.0)).child(mode_seg);
    if target == VarEditTarget::WorkspaceEnv {
        right_controls =
            right_controls.child(meta_pill(ev.tab_vars_secrets_live_in_owner_only(), cx));
    }

    let toolbar = h_row()
        .w_full()
        .justify_between()
        .gap(px(8.0))
        .flex_wrap()
        .child(
            div()
                .w(px(230.0))
                .child(search_input(&view.var_filter_input, cx)),
        )
        .child(right_controls);

    if view.dotenv_mode {
        return v_col()
            .w_full()
            .gap(px(10.0))
            .child(toolbar)
            .child(render_bulk_dotenv_editor(view, target, cx));
    }

    let mut header_cols: Vec<(&str, Option<f32>)> = vec![
        ("", Some(26.0)),
        (ev.modals_key(), Some(170.0)),
        (ev.modals_resources_value(), None),
    ];
    if show_refs {
        header_cols.push((ev.global_refs_col(), Some(110.0)));
    } else if supports_local {
        header_cols.push((ev.vars_local_override(), Some(150.0)));
    }
    header_cols.push((ev.modals_note(), Some(110.0)));
    header_cols.push((ev.tab_vars_actions(), Some(106.0)));

    let mut tbl = card(cx)
        .p(px(12.0))
        .gap(px(6.0))
        .child(table_header(&header_cols, cx));

    const VARS_PAGE_SIZE: usize = 50;
    use spanbay_desktop::state::palette::contains_case_insensitive;
    let filtered: Vec<(usize, &EditableVarRow)> = rows
        .iter()
        .enumerate()
        .filter(|(_, row)| {
            q.is_empty()
                || contains_case_insensitive(&row.key, q)
                || contains_case_insensitive(&row.note, q)
                || row
                    .value
                    .as_deref()
                    .is_some_and(|v| contains_case_insensitive(v, q))
                || row
                    .local_value
                    .as_deref()
                    .is_some_and(|v| contains_case_insensitive(v, q))
        })
        .collect();
    let (page_rows, clamped_page, _) = page_slice(&filtered, view.vars_page, VARS_PAGE_SIZE);

    for &(idx, row) in page_rows {
        tbl = tbl.child(render_var_row(
            view,
            target,
            idx,
            row,
            show_refs,
            supports_local,
            cx,
        ));
    }

    if filtered.is_empty() {
        tbl = tbl.child(empty_inline(
            ev.tab_vars_no_variables_yet(),
            Some(SharedString::from(
                ev.tab_vars_add_variables_below_and_save(),
            )),
            None,
            cx,
        ));
    } else if filtered.len() > VARS_PAGE_SIZE {
        tbl = tbl.child(
            div()
                .pt(px(8.0))
                .border_t_1()
                .border_color(to_hsla(p.line.composite_over(p.surface)))
                .child(pagination_bar(
                    PaginationBar {
                        id_prefix: match target {
                            VarEditTarget::WorkspaceEnv => "env-var-pg",
                            VarEditTarget::WorkspaceGlobals => "glob-var-pg",
                            VarEditTarget::GlobalProfile => "prof-var-pg",
                            VarEditTarget::AppGlobals => "appglob-var-pg",
                        },
                        page: clamped_page,
                        page_size: VARS_PAGE_SIZE,
                        total: filtered.len(),
                        page_sizes: &[],
                        loading: false,
                        compact: false,
                    },
                    |this: &mut EnvironmentsView, next_page, cx| {
                        this.vars_page = next_page;
                        cx.notify();
                    },
                    None::<fn(&mut EnvironmentsView, usize, &mut Context<EnvironmentsView>)>,
                    cx,
                )),
        );
    }

    let add_card = card(cx)
        .p(px(12.0))
        .gap(px(8.0))
        .child(section_header(
            ev.tab_vars_add_variable(),
            Some(
                h_row()
                    .gap(px(6.0))
                    .child(
                        div()
                            .text_xs()
                            .text_color(to_hsla(p.ink_2))
                            .child(ev.tab_vars_mark_as_secret()),
                    )
                    .child(
                        toggle_switch(
                            SharedString::from(format!("var-new-sec-{slug}")),
                            view.new_var_secret,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.new_var_secret = !this.new_var_secret;
                            cx.notify();
                        })),
                    )
                    .into_any_element(),
            ),
            cx,
        ))
        .child(
            h_row()
                .w_full()
                .gap(px(6.0))
                .child(div().w(px(170.0)).child(text_input(&view.new_var_key)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(text_input(&view.new_var_val)),
                )
                .child(div().w(px(150.0)).child(text_input(&view.new_var_note)))
                .child(
                    btn_secondary(
                        SharedString::from(format!("var-add-btn-{slug}")),
                        ev.tab_vars_add(),
                    )
                    .icon(icon_xs(UiIcon::Plus))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let key = this.new_var_key.read(cx).value().trim().to_owned();
                        let val = this.new_var_val.read(cx).value().to_string();
                        let note = this.new_var_note.read(cx).value().trim().to_owned();
                        if key.is_empty() {
                            return;
                        }
                        let is_secret = this.new_var_secret;
                        if this.vars_for(target).iter().any(|r| r.key == key) {
                            this.status_msg = Some((
                                Tone::Warning,
                                crate::ui::Tr(this.lang)
                                    .environments()
                                    .tab_vars_key_already_exists_edit_the()
                                    .to_owned(),
                            ));
                            cx.notify();
                            return;
                        }
                        this.vars_for_mut(target).push(EditableVarRow {
                            id: None,
                            key,
                            value: Some(val.clone()),
                            local_value: None,
                            is_secret,
                            has_secret: is_secret && !val.is_empty(),
                            secret_hint: None,
                            enabled: true,
                            note,
                        });
                        this.mark_target_dirty(target);
                        this.new_var_key
                            .update(cx, |s, cx| s.set_value("", window, cx));
                        this.new_var_val
                            .update(cx, |s, cx| s.set_value("", window, cx));
                        this.new_var_note
                            .update(cx, |s, cx| s.set_value("", window, cx));
                        cx.notify();
                    })),
                ),
        );

    let mut sec = v_col()
        .w_full()
        .gap(px(12.0))
        .child(toolbar)
        .child(tbl)
        .child(add_card);
    if supports_local {
        sec = sec.child(
            div()
                .text_size(px(11.0))
                .text_color(to_hsla(p.faint))
                .child(ev.vars_local_override_hint()),
        );
    }
    sec
}
