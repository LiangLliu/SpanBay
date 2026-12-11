//! Settings › Shortcuts page: searchable grouped command table with live Key Recorder
//! (`ShortcutRecorder ModalOverlay`), OS-reserved hard-block/soft-warn checks, scope-aware
//! conflict detection, explicit clear/unbind, and per-item or full default restore.

use gpui_kit::{
    Context, FontWeight, InteractiveElement as _, IntoElement as _, KeyDownEvent,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    px,
};
use spanbay_desktop::core::model::settings::{Language, SettingsSection as CoreSection};
use spanbay_desktop::i18n::resolve_language;
use spanbay_desktop::shortcuts::{
    SHORTCUT_SPECS, ShortcutCategory, check_os_reserved, effective_key, find_scope_conflict,
    format_key_display, has_custom_override, keys_equal_on_os, spec_by_id,
};
use spanbay_desktop::state::contains_ascii_case_insensitive;
use spanbay_desktop::state::contains_case_insensitive;

use super::SettingsView;
use crate::app::actions::{
    CloseOverlay, current_shortcut_os, keystroke_to_canonical, normalize_keystroke,
};
use crate::ui::{
    Disableable as _, Tone, UiIcon, btn_ghost, btn_icon, btn_primary, btn_secondary, card,
    empty_inline, h_row, icon_xs, inline_tag, kbd_chip, kbd_chip_accent, palette, search_input,
    settings_section_flush, text_tooltip, to_hsla, tr, v_col,
};

/// Draft captured inside the Settings › Shortcuts Key Recorder before clicking Save.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecorderDraft {
    Key(String),
    Clear,
}

/// Live validation status shown inline inside the active Key Recorder row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecorderValidation {
    HardBlock(String),
    Conflict(String),
    SoftWarn(String),
}

/// Active Key Recorder state for a single rebindable shortcut row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShortcutRecorderState {
    pub spec_id: &'static str,
    pub draft: Option<RecorderDraft>,
    pub validation: Option<RecorderValidation>,
}

impl ShortcutRecorderState {
    #[must_use]
    pub const fn new(spec_id: &'static str) -> Self {
        Self {
            spec_id,
            draft: None,
            validation: None,
        }
    }

    /// Returns `true` when the recorded draft may be saved (no hard block or scope conflict).
    #[must_use]
    pub fn can_save(&self) -> bool {
        self.draft.is_some()
            && !matches!(
                self.validation,
                Some(RecorderValidation::HardBlock(_) | RecorderValidation::Conflict(_))
            )
    }

    /// Returns `true` when saving requires confirming an OS-reserved soft warning.
    #[must_use]
    pub fn is_soft_warn(&self) -> bool {
        matches!(self.validation, Some(RecorderValidation::SoftWarn(_)))
    }
}

pub fn render_shortcuts(view: &SettingsView, cx: &mut Context<SettingsView>) -> gpui_kit::Div {
    let p = palette(cx);
    let t = tr(cx);
    let lang = t.lang();
    let s = t.settings();
    let c = t.common();
    let os = current_shortcut_os(cx);
    let overrides = &view.settings.shortcuts.overrides;
    let raw_q = view.inputs.shortcut_filter.read(cx).value();
    let trimmed_q = raw_q.trim();
    let q_lower = (!trimmed_q.is_ascii()).then(|| trimmed_q.to_lowercase());
    let query = q_lower.as_deref().unwrap_or(trimmed_q);
    let custom_count = SHORTCUT_SPECS
        .iter()
        .filter(|sp| sp.rebindable && has_custom_override(sp.id, overrides))
        .count();

    let mut root = v_col().w_full().gap(px(18.0)).child(
        h_row()
            .w_full()
            .justify_between()
            .gap(px(10.0))
            .child(
                div()
                    .w(px(300.0))
                    .child(search_input(&view.inputs.shortcut_filter, cx)),
            )
            .child(
                h_row()
                    .gap(px(8.0))
                    .children(
                        (custom_count > 0).then(|| {
                            inline_tag(s.shortcut_customized(custom_count), Tone::Accent, cx)
                        }),
                    )
                    .child(
                        btn_secondary("sc-reset-all", s.shortcut_restore_all())
                            .icon(icon_xs(UiIcon::RotateCcw))
                            .disabled(custom_count == 0)
                            .on_click(cx.listener(|this, _, _, cx| this.reset_all_shortcuts(cx))),
                    ),
            ),
    );

    let mut total_visible = 0usize;
    for category in ShortcutCategory::ALL {
        let specs: Vec<_> = SHORTCUT_SPECS
            .iter()
            .filter(|sp| sp.category == category)
            .filter(|sp| sp.rebindable || !sp.default_key(os).is_empty())
            .filter(|sp| {
                if query.is_empty() {
                    return true;
                }
                let active = effective_key(sp, overrides, os);
                contains_case_insensitive(sp.title(Language::ZhCn), query)
                    || contains_case_insensitive(sp.title(Language::En), query)
                    || contains_case_insensitive(sp.desc(Language::ZhCn), query)
                    || contains_case_insensitive(sp.desc(Language::En), query)
                    || contains_case_insensitive(sp.scope.label(Language::ZhCn), query)
                    || contains_case_insensitive(sp.scope.label(Language::En), query)
                    || contains_ascii_case_insensitive(sp.id, query)
                    || contains_case_insensitive(&active, query)
                    || contains_case_insensitive(&format_key_display(&active, os), query)
            })
            .collect();
        if specs.is_empty() {
            continue;
        }
        total_visible += specs.len();

        let mut rows = v_col().w_full();
        let border_col = to_hsla(p.line.composite_over(p.surface));
        for (idx, spec) in specs.iter().enumerate() {
            let active_key = effective_key(spec, overrides, os);
            let is_custom = spec.rebindable && has_custom_override(spec.id, overrides);
            let recorder = view
                .shortcut_recorder
                .as_ref()
                .filter(|r| spec.rebindable && r.spec_id == spec.id);
            let spec_id = spec.id;
            let display_text = if active_key.is_empty() {
                s.shortcut_unassigned().to_owned()
            } else {
                format_key_display(&active_key, os)
            };
            let alt_hint = (!is_custom)
                .then(|| spec.aliases(os).first().copied())
                .flatten()
                .map(|a| format!("/ {}", format_key_display(a, os)));

            let control = if let Some(rec) = recorder {
                let save_label = if rec.is_soft_warn() {
                    s.shortcut_save_anyway()
                } else {
                    c.save()
                };
                let draft_content = match &rec.draft {
                    Some(RecorderDraft::Key(key)) => {
                        kbd_chip_accent(format_key_display(key, os), cx).into_any_element()
                    }
                    Some(RecorderDraft::Clear) => {
                        inline_tag(s.shortcut_unassigned(), Tone::Neutral, cx).into_any_element()
                    }
                    None => div()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(to_hsla(p.accent))
                        .child(s.shortcut_recording_prompt())
                        .into_any_element(),
                };
                let can_clear = !active_key.is_empty() || !spec.default_key(os).is_empty();
                let recorder_box = div()
                    .id("sc-recorder-box")
                    .track_focus(&view.recorder_focus)
                    .key_context(spanbay_desktop::shortcuts::contexts::RECORDER_OVERLAY)
                    .on_action(cx.listener(|this, _: &CloseOverlay, _, cx| {
                        this.cancel_edit_shortcut(cx);
                    }))
                    .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                        this.handle_recorder_key_down(ev, window, cx);
                    }))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.recorder_focus.focus(window, cx);
                    }))
                    .flex()
                    .items_center()
                    .justify_center()
                    .min_w(px(210.0))
                    .h(px(28.0))
                    .px(px(10.0))
                    .rounded(px(6.0))
                    .bg(to_hsla(p.sunken))
                    .border_1()
                    .border_color(to_hsla(p.accent))
                    .cursor_pointer()
                    .child(draft_content);

                h_row()
                    .gap(px(6.0))
                    .child(recorder_box)
                    .child(
                        btn_ghost(
                            SharedString::from(format!("sc-clear-{spec_id}")),
                            s.shortcut_clear(),
                        )
                        .disabled(!can_clear)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.clear_shortcut_override(spec_id, cx);
                        })),
                    )
                    .child(
                        btn_primary(SharedString::from(format!("sc-save-{spec_id}")), save_label)
                            .disabled(!rec.can_save())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.save_shortcut_recorder(cx);
                            })),
                    )
                    .child(
                        btn_ghost(
                            SharedString::from(format!("sc-cancel-{spec_id}")),
                            c.cancel(),
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.cancel_edit_shortcut(cx))),
                    )
                    .into_any_element()
            } else if !spec.rebindable {
                h_row()
                    .gap(px(6.0))
                    .child(kbd_chip(display_text, cx))
                    .child(inline_tag(s.shortcut_locked(), Tone::Neutral, cx))
                    .into_any_element()
            } else {
                let key_cap = div()
                    .id(SharedString::from(format!("sc-key-{spec_id}")))
                    .cursor_pointer()
                    .rounded(px(6.0))
                    .tooltip(text_tooltip(s.shortcut_record_tip()))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.start_edit_shortcut(spec_id, window, cx);
                    }))
                    .child(
                        h_row()
                            .gap(px(5.0))
                            .child(if is_custom {
                                kbd_chip_accent(display_text, cx).into_any_element()
                            } else {
                                kbd_chip(display_text, cx).into_any_element()
                            })
                            .children(alt_hint.map(|hint| {
                                div()
                                    .text_size(px(11.0))
                                    .text_color(to_hsla(p.faint))
                                    .child(hint)
                            })),
                    );
                let mut row = h_row().gap(px(6.0)).child(key_cap).child(
                    btn_ghost(
                        SharedString::from(format!("sc-edit-{spec_id}")),
                        s.shortcut_record(),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.start_edit_shortcut(spec_id, window, cx);
                    })),
                );
                if is_custom {
                    row = row.child(
                        btn_icon(
                            SharedString::from(format!("sc-reset-{spec_id}")),
                            UiIcon::RotateCcw,
                        )
                        .tooltip(s.shortcut_restore_default())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.reset_shortcut_override(spec_id, cx);
                        })),
                    );
                }
                row.into_any_element()
            };

            let inline_msg = recorder.and_then(|r| r.validation.as_ref()).map(|val| {
                let (tone_fg, tone_bg, prefix, text) = match val {
                    RecorderValidation::HardBlock(msg) => {
                        (to_hsla(p.bad), to_hsla(p.bad_soft), "◆ ", msg.as_str())
                    }
                    RecorderValidation::Conflict(msg) | RecorderValidation::SoftWarn(msg) => {
                        (to_hsla(p.warn), to_hsla(p.warn_soft), "▲ ", msg.as_str())
                    }
                };
                div()
                    .mt(px(4.0))
                    .px(px(8.0))
                    .py(px(4.0))
                    .rounded(px(5.0))
                    .bg(tone_bg)
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(tone_fg)
                    .child(format!("{prefix}{text}"))
            });

            let hover_bg = to_hsla(p.hover.composite_over(p.surface));
            let mut row_el = h_row()
                .w_full()
                .justify_between()
                .items_center()
                .gap(px(16.0))
                .px(px(16.0))
                .py(px(10.0))
                .hover(move |s| s.bg(hover_bg))
                .child(
                    v_col()
                        .flex_1()
                        .min_w_0()
                        .gap(px(2.0))
                        .child(
                            h_row()
                                .gap(px(6.0))
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(to_hsla(p.ink))
                                        .child(spec.title(lang)),
                                )
                                .child(inline_tag(spec.scope.label(lang), Tone::Neutral, cx))
                                .children(
                                    is_custom.then(|| inline_tag(c.custom(), Tone::Accent, cx)),
                                ),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(to_hsla(p.muted))
                                .child(spec.desc(lang)),
                        )
                        .children(inline_msg),
                )
                .child(div().flex_shrink_0().child(control));

            if idx > 0 {
                row_el = row_el.border_t_1().border_color(border_col);
            }
            if recorder.is_some() {
                row_el = row_el.bg(to_hsla(p.accent_soft));
            }
            rows = rows.child(row_el);
        }
        let section_title = format!("{} ({})", category.label(lang), specs.len());
        root = root.child(settings_section_flush(section_title, None, rows, cx));
    }

    if total_visible == 0 {
        root = root.child(
            card(cx).p(px(20.0)).rounded(px(10.0)).child(empty_inline(
                s.shortcut_empty_title(),
                Some(SharedString::from(s.shortcut_empty_desc())),
                Some(
                    btn_secondary("sc-clear-filter", s.shortcut_clear_filter())
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.inputs
                                .shortcut_filter
                                .update(cx, |i, cx| i.set_value("", window, cx));
                            cx.notify();
                        }))
                        .into_any_element(),
                ),
                cx,
            )),
        );
    } else {
        root = root.child(
            div()
                .px(px(4.0))
                .text_xs()
                .text_color(to_hsla(p.muted))
                .child(s.shortcut_syntax_hint()),
        );
    }

    root
}

impl SettingsView {
    #[cfg(any(test, feature = "test-support"))]
    #[must_use]
    pub fn recording_shortcut_id(&self) -> Option<&'static str> {
        self.shortcut_recorder.as_ref().map(|r| r.spec_id)
    }

    pub fn start_edit_shortcut(
        &mut self,
        spec_id: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(spec) = spec_by_id(spec_id) else {
            return;
        };
        if !spec.rebindable {
            let lang = resolve_language(self.settings.general.language);
            let s = spanbay_desktop::i18n::tr(lang).settings();
            self.set_flash(Tone::Warning, s.shortcut_err_locked(), cx);
            return;
        }
        self.shortcut_recorder = Some(ShortcutRecorderState::new(spec_id));
        self.recorder_focus.focus(window, cx);
        cx.notify();
    }

    pub fn cancel_edit_shortcut(&mut self, cx: &mut Context<Self>) {
        if self.shortcut_recorder.take().is_some() {
            cx.notify();
        }
    }

    pub fn handle_recorder_key_down(
        &mut self,
        ev: &KeyDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(spec_id) = self.shortcut_recorder.as_ref().map(|r| r.spec_id) else {
            return;
        };
        cx.stop_propagation();
        if ev.is_held {
            return;
        }
        let ks = &ev.keystroke;
        let key_lc = ks.key.trim().to_ascii_lowercase();
        if key_lc == "escape" && !ks.modifiers.modified() {
            self.cancel_edit_shortcut(cx);
            return;
        }
        if matches!(key_lc.as_str(), "backspace" | "delete") && !ks.modifiers.modified() {
            if let Some(rec) = self.shortcut_recorder.as_mut() {
                rec.draft = Some(RecorderDraft::Clear);
                rec.validation = None;
            }
            cx.notify();
            return;
        }
        let os = current_shortcut_os(cx);
        let Some(canonical) = keystroke_to_canonical(ks, os) else {
            return;
        };
        self.set_recorder_draft_key(spec_id, canonical, cx);
    }

    fn set_recorder_draft_key(
        &mut self,
        spec_id: &'static str,
        raw_canonical: String,
        cx: &mut Context<Self>,
    ) {
        let lang = resolve_language(self.settings.general.language);
        let os = current_shortcut_os(cx);
        let s = spanbay_desktop::i18n::tr(lang).settings();

        let normalized = match normalize_keystroke(&raw_canonical, lang, cx) {
            Ok(k) => k,
            Err(msg) => {
                if let Some(rec) = self.shortcut_recorder.as_mut() {
                    rec.draft = Some(RecorderDraft::Key(raw_canonical));
                    rec.validation = Some(RecorderValidation::HardBlock(msg));
                }
                cx.notify();
                return;
            }
        };
        let display = format_key_display(&normalized, os);

        let mut soft_warn = None;
        let mut validation = None;
        if let Some(check) = check_os_reserved(&normalized, os, Some(spec_id)) {
            let reason = check.reason().label(lang);
            if check.is_hard_block() {
                validation = Some(RecorderValidation::HardBlock(
                    s.shortcut_err_reserved(&display, reason),
                ));
            } else {
                soft_warn = Some(RecorderValidation::SoftWarn(
                    s.shortcut_warn_reserved(&display, reason),
                ));
            }
        }
        if validation.is_none()
            && let Some(clash) =
                find_scope_conflict(spec_id, &normalized, &self.settings.shortcuts.overrides, os)
        {
            validation = Some(RecorderValidation::Conflict(
                s.shortcut_err_conflict(&display, clash.title(lang)),
            ));
        }
        if validation.is_none() {
            validation = soft_warn;
        }
        if let Some(rec) = self.shortcut_recorder.as_mut() {
            rec.draft = Some(RecorderDraft::Key(normalized));
            rec.validation = validation;
        }
        cx.notify();
    }

    /// Commits the recorded draft when valid (including user-confirmed soft warnings).
    /// Returns `true` if a persistence patch was submitted.
    pub fn save_shortcut_recorder(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(rec) = self.shortcut_recorder.as_ref() else {
            return false;
        };
        if !rec.can_save() {
            return false;
        }
        let spec_id = rec.spec_id;
        let Some(draft) = rec.draft.clone() else {
            return false;
        };
        let Some(spec) = spec_by_id(spec_id) else {
            self.shortcut_recorder = None;
            cx.notify();
            return false;
        };
        if !spec.rebindable {
            self.shortcut_recorder = None;
            cx.notify();
            return false;
        }

        match draft {
            RecorderDraft::Clear => {
                self.clear_shortcut_override(spec_id, cx);
                true
            }
            RecorderDraft::Key(normalized) => {
                let os = current_shortcut_os(cx);
                let default_key = spec.default_key(os);
                let val =
                    if !default_key.is_empty() && keys_equal_on_os(&normalized, default_key, os) {
                        serde_json::Value::Null
                    } else {
                        serde_json::Value::String(normalized)
                    };
                self.shortcut_recorder = None;
                self.patch_section(
                    CoreSection::Shortcuts,
                    serde_json::json!({ "overrides": { spec_id: val } }),
                    cx,
                );
                true
            }
        }
    }
}
