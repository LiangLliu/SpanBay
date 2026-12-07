//! Live `⌘/` (`Ctrl+/`) Keyboard Shortcuts Cheatsheet overlay (`ShortcutsOverlay ModalOverlay`).
//!
//! Prioritizes the active module's shortcut group first, displays live platform-formatted
//! bindings reflecting user overrides (plus secondary platform aliases), includes the §3.3 F
//! read-only structural context/gate keys, supports real-time bilingual search filtering,
//! and jumps directly into `Settings › Shortcuts`.

use std::cell::Cell;
use std::collections::BTreeMap;

use gpui_kit::{
    AppContext as _, Context, Entity, Focusable as _, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, Styled as _, Subscription, Window, div,
    px,
};
use spanbay_desktop::core::model::settings::Language;
use spanbay_desktop::i18n::{Shell as ShellTr, tr as tr_lang};
use spanbay_desktop::shortcuts::{
    SHORTCUT_SPECS, ShortcutCategory, ShortcutOs, contexts, effective_key, format_key_display,
    has_custom_override, shortcut_label,
};
use spanbay_desktop::state::NavModule;

use crate::ui::{
    InputEvent, InputState, ScrollableElement as _, Tone, UiIcon, active_language, badge, btn_icon,
    btn_primary, btn_secondary, card, h_row, kbd_chip, kbd_chip_accent, palette, search_input,
    to_hsla, tr, v_col,
};

/// Logical card group rendered in the shortcuts cheatsheet grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheatsheetGroup {
    Category(ShortcutCategory),
    Structural,
}

struct StructuralEntry {
    label_fn: fn(ShellTr) -> &'static str,
    keys: &'static [&'static str],
    literal_prefix: Option<&'static str>,
}

const STRUCTURAL_ENTRIES: &[StructuralEntry] = &[
    StructuralEntry {
        label_fn: ShellTr::shortcuts_ctx_composer_send,
        keys: &["enter", "shift-enter"],
        literal_prefix: None,
    },
    StructuralEntry {
        label_fn: ShellTr::shortcuts_ctx_composer_popup,
        keys: &["tab", "enter", "backspace", "escape"],
        literal_prefix: None,
    },
    StructuralEntry {
        label_fn: ShellTr::shortcuts_ctx_approval_allow,
        keys: &["enter", "shift-enter"],
        literal_prefix: None,
    },
    StructuralEntry {
        label_fn: ShellTr::shortcuts_ctx_approval_deny,
        keys: &["tab", "escape"],
        literal_prefix: None,
    },
    StructuralEntry {
        label_fn: ShellTr::shortcuts_ctx_gate_options,
        keys: &["enter", "escape"],
        literal_prefix: Some("1–9"),
    },
    StructuralEntry {
        label_fn: ShellTr::shortcuts_ctx_palette_nav,
        keys: &["up", "down", "enter", "escape"],
        literal_prefix: None,
    },
];

pub struct ShortcutsOverlayView {
    search_input: Entity<InputState>,
    active_module: NavModule,
    overrides: BTreeMap<String, String>,
    os: ShortcutOs,
    dismissed: Cell<bool>,
    open_settings_shortcuts: Cell<bool>,
    _subscriptions: Vec<Subscription>,
}

impl ShortcutsOverlayView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let ph = tr(cx).shell().shortcuts_search_placeholder();
        let search_input = cx.new(|cx| InputState::new(window, cx).placeholder(ph));
        let sub = cx.subscribe(&search_input, |_, _, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change) {
                cx.notify();
            }
        });
        Self {
            search_input,
            active_module: NavModule::Requests,
            overrides: BTreeMap::new(),
            os: ShortcutOs::current(),
            dismissed: Cell::new(false),
            open_settings_shortcuts: Cell::new(false),
            _subscriptions: vec![sub],
        }
    }

    pub fn open(
        &mut self,
        active_module: NavModule,
        overrides: BTreeMap<String, String>,
        os: ShortcutOs,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.active_module = active_module;
        self.overrides = overrides;
        self.os = os;
        self.dismissed.set(false);
        self.open_settings_shortcuts.set(false);
        let ph = tr(cx).shell().shortcuts_search_placeholder();
        self.search_input.update(cx, |input, cx| {
            input.set_placeholder(ph, window, cx);
            input.set_value("", window, cx);
            input.focus_handle(cx).focus(window, cx);
        });
        cx.notify();
    }

    pub fn sync_overrides(&mut self, overrides: BTreeMap<String, String>, cx: &mut Context<Self>) {
        self.overrides = overrides;
        cx.notify();
    }

    #[must_use]
    pub fn has_pending_signal(&self) -> bool {
        self.dismissed.get() || self.open_settings_shortcuts.get()
    }

    #[must_use]
    pub fn take_dismissed(&self) -> bool {
        self.dismissed.replace(false)
    }

    #[must_use]
    pub fn take_open_settings_shortcuts(&self) -> bool {
        self.open_settings_shortcuts.replace(false)
    }

    #[cfg(any(test, feature = "test-support"))]
    /// Returns the live formatted shortcut label currently displayed for `spec_id`.
    #[must_use]
    pub fn displayed_key_for(&self, spec_id: &str) -> Option<String> {
        shortcut_label(spec_id, &self.overrides, self.os)
    }

    /// Returns the ordered group sequence with the current module's shortcuts prioritized first.
    #[must_use]
    pub fn ordered_groups(&self) -> Vec<CheatsheetGroup> {
        match self.active_module {
            NavModule::Requests => vec![
                CheatsheetGroup::Category(ShortcutCategory::Requests),
                CheatsheetGroup::Category(ShortcutCategory::Global),
                CheatsheetGroup::Category(ShortcutCategory::Editing),
                CheatsheetGroup::Category(ShortcutCategory::Navigation),
                CheatsheetGroup::Category(ShortcutCategory::Chat),
                CheatsheetGroup::Structural,
            ],
            NavModule::Chat => vec![
                CheatsheetGroup::Category(ShortcutCategory::Chat),
                CheatsheetGroup::Structural,
                CheatsheetGroup::Category(ShortcutCategory::Global),
                CheatsheetGroup::Category(ShortcutCategory::Editing),
                CheatsheetGroup::Category(ShortcutCategory::Navigation),
                CheatsheetGroup::Category(ShortcutCategory::Requests),
            ],
            _ => vec![
                CheatsheetGroup::Category(ShortcutCategory::Global),
                CheatsheetGroup::Category(ShortcutCategory::Navigation),
                CheatsheetGroup::Category(ShortcutCategory::Editing),
                CheatsheetGroup::Category(ShortcutCategory::Requests),
                CheatsheetGroup::Category(ShortcutCategory::Chat),
                CheatsheetGroup::Structural,
            ],
        }
    }

    fn is_current_module_group(&self, group: CheatsheetGroup) -> bool {
        matches!(
            (self.active_module, group),
            (
                NavModule::Requests,
                CheatsheetGroup::Category(ShortcutCategory::Requests)
            ) | (
                NavModule::Chat,
                CheatsheetGroup::Category(ShortcutCategory::Chat) | CheatsheetGroup::Structural
            )
        )
    }

    fn format_structural_keys(&self, entry: &StructuralEntry) -> String {
        let mut parts: Vec<String> = Vec::with_capacity(entry.keys.len() + 1);
        if let Some(prefix) = entry.literal_prefix {
            parts.push(prefix.to_owned());
        }
        for key in entry.keys {
            parts.push(format_key_display(key, self.os));
        }
        parts.join(" / ")
    }
}

impl Render for ShortcutsOverlayView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let lang = active_language(cx);
        let sh = tr_lang(lang).shell();
        let set_tr = tr_lang(lang).settings();
        let c = tr_lang(lang).common();
        let raw_q = self.search_input.read(cx).value();
        let trimmed_q = raw_q.trim();
        let q_lower = (!trimmed_q.is_ascii()).then(|| trimmed_q.to_lowercase());
        let query = q_lower.as_deref().unwrap_or(trimmed_q);
        let overlay_key = shortcut_label("app.shortcuts", &self.overrides, self.os);
        let border_col = to_hsla(p.line.composite_over(p.overlay));

        let mut cards = Vec::new();
        for group in self.ordered_groups() {
            let is_active = self.is_current_module_group(group);
            let mut rows = v_col().w_full().gap(px(4.0));
            let mut count = 0usize;

            match group {
                CheatsheetGroup::Category(cat) => {
                    for spec in SHORTCUT_SPECS
                        .iter()
                        .filter(|sp| sp.category == cat)
                        .filter(|sp| sp.rebindable || !sp.default_key(self.os).is_empty())
                    {
                        let active_raw = effective_key(spec, &self.overrides, self.os);
                        let disp = if active_raw.is_empty() {
                            set_tr.shortcut_unassigned().to_owned()
                        } else {
                            format_key_display(&active_raw, self.os)
                        };
                        if !query.is_empty()
                            && !(crate::ui::contains_case_insensitive(
                                spec.title(Language::ZhCn),
                                query,
                            ) || crate::ui::contains_case_insensitive(
                                spec.title(Language::En),
                                query,
                            ) || crate::ui::contains_case_insensitive(
                                spec.desc(Language::ZhCn),
                                query,
                            ) || crate::ui::contains_case_insensitive(
                                spec.desc(Language::En),
                                query,
                            ) || crate::ui::contains_ascii_case_insensitive(spec.id, query)
                                || crate::ui::contains_case_insensitive(&disp, query))
                        {
                            continue;
                        }
                        count += 1;
                        let is_custom =
                            spec.rebindable && has_custom_override(spec.id, &self.overrides);
                        let alt = (!is_custom)
                            .then(|| spec.aliases(self.os).first().copied())
                            .flatten()
                            .map(|a| format_key_display(a, self.os));
                        rows = rows.child(
                            h_row()
                                .w_full()
                                .justify_between()
                                .gap(px(8.0))
                                .py(px(2.5))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_xs()
                                        .text_color(to_hsla(p.ink_2))
                                        .truncate()
                                        .child(spec.title(lang)),
                                )
                                .child(
                                    h_row()
                                        .flex_shrink_0()
                                        .gap(px(4.0))
                                        .child(if is_custom {
                                            kbd_chip_accent(disp, cx).into_any_element()
                                        } else {
                                            kbd_chip(disp, cx).into_any_element()
                                        })
                                        .children(alt.map(|a| {
                                            div()
                                                .text_size(px(10.5))
                                                .text_color(to_hsla(p.faint))
                                                .child(a)
                                        })),
                                ),
                        );
                    }
                }
                CheatsheetGroup::Structural => {
                    for entry in STRUCTURAL_ENTRIES {
                        let zh = (entry.label_fn)(tr_lang(Language::ZhCn).shell());
                        let en = (entry.label_fn)(tr_lang(Language::En).shell());
                        let disp = self.format_structural_keys(entry);
                        if !query.is_empty()
                            && !(crate::ui::contains_case_insensitive(zh, query)
                                || crate::ui::contains_case_insensitive(en, query)
                                || crate::ui::contains_case_insensitive(&disp, query))
                        {
                            continue;
                        }
                        count += 1;
                        rows = rows.child(
                            h_row()
                                .w_full()
                                .justify_between()
                                .gap(px(8.0))
                                .py(px(2.5))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_xs()
                                        .text_color(to_hsla(p.ink_2))
                                        .truncate()
                                        .child((entry.label_fn)(sh)),
                                )
                                .child(div().flex_shrink_0().child(kbd_chip(disp, cx))),
                        );
                    }
                }
            }

            if count == 0 {
                continue;
            }
            let heading = match group {
                CheatsheetGroup::Category(cat) => cat.label(lang),
                CheatsheetGroup::Structural => sh.shortcuts_structural_group(),
            };
            let card_border = if is_active {
                to_hsla(p.accent_line.composite_over(p.surface))
            } else {
                to_hsla(p.line.composite_over(p.surface))
            };
            cards.push(
                v_col()
                    .w_full()
                    .rounded(px(8.0))
                    .bg(to_hsla(p.surface))
                    .border_1()
                    .border_color(card_border)
                    .p(px(10.0))
                    .gap(px(6.0))
                    .child(
                        h_row()
                            .w_full()
                            .justify_between()
                            .pb(px(4.0))
                            .border_b_1()
                            .border_color(to_hsla(p.line.composite_over(p.surface)))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(to_hsla(p.ink))
                                    .child(heading),
                            )
                            .children(
                                is_active.then(|| {
                                    badge(sh.shortcuts_current_module(), Tone::Accent, cx)
                                }),
                            )
                            .children((group == CheatsheetGroup::Structural && !is_active).then(
                                || badge(sh.shortcuts_structural_fixed(), Tone::Neutral, cx),
                            )),
                    )
                    .child(rows),
            );
        }

        let body = if cards.is_empty() {
            div()
                .w_full()
                .py(px(32.0))
                .flex()
                .justify_center()
                .text_xs()
                .text_color(to_hsla(p.muted))
                .child(sh.shortcuts_empty())
                .into_any_element()
        } else {
            let mut left_col = v_col().flex_1().min_w_0().gap(px(10.0));
            let mut right_col = v_col().flex_1().min_w_0().gap(px(10.0));
            for (idx, card_el) in cards.into_iter().enumerate() {
                if idx % 2 == 0 {
                    left_col = left_col.child(card_el);
                } else {
                    right_col = right_col.child(card_el);
                }
            }
            h_row()
                .w_full()
                .items_start()
                .gap(px(10.0))
                .child(left_col)
                .child(right_col)
                .into_any_element()
        };

        card(cx)
            .key_context(contexts::SHORTCUTS_MODAL_OVERLAY)
            .w_full()
            .bg(to_hsla(p.overlay))
            .overflow_hidden()
            .child(
                h_row()
                    .w_full()
                    .justify_between()
                    .px(px(14.0))
                    .py(px(10.0))
                    .border_b_1()
                    .border_color(border_col)
                    .child(
                        h_row()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(to_hsla(p.ink))
                                    .child(sh.shortcuts_title()),
                            )
                            .children(overlay_key.map(|k| kbd_chip(SharedString::from(k), cx))),
                    )
                    .child(btn_icon("sc-ov-close", UiIcon::Close).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.dismissed.set(true);
                            cx.notify();
                        },
                    ))),
            )
            .child(
                h_row()
                    .w_full()
                    .gap(px(8.0))
                    .px(px(14.0))
                    .py(px(8.0))
                    .border_b_1()
                    .border_color(border_col)
                    .child(div().flex_1().child(search_input(&self.search_input, cx)))
                    .child(kbd_chip("Esc", cx)),
            )
            .child(
                div()
                    .id("shortcuts-overlay-scroll")
                    .w_full()
                    .max_h(px(450.0))
                    .p(px(14.0))
                    .overflow_y_scrollbar()
                    .child(body),
            )
            .child(
                h_row()
                    .w_full()
                    .justify_between()
                    .gap(px(10.0))
                    .px(px(14.0))
                    .py(px(10.0))
                    .border_t_1()
                    .border_color(border_col)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(11.0))
                            .text_color(to_hsla(p.faint))
                            .truncate()
                            .child(sh.shortcuts_footer_note()),
                    )
                    .child(
                        h_row()
                            .gap(px(8.0))
                            .child(
                                btn_secondary("sc-ov-customize", sh.shortcuts_customize_btn())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.open_settings_shortcuts.set(true);
                                        cx.notify();
                                    })),
                            )
                            .child(btn_primary("sc-ov-done", c.close()).on_click(cx.listener(
                                |this, _, _, cx| {
                                    this.dismissed.set(true);
                                    cx.notify();
                                },
                            ))),
                    ),
            )
    }
}
