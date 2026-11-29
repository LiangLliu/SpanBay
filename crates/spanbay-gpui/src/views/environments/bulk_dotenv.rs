//! Bulk `.env` Editor / Paste mode with live parse warnings, diff summary, and auto-secret
//! key suggestions for `EnvironmentsView`.

use std::collections::{HashMap, HashSet};

use gpui_kit::{
    AnyElement, Context, IntoElement, ParentElement as _, SharedString, Styled as _, Window, div,
    px,
};
use spanbay_desktop::core::model::EnvironmentVariable;
use spanbay_desktop::core::model::dotenv::{diff_dotenv, format_dotenv, parse_dotenv};

use crate::ui::{
    Tone, UiIcon, alert_banner, badge, btn_primary, btn_secondary, card, choice_chip, code_editor,
    h_row, icon_xs, palette, section_header, to_hsla,
};

use super::state::{EditableVarRow, EnvironmentsView, VarEditTarget};

fn rows_to_model_vars(rows: &[EditableVarRow]) -> Vec<EnvironmentVariable> {
    rows.iter()
        .map(|row| EnvironmentVariable {
            id: row.id.clone().unwrap_or_default(),
            key: row.key.clone(),
            value: row.value.clone(),
            local_value: row.local_value.clone(),
            is_secret: row.is_secret,
            enabled: row.enabled,
            note: row.note.clone(),
        })
        .collect()
}

impl EnvironmentsView {
    /// Enters Bulk `.env` mode populated from `target`'s current non-secret draft rows.
    pub fn enter_dotenv_mode(
        &mut self,
        target: VarEditTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let vars = rows_to_model_vars(self.vars_for(target));
        let text = format_dotenv(&vars, false);
        self.dotenv_secret_keys.clear();
        self.dotenv_editor
            .update(cx, |ed, cx| ed.set_value(text, window, cx));
        self.dotenv_mode = true;
        self.inline_edit_row = None;
        cx.notify();
    }

    /// Applies the parsed `.env` text onto `target`'s draft rows (preserving omitted secrets and
    /// existing local overrides).
    pub fn apply_dotenv_to_draft(&mut self, target: VarEditTarget, cx: &mut Context<Self>) {
        let text = self.dotenv_editor.read(cx).value().to_string();
        let parsed = parse_dotenv(&text);
        let secret_overrides = self.dotenv_secret_keys.clone();
        let existing_rows = self.vars_for(target).to_vec();
        let mut by_key: HashMap<String, EditableVarRow> = existing_rows
            .into_iter()
            .map(|r| (r.key.clone(), r))
            .collect();

        let mut next_rows: Vec<EditableVarRow> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();

        for entry in parsed.entries {
            seen.insert(entry.key.clone());
            let mark_secret = secret_overrides.contains(&entry.key)
                || by_key.get(&entry.key).is_some_and(|prev| prev.is_secret);
            if let Some(mut prev) = by_key.remove(&entry.key) {
                prev.is_secret = mark_secret;
                prev.enabled = true;
                if mark_secret {
                    if !entry.value.is_empty() {
                        prev.value = Some(entry.value);
                        prev.has_secret = true;
                    }
                    prev.local_value = None;
                } else {
                    prev.value = Some(entry.value);
                    prev.has_secret = false;
                    prev.secret_hint = None;
                }
                next_rows.push(prev);
            } else {
                let is_secret = mark_secret;
                next_rows.push(EditableVarRow {
                    id: None,
                    key: entry.key,
                    value: Some(entry.value.clone()),
                    local_value: None,
                    is_secret,
                    has_secret: is_secret && !entry.value.is_empty(),
                    secret_hint: None,
                    enabled: true,
                    note: entry.note,
                });
            }
        }

        // Preserve existing secrets and disabled rows that weren't in the plain `.env` text.
        for prev in self.vars_for(target).iter() {
            if !seen.contains(&prev.key) && (prev.is_secret || !prev.enabled) {
                next_rows.push(prev.clone());
            }
        }

        *self.vars_for_mut(target) = next_rows;
        self.mark_target_dirty(target);
        self.dotenv_mode = false;
        self.status_msg = Some((
            Tone::Success,
            crate::ui::Tr(self.lang)
                .environments()
                .vars_dotenv_applied()
                .to_owned(),
        ));
        cx.notify();
    }
}

pub fn render_bulk_dotenv_editor(
    view: &EnvironmentsView,
    target: VarEditTarget,
    cx: &mut Context<EnvironmentsView>,
) -> AnyElement {
    let p = palette(cx);
    let ev = crate::ui::Tr(view.lang).environments();
    let text = view.dotenv_editor.read(cx).value().to_string();
    let parsed = parse_dotenv(&text);

    let current_vars = rows_to_model_vars(view.vars_for(target));
    let diff = diff_dotenv(&current_vars, &parsed.entries, false);

    let suggested: Vec<String> = parsed
        .entries
        .iter()
        .filter(|e| e.likely_secret)
        .map(|e| e.key.clone())
        .collect();

    let mut box_card = card(cx)
        .p(px(14.0))
        .gap(px(10.0))
        .child(section_header(
            ev.vars_mode_dotenv(),
            Some(
                badge(
                    ev.vars_dotenv_diff(diff.added.len(), diff.updated.len(), diff.unchanged.len()),
                    Tone::Accent,
                    cx,
                )
                .into_any_element(),
            ),
            cx,
        ))
        .child(
            div()
                .text_xs()
                .text_color(to_hsla(p.muted))
                .child(ev.vars_dotenv_hint()),
        )
        .child(
            div()
                .w_full()
                .h(px(240.0))
                .child(code_editor(&view.dotenv_editor)),
        );

    if !parsed.warnings.is_empty() {
        let warn_summary = format!(
            "{}: {}",
            ev.vars_dotenv_warnings(parsed.warnings.len()),
            parsed
                .warnings
                .iter()
                .take(3)
                .map(String::as_str)
                .collect::<Vec<_>>()
                .join(" · ")
        );
        box_card = box_card.child(alert_banner(Tone::Warning, warn_summary, None, cx));
    }

    if !suggested.is_empty() {
        let mut chips = h_row().gap(px(6.0)).flex_wrap().child(
            div()
                .text_xs()
                .text_color(to_hsla(p.warn))
                .child(ev.vars_dotenv_auto_secrets()),
        );
        for key in suggested {
            let active = view.dotenv_secret_keys.contains(&key);
            let k_toggle = key.clone();
            chips = chips.child(
                choice_chip(
                    SharedString::from(format!("dotenv-sec-{key}")),
                    key,
                    active,
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !this.dotenv_secret_keys.remove(&k_toggle) {
                        this.dotenv_secret_keys.insert(k_toggle.clone());
                    }
                    cx.notify();
                })),
            );
        }
        box_card = box_card.child(chips);
    }

    box_card = box_card.child(
        h_row()
            .w_full()
            .justify_end()
            .gap(px(8.0))
            .child(
                btn_secondary("dotenv-cancel", crate::ui::Tr(view.lang).common().cancel())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.dotenv_mode = false;
                        cx.notify();
                    })),
            )
            .child(
                btn_primary("dotenv-apply", ev.vars_dotenv_apply())
                    .icon(icon_xs(UiIcon::Check))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.apply_dotenv_to_draft(target, cx);
                    })),
            ),
    );

    box_card.into_any_element()
}
