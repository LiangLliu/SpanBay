//! Replay controls for the Usage call-detail sheet (start/stop, live stream, stale-start cleanup).

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use gpui_kit::Context;
use spanbay_desktop::core::app::{
    AppState, ReplayStarted, llm_log_replay_cancel_impl, llm_log_replay_impl,
};
use spanbay_desktop::core::llm::gateway::replay::{ReplayEvent, ReplayMode};
use spanbay_desktop::i18n::Tr;
use spanbay_desktop::streams::channel_sink;

use crate::bridge::{runtime, subscribe_stream_into};
use crate::ui::Tone;

use super::call_drawer::CallDetailSheet;

/// Immediately cancels a freshly started replay when the sheet was stopped or dropped while
/// `llm_log_replay_impl` was still running on the blocking pool.
fn retain_if_current_replay(
    state: &AppState,
    seq_ref: &AtomicU64,
    expected_seq: u64,
    started: ReplayStarted,
) -> Option<ReplayStarted> {
    if seq_ref.load(Ordering::Acquire) != expected_seq {
        llm_log_replay_cancel_impl(state, &started.replay_id);
        return None;
    }
    Some(started)
}

impl Drop for CallDetailSheet {
    fn drop(&mut self) {
        self.replay_seq.fetch_add(1, Ordering::AcqRel);
        self.replay_task = None;
        if let Some(rid) = self.replay_id.take() {
            llm_log_replay_cancel_impl(&self.state_ref, &rid);
        }
    }
}

impl CallDetailSheet {
    pub(super) fn start_replay(
        &mut self,
        mode: ReplayMode,
        confirm_redacted: bool,
        cx: &mut Context<Self>,
    ) {
        if self.replay_starting || self.replay_id.is_some() {
            return;
        }
        if self.detail.replay.needs_confirmation && !confirm_redacted {
            self.confirm_redacted_replay = Some(mode);
            cx.notify();
            return;
        }
        self.confirm_redacted_replay = None;
        self.replay_output.clear();
        self.replay_starting = true;
        let seq = self
            .replay_seq
            .fetch_add(1, Ordering::AcqRel)
            .wrapping_add(1);
        let seq_ref = Arc::clone(&self.replay_seq);
        let log_id = self.detail.entry.id;
        let (sink, rx) = channel_sink::<ReplayEvent>();
        // `llm_log_replay_impl` requires a Tokio runtime (`Handle::try_current`) and reads SQLite;
        // run it on Tokio's blocking pool rather than the GPUI main thread.
        self.pending_tasks.spawn_blocking(
            cx,
            move |state| {
                let started = llm_log_replay_impl(state, log_id, mode, confirm_redacted, sink)?;
                let current = retain_if_current_replay(state, &seq_ref, seq, started);
                Ok::<_, spanbay_desktop::core::error::AppError>(current.map(|s| (s, rx)))
            },
            move |this, res, cx| {
                if this.replay_seq.load(Ordering::Acquire) != seq {
                    if let Ok(Some((started, _))) = res {
                        llm_log_replay_cancel_impl(runtime(cx).state(), &started.replay_id);
                    }
                    return;
                }
                this.replay_starting = false;
                match res {
                    Ok(Some((started, rx))) => {
                        this.replay_id = Some(started.replay_id);
                        let task = subscribe_stream_into(cx, rx, 16, |this, events, cx| {
                            for ev in events {
                                match ev {
                                    ReplayEvent::Frames { text } => {
                                        this.replay_output.push_str(&text);
                                    }
                                    ReplayEvent::Done { new_log_id } => {
                                        this.replay_id = None;
                                        let u = Tr(this.lang).usage();
                                        this.status_note = Some((
                                            Tone::Success,
                                            match new_log_id {
                                                Some(id) => u.usage_drawer_replay_done_log(id),
                                                None => u.usage_drawer_replay_done().to_owned(),
                                            },
                                        ));
                                        this.host.notify_changed(cx);
                                    }
                                }
                            }
                            cx.notify();
                        });
                        this.replay_task = Some(task);
                    }
                    Ok(None) => {}
                    Err(e) => {
                        this.status_note = Some((Tone::Danger, e.message().to_owned()));
                    }
                }
                cx.notify();
            },
        );
        cx.notify();
    }

    pub(super) fn stop_replay(&mut self, cx: &mut Context<Self>) {
        self.replay_seq.fetch_add(1, Ordering::AcqRel);
        self.replay_starting = false;
        self.replay_task = None;
        if let Some(rid) = self.replay_id.take() {
            llm_log_replay_cancel_impl(runtime(cx).state(), &rid);
        }
        cx.notify();
    }
}

#[cfg(test)]
mod replay_cancel_tests {
    use std::sync::atomic::AtomicU64;

    use spanbay_desktop::core::app::ReplayStarted;
    use spanbay_desktop::runtime::DesktopRuntime;

    use super::retain_if_current_replay;

    #[test]
    fn stale_blocking_replay_start_cancels_immediately_without_ui_callback() {
        let rt = DesktopRuntime::open_in_memory().unwrap();
        let state = rt.state();
        let guard = state.cancellations.register(Some("rp-stale-1")).unwrap();
        let seq = AtomicU64::new(2);
        let started = ReplayStarted {
            replay_id: "rp-stale-1".to_owned(),
            new_log_id: None,
        };

        // Simulate sheet stopped/dropped (seq moved from 1 -> 2) before blocking start returned.
        let kept = retain_if_current_replay(state, &seq, 1, started);
        assert!(kept.is_none());
        assert!(
            guard.token().is_cancelled(),
            "stale blocking start must cancel replay token immediately"
        );
    }

    #[test]
    fn current_blocking_replay_start_keeps_token_alive() {
        let rt = DesktopRuntime::open_in_memory().unwrap();
        let state = rt.state();
        let guard = state.cancellations.register(Some("rp-live-1")).unwrap();
        let seq = AtomicU64::new(3);
        let started = ReplayStarted {
            replay_id: "rp-live-1".to_owned(),
            new_log_id: None,
        };

        let kept = retain_if_current_replay(state, &seq, 3, started);
        assert_eq!(kept.map(|s| s.replay_id).as_deref(), Some("rp-live-1"));
        assert!(!guard.token().is_cancelled());
    }
}

#[cfg(all(test, feature = "test-support"))]
mod replay_drop_tests {
    use std::sync::Arc;
    use std::sync::atomic::Ordering;

    use gpui_kit::{AppContext as _, TestAppContext};
    use spanbay_desktop::core::app::{LogDetailDto, settings_get_impl};
    use spanbay_desktop::runtime::DesktopRuntime;
    use spanbay_desktop::theme::PaletteId;

    use crate::bridge::CoreBridge;
    use crate::ui::apply_palette;
    use crate::views::usage::UsageView;
    use crate::views::usage::call_drawer::{CallDetailHost, CallDetailSheet};

    #[gpui_kit::test]
    fn dropping_sheet_increments_seq_and_cancels_active_replay(cx: &mut TestAppContext) {
        cx.background_executor.allow_parking();
        let rt = Arc::new(DesktopRuntime::open_in_memory().unwrap());
        let guard = rt
            .state()
            .cancellations
            .register(Some("rp-drop-1"))
            .unwrap();
        let settings = settings_get_impl(rt.state());
        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(CoreBridge::new(Arc::clone(&rt)));
            apply_palette(PaletteId::Slate, false, &settings.appearance, cx);
        });
        let seq_handle = {
            let (sheet, visual) = cx.add_window_view(|window, cx| {
                let usage = cx.new(|cx| UsageView::new(window, cx));
                let detail: LogDetailDto = serde_json::from_value(serde_json::json!({
                    "entry": {
                        "id": 1,
                        "ts_ms": 0,
                        "protocol_in": "openai_chat",
                        "source": "gateway",
                        "requested_model": "gpt-4o",
                        "status": 200,
                        "outcome": "success",
                        "stream": false,
                        "latency_ms": 10,
                        "translated": false
                    },
                    "curl_gateway": { "available": false, "warnings": [], "needs_confirmation": false },
                    "curl_upstream": { "available": false, "warnings": [], "needs_confirmation": false },
                    "replay": { "available": false, "warnings": [], "needs_confirmation": false }
                }))
                .expect("minimal LogDetailDto");
                let mut sheet =
                    CallDetailSheet::new(CallDetailHost::Usage(usage), detail, window, cx);
                sheet.replay_id = Some("rp-drop-1".to_owned());
                sheet
            });
            let seq = visual.update(|_, cx| Arc::clone(&sheet.read(cx).replay_seq));
            // Closing the window and dropping our handle releases the sheet entity on flush.
            visual.update(|window, _| window.remove_window());
            drop(sheet);
            cx.update(|_| {});
            cx.run_until_parked();
            seq
        };
        assert!(
            seq_handle.load(Ordering::Acquire) >= 1,
            "Drop must bump shared replay_seq"
        );
        assert!(
            guard.token().is_cancelled(),
            "Drop must cancel active replay_id via AppState"
        );
    }
}
