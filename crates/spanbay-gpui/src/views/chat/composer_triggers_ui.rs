//! Rendering layer for AI Chat composer `/` and `@` trigger autocomplete popup,
//! inline atomic chip styling, hover tooltips, capture-phase key routing, and footer `/` button.

use gpui_kit::{
    AnyElement, App, ClipboardItem, Context, InteractiveElement as _, IntoElement, KeyDownEvent,
    ParentElement as _, SharedString, Styled as _, div,
};
use spanbay_desktop::state::{
    ComposerChipMeta, FILE_INLINE_LIMIT_BYTES, SYNTHETIC_CHIP_SENTINEL, TriggerKind,
    format_composer_copy_text, format_kib, parse_at_query,
};

use crate::app::actions::CloseOverlay;
use crate::ui::{
    Backspace, ChipVisualKind, Copy, Cut, Enter, Escape, IndentInline, MoveDown, MoveUp, Paste,
    TriggerRowProps, UiIcon, borderless_multiline_with_tokens, chip_tooltip_overlay,
    inline_chip_element, measure_element_bounds, pill_btn, textarea_has_selection,
    textarea_is_composing, textarea_replace_utf8_range, trigger_category_crumb_bar,
    trigger_empty_state, trigger_folder_crumb_bar, trigger_group_header, trigger_loading_bar,
    trigger_no_dir_banner, trigger_popup_frame, trigger_popup_row,
};

use super::ChatView;
use super::composer_triggers_rank::object_group_header;
use super::composer_triggers_tokens::{format_chip_file_tooltip_path, snapshot_composer_tokens};
/// and capture-phase keyboard routing for the trigger autocomplete popup.
pub fn render_composer_textarea_with_triggers(
    view: &ChatView,
    cx: &mut Context<ChatView>,
) -> impl IntoElement {
    let chat_for_hover = cx.entity().clone();
    let textarea = borderless_multiline_with_tokens(
        &view.composer,
        |tok_ctx, _, cx| {
            let label = tok_ctx.token().label().clone();
            let Some(meta) = ComposerChipMeta::from_token_id(tok_ctx.token().id()) else {
                return inline_chip_element(
                    tok_ctx,
                    ChipVisualKind::Object,
                    None,
                    None,
                    label,
                    None,
                    cx,
                );
            };
            match &meta {
                ComposerChipMeta::Skill { .. } => inline_chip_element(
                    tok_ctx,
                    ChipVisualKind::Skill,
                    Some(UiIcon::Sparkles),
                    None,
                    label,
                    None,
                    cx,
                ),
                ComposerChipMeta::File { .. } => inline_chip_element(
                    tok_ctx,
                    ChipVisualKind::File,
                    Some(UiIcon::FileCode),
                    None,
                    label,
                    meta.range_suffix().map(SharedString::from),
                    cx,
                ),
                ComposerChipMeta::Folder { .. } => inline_chip_element(
                    tok_ctx,
                    ChipVisualKind::Folder,
                    Some(UiIcon::Folder),
                    None,
                    label,
                    None,
                    cx,
                ),
                ComposerChipMeta::Request { method, .. } => inline_chip_element(
                    tok_ctx,
                    ChipVisualKind::Request,
                    None,
                    Some(method.as_str()),
                    label,
                    None,
                    cx,
                ),
                ComposerChipMeta::History { .. } => inline_chip_element(
                    tok_ctx,
                    ChipVisualKind::Object,
                    Some(UiIcon::History),
                    None,
                    label,
                    None,
                    cx,
                ),
                ComposerChipMeta::Environment { .. } => inline_chip_element(
                    tok_ctx,
                    ChipVisualKind::Object,
                    Some(UiIcon::Layers),
                    None,
                    label,
                    None,
                    cx,
                ),
                ComposerChipMeta::Flow { .. } => inline_chip_element(
                    tok_ctx,
                    ChipVisualKind::Object,
                    Some(UiIcon::Workflow),
                    None,
                    label,
                    None,
                    cx,
                ),
                ComposerChipMeta::MockServer { .. } => inline_chip_element(
                    tok_ctx,
                    ChipVisualKind::Object,
                    Some(UiIcon::Server),
                    None,
                    label,
                    None,
                    cx,
                ),
                ComposerChipMeta::ChatSession { .. } => inline_chip_element(
                    tok_ctx,
                    ChipVisualKind::Object,
                    Some(UiIcon::Chat),
                    None,
                    label,
                    None,
                    cx,
                ),
            }
        },
        move |ev, _, cx| {
            let tok_id = ev.token().id().to_string();
            let range = ev.range();
            let meta = ComposerChipMeta::from_token_id(&tok_id);
            let bounds = ev.bounds();
            let hovered = ev.is_hovered();
            chat_for_hover.update(cx, |this, cx| {
                if hovered {
                    if let Some(m) = meta {
                        this.triggers.hovered_chip = Some((tok_id, range, m, bounds));
                        cx.notify();
                    }
                } else if this.triggers.hovered_chip.as_ref().is_some_and(
                    |(cur_id, cur_range, _, _)| cur_id == &tok_id && cur_range == &range,
                ) {
                    // Only clear if the leaving token is still the active hovered chip, preventing
                    // flicker when moving directly between adjacent chips.
                    this.triggers.hovered_chip = None;
                    cx.notify();
                }
            });
        },
    );

    // Capture-phase key routing sits directly around the textarea so Enter/Tab/↑/↓/⌃N/⌃P/Esc
    // are intercepted BEFORE TextareaState runs send/caret-move/indent/escape.
    div()
        .w_full()
        .capture_action(cx.listener(|this, _: &MoveDown, window, cx| {
            if this.triggers.is_open()
                && !textarea_is_composing(&this.composer, window, cx)
                && !this.triggers.flat_actions.is_empty()
            {
                this.move_trigger_selection(1, cx);
                cx.stop_propagation();
            }
        }))
        .capture_action(cx.listener(|this, _: &MoveUp, window, cx| {
            if this.triggers.is_open()
                && !textarea_is_composing(&this.composer, window, cx)
                && !this.triggers.flat_actions.is_empty()
            {
                this.move_trigger_selection(-1, cx);
                cx.stop_propagation();
            }
        }))
        .capture_action(cx.listener(|this, _: &CloseOverlay, window, cx| {
            // During IME composition, never stop propagation so Escape still reaches the textarea/IME
            // (AppShell's CloseOverlay handler also yields during composition without closing overlays).
            if textarea_is_composing(&this.composer, window, cx) {
                return;
            }
            if this.triggers.is_open() {
                this.close_trigger_popup(true, cx);
                cx.stop_propagation();
            }
        }))
        .capture_action(cx.listener(|this, _: &Escape, window, cx| {
            if textarea_is_composing(&this.composer, window, cx) {
                this.triggers.ime_escape_consumed = true;
                return;
            }
            if this.triggers.is_open() {
                this.close_trigger_popup(true, cx);
                cx.stop_propagation();
            }
        }))
        .on_action(cx.listener(|this, _: &Escape, _, cx| {
            if this.triggers.ime_escape_consumed {
                this.triggers.ime_escape_consumed = false;
                // Consume after TextareaState::escape() unmarked IME so outer Sheets stay open.
                return;
            }
            cx.propagate();
        }))
        .capture_action(cx.listener(|this, _: &Backspace, window, cx| {
            if this.triggers.is_open()
                && this.triggers.cat_filter.is_some()
                && !textarea_is_composing(&this.composer, window, cx)
                && this
                    .triggers
                    .active
                    .as_ref()
                    .is_some_and(|a| a.query.is_empty())
            {
                this.exit_category_filter(cx);
                cx.stop_propagation();
            }
        }))
        .capture_action(cx.listener(|this, _: &IndentInline, window, cx| {
            if this.triggers.is_open()
                && !textarea_is_composing(&this.composer, window, cx)
                && !this.triggers.flat_actions.is_empty()
            {
                let pick = this.triggers.active_idx.unwrap_or(0);
                this.apply_trigger_selection(pick, true, window, cx);
                cx.stop_propagation();
            }
        }))
        .capture_action(cx.listener(|this, action: &Enter, window, cx| {
            if !this.triggers.is_open()
                || action.shift
                || action.secondary
                || textarea_is_composing(&this.composer, window, cx)
            {
                return;
            }
            if let Some(active_idx) = this.triggers.active_idx {
                this.apply_trigger_selection(active_idx, false, window, cx);
                cx.stop_propagation();
            } else {
                // Weak or no match: close popup and let Enter send as normal.
                this.close_trigger_popup(false, cx);
            }
        }))
        .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
            if !this.triggers.is_open()
                || this.triggers.flat_actions.is_empty()
                || textarea_is_composing(&this.composer, window, cx)
            {
                return;
            }
            let ks = &ev.keystroke;
            if ks.modifiers.control && !ks.modifiers.platform && !ks.modifiers.alt {
                if ks.key.eq_ignore_ascii_case("n") {
                    this.move_trigger_selection(1, cx);
                    cx.stop_propagation();
                } else if ks.key.eq_ignore_ascii_case("p") {
                    this.move_trigger_selection(-1, cx);
                    cx.stop_propagation();
                }
            }
        }))
        .capture_action(cx.listener(|this, _: &Copy, _, cx| {
            let sel = this.composer.read(cx).selected_range();
            if sel.is_empty()
                || !this
                    .composer
                    .read(cx)
                    .value()
                    .contains(SYNTHETIC_CHIP_SENTINEL)
            {
                return;
            }
            let content = this.composer.read(cx).content();
            let tokens = snapshot_composer_tokens(&content);
            if let Some(clean) = format_composer_copy_text(content.text(), &tokens, sel) {
                cx.write_to_clipboard(ClipboardItem::new_string(clean));
                cx.stop_propagation();
            }
        }))
        .capture_action(cx.listener(|this, _: &Cut, window, cx| {
            let sel = this.composer.read(cx).selected_range();
            if sel.is_empty()
                || !this
                    .composer
                    .read(cx)
                    .value()
                    .contains(SYNTHETIC_CHIP_SENTINEL)
            {
                return;
            }
            let content = this.composer.read(cx).content();
            let tokens = snapshot_composer_tokens(&content);
            if let Some(clean) = format_composer_copy_text(content.text(), &tokens, sel.clone()) {
                cx.write_to_clipboard(ClipboardItem::new_string(clean));
                textarea_replace_utf8_range(&this.composer, sel, "", window, cx);
                cx.stop_propagation();
            }
        }))
        .capture_action(cx.listener(|this, _: &Paste, window, cx| {
            if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text())
                && text.contains(SYNTHETIC_CHIP_SENTINEL)
            {
                let clean = text.replace(SYNTHETIC_CHIP_SENTINEL, "");
                if !clean.is_empty() || textarea_has_selection(&this.composer, cx) {
                    this.composer
                        .update(cx, |c, cx| c.replace(clean, window, cx));
                }
                cx.stop_propagation();
            }
        }))
        .child(textarea)
}

/// Wraps the composer card with a prepaint bounds probe so the trigger popup aligns flush above it.
pub fn wrap_composer_card_for_triggers(
    view: &ChatView,
    card_inner: gpui_kit::Div,
    has_dock_tray: bool,
    cx: &mut Context<ChatView>,
) -> impl IntoElement {
    let mut wrapped = card_inner;
    if let Some(popup) = render_trigger_popup(view, has_dock_tray, cx) {
        wrapped = wrapped.child(popup);
    }
    if let Some(tooltip) = render_hovered_chip_tooltip(view, cx) {
        wrapped = wrapped.child(tooltip);
    }
    measure_element_bounds(wrapped, view.triggers.composer_bounds.clone())
}

/// Footer `/ 技能` button: inserts `/` and opens the unified `/` trigger menu.
pub fn render_slash_trigger_button(
    view: &ChatView,
    cx: &mut Context<ChatView>,
) -> impl IntoElement {
    let ch = crate::ui::tr(cx).chat();
    let active = view
        .triggers
        .active
        .as_ref()
        .is_some_and(|t| t.kind == TriggerKind::Slash);
    pill_btn(
        "chat-skills-trigger",
        ch.composer_popovers_skills(),
        None,
        active,
    )
    .on_click(cx.listener(|this, _, window, cx| {
        this.insert_slash_from_button(window, cx);
    }))
}

fn render_trigger_popup(
    view: &ChatView,
    has_dock_tray: bool,
    cx: &mut Context<ChatView>,
) -> Option<AnyElement> {
    let active = view.triggers.active.as_ref()?;
    let ch = crate::ui::tr(cx).chat();
    let dir_bound = view.bound_workspace_dir().is_some();

    let loading_bar = (active.kind == TriggerKind::At && view.triggers.loading_shown)
        .then(|| trigger_loading_bar(ch.triggers_loading().into(), cx).into_any_element());

    let parsed_at = (active.kind == TriggerKind::At).then(|| parse_at_query(&active.query));
    let crumb_bar = if active.kind == TriggerKind::At
        && let Some(cat) = view.triggers.cat_filter
    {
        let on_back = cx.listener(|this, _, _, cx| {
            this.exit_category_filter(cx);
        });
        Some(
            trigger_category_crumb_bar(
                ch.triggers_cat_back().into(),
                object_group_header(cat, cx).into(),
                ch.triggers_cat_crumb_hint().into(),
                on_back,
                cx,
            )
            .into_any_element(),
        )
    } else {
        parsed_at
            .as_ref()
            .filter(|p| dir_bound && p.dir_prefix.is_some())
            .map(|_| {
                trigger_folder_crumb_bar(
                    SharedString::from(format!("@{}", active.query)),
                    ch.triggers_folder_crumb_hint().into(),
                    cx,
                )
                .into_any_element()
            })
    };

    let mut list_children: Vec<AnyElement> = Vec::new();
    if active.kind == TriggerKind::At && !dir_bound {
        let on_bind = cx.listener(|this, _, _, cx| {
            this.close_trigger_popup(false, cx);
            this.pick_bound_folder(cx);
        });
        list_children.push(
            trigger_no_dir_banner(
                ch.triggers_no_dir_text().into(),
                ch.triggers_no_dir_btn().into(),
                on_bind,
                cx,
            )
            .into_any_element(),
        );
    }

    if view.triggers.groups.is_empty()
        && !(active.kind == TriggerKind::At && view.triggers.search_in_flight)
    {
        if active.kind == TriggerKind::At
            && active.query.trim().is_empty()
            && let Some(cat) = view.triggers.cat_filter
        {
            let cat_name = object_group_header(cat, cx);
            list_children.push(
                trigger_empty_state(
                    ch.triggers_cat_empty(&cat_name).into(),
                    ch.triggers_cat_crumb_hint().into(),
                    cx,
                )
                .into_any_element(),
            );
        } else {
            let full_query = format!("{}{}", active.kind.as_char(), active.query);
            let sub = match active.kind {
                TriggerKind::Slash => ch.triggers_no_match_slash_sub(),
                TriggerKind::At => ch.triggers_no_match_at_sub(),
            };
            list_children.push(
                trigger_empty_state(ch.triggers_no_match(&full_query).into(), sub.into(), cx)
                    .into_any_element(),
            );
        }
    } else {
        let mut flat_ix = 0usize;
        for group in &view.triggers.groups {
            list_children.push(
                trigger_group_header(group.header.clone().into(), group.rows.len(), cx)
                    .into_any_element(),
            );
            for row in &group.rows {
                let row_ix = flat_ix;
                flat_ix += 1;
                let is_active = view.triggers.active_idx == Some(row_ix);
                let on_select = cx.listener(move |this, _, window, cx| {
                    this.apply_trigger_selection(row_ix, false, window, cx);
                });
                let on_hover = cx.listener(move |this, hovered: &bool, _, cx| {
                    if *hovered && this.triggers.active_idx != Some(row_ix) {
                        this.triggers.active_idx = Some(row_ix);
                        this.triggers.selection_pinned_by_user = true;
                        cx.notify();
                    }
                });
                list_children.push(trigger_popup_row(
                    TriggerRowProps {
                        id: SharedString::from(format!("ct-row-{row_ix}-{}", row.id_key)).into(),
                        active: is_active,
                        glyph: row.glyph,
                        http_method: row.http_method.as_deref(),
                        name: &row.name,
                        highlight_indices: &row.highlight_indices,
                        name_mono: row.name_mono,
                        range_suffix: row.range_suffix.as_deref(),
                        secondary: &row.secondary,
                        secondary_mono: row.secondary_mono,
                        badge: row.badge.clone().into(),
                    },
                    on_select,
                    on_hover,
                    cx,
                ));
            }
        }
    }

    let weak_note = (!view.triggers.flat_actions.is_empty() && view.triggers.active_idx.is_none())
        .then(|| SharedString::from(ch.triggers_weak_note()));

    let composer_bounds = view.triggers.composer_bounds.get();
    let on_dismiss_out = cx.listener(move |this, ev: &gpui_kit::MouseDownEvent, _, cx| {
        if !this.triggers.composer_bounds.get().contains(&ev.position) {
            this.close_trigger_popup(false, cx);
        }
    });

    Some(trigger_popup_frame(
        composer_bounds,
        has_dock_tray,
        &view.triggers.scroll_handle,
        loading_bar,
        crumb_bar,
        list_children,
        ch.triggers_hint().into(),
        weak_note,
        on_dismiss_out,
        cx,
    ))
}

fn render_hovered_chip_tooltip(view: &ChatView, cx: &App) -> Option<AnyElement> {
    // Never render a chip tooltip above an open trigger autocomplete popup.
    if view.triggers.is_open() {
        return None;
    }
    let (_, _, meta, bounds) = view.triggers.hovered_chip.as_ref()?;
    let ch = crate::ui::tr(cx).chat();
    let (primary, secondary) = match meta {
        ComposerChipMeta::File {
            path,
            line_start,
            line_end,
            bytes,
        } => {
            let full = format_chip_file_tooltip_path(path, *line_start, *line_end);
            let (over, note) = match *bytes {
                Some(b) if b > FILE_INLINE_LIMIT_BYTES => (
                    Some(true),
                    format!("{} · {}", format_kib(b), ch.triggers_tip_file_path_only()),
                ),
                Some(b) => (
                    Some(false),
                    format!("{} · {}", format_kib(b), ch.triggers_tip_file_inline()),
                ),
                None => (None, ch.triggers_tip_file_unknown_size().to_owned()),
            };
            (full, Some((SharedString::from(note), over)))
        }
        ComposerChipMeta::Folder { path } => {
            let full = match view.bound_workspace_dir() {
                Some(dir) => format!(
                    "{}/{}/",
                    dir.trim_end_matches('/'),
                    path.trim_end_matches('/')
                ),
                None => format!("{}/", path.trim_end_matches('/')),
            };
            (
                full,
                Some((SharedString::from(ch.triggers_tip_folder()), None)),
            )
        }
        ComposerChipMeta::Skill { name, description } => {
            let sub = if description.is_empty() {
                ch.triggers_tip_skill_fallback().to_owned()
            } else {
                description.clone()
            };
            (format!("/{name}"), Some((SharedString::from(sub), None)))
        }
        ComposerChipMeta::Request {
            method,
            name,
            detail,
            ..
        } => {
            let title = if method.is_empty() {
                name.clone()
            } else {
                format!("{} {name}", method.to_ascii_uppercase())
            };
            let sub = if detail.is_empty() {
                ch.triggers_tip_object_fallback().to_owned()
            } else {
                detail.clone()
            };
            (title, Some((SharedString::from(sub), None)))
        }
        ComposerChipMeta::History { name, detail, .. }
        | ComposerChipMeta::Environment { name, detail, .. }
        | ComposerChipMeta::Flow { name, detail, .. }
        | ComposerChipMeta::MockServer { name, detail, .. }
        | ComposerChipMeta::ChatSession { name, detail, .. } => {
            let sub = if detail.is_empty() {
                ch.triggers_tip_object_fallback().to_owned()
            } else {
                detail.clone()
            };
            (name.clone(), Some((SharedString::from(sub), None)))
        }
    };
    Some(chip_tooltip_overlay(*bounds, primary.into(), secondary, cx))
}
