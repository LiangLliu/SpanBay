//! Read state of a module's list (design §6): nothing while the first read runs, an error
//! placeholder with Retry and copyable details when it never succeeded, and a "may be outdated"
//! banner over the kept data when a later refresh fails. Empty is drawn only after a read
//! succeeded, so a failure never looks like an empty workspace.

use gpui_kit::{
    AnyElement, App, ClickEvent, IntoElement as _, ParentElement as _, Styled as _, Window,
};

use crate::ui::{
    Tone, UiIcon, alert_banner, btn_ghost, btn_primary, btn_secondary, empty_state_with_actions,
    h_row, icon_xs,
};

/// Whether a list was ever read and the error of the latest read.
#[derive(Debug, Default, Clone)]
pub struct LoadState {
    loaded: bool,
    error: Option<String>,
}

impl LoadState {
    /// The latest read succeeded.
    pub fn succeeded(&mut self) {
        self.loaded = true;
        self.error = None;
    }

    /// The latest read failed with `message`; data from an earlier read stays.
    pub fn failed(&mut self, message: impl Into<String>) {
        self.error = Some(message.into());
    }

    /// Back to "never read" (workspace switch).
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// At least one read succeeded, so an empty list is a fact.
    #[must_use]
    pub const fn is_loaded(&self) -> bool {
        self.loaded
    }

    /// The error of a first read that never succeeded.
    #[must_use]
    pub fn first_load_error(&self) -> Option<&str> {
        self.error.as_deref().filter(|_| !self.loaded)
    }

    /// The error of a refresh that failed over data still shown.
    #[must_use]
    pub fn stale_error(&self) -> Option<&str> {
        self.error.as_deref().filter(|_| self.loaded)
    }
}

/// Full-size placeholder for a first read that failed: what failed, why, Retry and Copy details.
pub fn load_error_panel(
    id: &'static str,
    title: &'static str,
    detail: &str,
    on_retry: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> AnyElement {
    let common = crate::ui::tr(cx).common();
    let copy_text = detail.to_owned();
    let actions = h_row()
        .gap_2()
        .child(
            btn_primary((id, 0_usize), common.retry())
                .icon(icon_xs(UiIcon::RotateCcw))
                .on_click(on_retry),
        )
        .child(
            btn_ghost((id, 1_usize), common.load_copy_detail())
                .icon(icon_xs(UiIcon::Copy))
                .on_click(move |_, _, cx| {
                    let msg = crate::ui::tr(cx).common().copied();
                    crate::ui::copy_with_feedback(&copy_text, msg, cx);
                }),
        );
    empty_state_with_actions(
        UiIcon::CircleAlert,
        title,
        detail.to_owned(),
        Some(actions.into_any_element()),
        cx,
    )
    .into_any_element()
}

/// Banner over data kept from an earlier read whose refresh failed.
pub fn stale_banner(
    id: &'static str,
    detail: &str,
    on_retry: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> AnyElement {
    let common = crate::ui::tr(cx).common();
    alert_banner(
        Tone::Warning,
        format!("{} · {detail}", common.load_stale()),
        Some(
            btn_secondary(id, common.retry())
                .on_click(on_retry)
                .into_any_element(),
        ),
        cx,
    )
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::LoadState;

    #[test]
    fn a_failure_is_first_load_until_a_read_succeeds_then_stale() {
        let mut state = LoadState::default();
        state.failed("db locked");
        assert_eq!(state.first_load_error(), Some("db locked"));
        assert_eq!(state.stale_error(), None);
        assert!(!state.is_loaded());
        state.succeeded();
        assert_eq!(state.first_load_error(), None);
        state.failed("db locked");
        assert_eq!(state.stale_error(), Some("db locked"));
        assert_eq!(state.first_load_error(), None);
    }
}
