//! Clearing stored gateway request/response captures from Gateway › Access.

use gpui_kit::Context;
use spanbay_desktop::core::app::data_clear_captured_bodies;

use crate::ui::Tone;

use super::GatewayView;

impl GatewayView {
    pub fn clear_captured_bodies(&mut self, cx: &mut Context<Self>) {
        if self.clearing_captures {
            return;
        }
        self.confirm_clear_captures = false;
        self.clearing_captures = true;
        cx.notify();
        self.track_async(
            cx,
            |state| async move { data_clear_captured_bodies(&state).await },
            move |this, res, cx| {
                this.clearing_captures = false;
                match res {
                    Ok(report) => {
                        let freed =
                            crate::views::settings::state_inputs::format_bytes(report.freed_bytes);
                        this.status_msg = Some((
                            Tone::Success,
                            crate::ui::tr(cx)
                                .settings()
                                .actions_data_cleared_captured_bodies(report.removed, freed),
                        ));
                        this.reload_all(cx);
                    }
                    Err(err) => {
                        this.status_msg = Some((Tone::Danger, err.message().to_owned()));
                    }
                }
                cx.notify();
            },
        );
    }
}
