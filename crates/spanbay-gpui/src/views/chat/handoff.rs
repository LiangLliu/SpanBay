//! "Ask agent" hand-off into the composer.
//!
//! Single responsibility: hold the handed-over object as a removable context chip and build the
//! [`ContextRef`] other modules hand over. The object is sent as a message context with
//! `ContextUse::AskAgent`, so the core redacts it, reveals hidden characters and fences it as
//! external data; it never becomes message text (and so never counts as a host the user named).

use gpui_kit::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use spanbay_desktop::core::agent::dto::{ContextField, ContextRef};

use crate::ui::{Tone, UiIcon, btn_icon, h_row, icon_xs, palette, text_tooltip, to_hsla};

use super::ChatView;

/// An object handed over by "Ask agent", waiting in the composer until the message is sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HandoffContext {
    /// What the chip says.
    pub label: String,
    /// What the core renders into the message.
    pub reference: ContextRef,
}

/// A context of named facts plus an optional raw exchange (response body, reply text) for an
/// object the store does not keep under an id the core can read back.
#[must_use]
pub fn facts_context(
    label: &str,
    facts: &[(&str, String)],
    exchange: Option<String>,
) -> ContextRef {
    ContextRef::Gateway {
        label: label.to_owned(),
        fields: facts
            .iter()
            .map(|(name, value)| ContextField {
                name: (*name).to_owned(),
                value: value.clone(),
            })
            .collect(),
        exchange: exchange.filter(|text| !text.is_empty()),
    }
}

impl ChatView {
    /// Opens the hand-off in the composer: `prompt` as editable text, `context` as a chip. Nothing
    /// is sent until the user sends.
    pub fn accept_handoff(
        &mut self,
        label: String,
        prompt: &str,
        context: ContextRef,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let prev_sid = self.thread.session_id.clone();
        if !prev_sid.is_empty() && (!self.thread.messages.is_empty() || self.is_run_active()) {
            self.save_composer_draft_for(&prev_sid, cx);
            self.reset_session_view(String::new(), None, cx);
        }
        self.pending_draft_sync = None;
        self.editing_queue_id = None;
        self.triggers.editing_queue_prior_draft = None;
        self.triggers.pending_chip_meta_upgrade = false;
        self.triggers.pending_synthetic_chip_fold = false;
        self.composer
            .update(cx, |c, cx| c.set_value(prompt, window, cx));
        self.status_msg = Some((
            Tone::Accent,
            crate::ui::tr(cx).chat().act_context_attached(&label),
        ));
        self.handoff_context = Some(HandoffContext {
            label,
            reference: context,
        });
        cx.notify();
    }
}

/// The hand-off chip above the composer, if there is one.
pub(super) fn render_handoff_chip(
    view: &ChatView,
    cx: &mut Context<ChatView>,
) -> Option<AnyElement> {
    let handoff = view.handoff_context.as_ref()?;
    let p = palette(cx);
    let ch = crate::ui::tr(cx).chat();
    Some(
        h_row()
            .id("chat-handoff-chip")
            .gap(px(4.0))
            .px(px(6.0))
            .py(px(2.0))
            .rounded(px(6.0))
            .bg(to_hsla(p.accent_soft))
            .tooltip(text_tooltip(ch.composer_handoff_context_tip()))
            .child(icon_xs(UiIcon::Shield))
            .child(
                div()
                    .text_xs()
                    .text_color(to_hsla(p.accent_ink))
                    .child(SharedString::from(handoff.label.clone())),
            )
            .child(
                btn_icon("chat-handoff-rm", UiIcon::Close)
                    .tooltip(ch.composer_remove_context())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.handoff_context = None;
                        cx.notify();
                    })),
            )
            .into_any_element(),
    )
}
