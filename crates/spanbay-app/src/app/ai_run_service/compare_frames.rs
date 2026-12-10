//! Live frames of a compare run: the partial replies the table shows while rows stream.
//!
//! Single responsibility: turn the frames each row's call reads into `RowFrames` events, one
//! shared rate limit per compare. Frames of every row wait in one batcher; once per window
//! (`1/30 s`, the window of `AiRunEvent::Frames`) the batcher releases one batch per row that has
//! pending frames. The window clock is a parameter of the pure [`FrameBatcher`], so tests drive
//! it without wall time; [`LiveFrames`] supplies the real clock, a ticker for held-back tails and
//! the final flush a row runs before its `RowDone`.

use std::collections::BTreeMap;
use std::convert::Infallible;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use spanbay_base::cancel::CancelToken;
use spanbay_llm::llm::ai_run::AiRunEvent;
use spanbay_llm::llm::capture_record::CapturedFrame;
use spanbay_model::events::{COALESCE_WINDOW, EventSink};

use super::compare::AiCompareEvent;

/// The frames one row gained, in order.
type Batch = (usize, Vec<CapturedFrame>);

/// Pending frames per row and the time of the last release: pure, the caller passes `now`.
#[derive(Debug)]
pub(super) struct FrameBatcher {
    window: Duration,
    last_release: Option<Instant>,
    pending: BTreeMap<usize, Vec<CapturedFrame>>,
}

impl FrameBatcher {
    pub(super) fn new(window: Duration) -> Self {
        Self {
            window,
            last_release: None,
            pending: BTreeMap::new(),
        }
    }

    /// Adds `items` to `row`; returns what is ready now. The first frames after a quiet period
    /// go out at once, later ones wait for the window to pass.
    pub(super) fn push(
        &mut self,
        row: usize,
        items: Vec<CapturedFrame>,
        now: Instant,
    ) -> Vec<Batch> {
        self.pending.entry(row).or_default().extend(items);
        self.poll(now)
    }

    /// Every row's pending frames, once the window since the last release has passed.
    pub(super) fn poll(&mut self, now: Instant) -> Vec<Batch> {
        let due = self
            .last_release
            .is_none_or(|last| now.saturating_duration_since(last) >= self.window);
        if self.pending.is_empty() || !due {
            return Vec::new();
        }
        self.last_release = Some(now);
        std::mem::take(&mut self.pending).into_iter().collect()
    }

    /// Takes `row`'s pending frames regardless of the window (the end of the row).
    pub(super) fn take_row(&mut self, row: usize) -> Option<Vec<CapturedFrame>> {
        self.pending.remove(&row)
    }

    /// Drops every buffered frame once the sink is known to be closed.
    pub(super) fn clear(&mut self) {
        self.pending.clear();
    }
}

/// The compare run's frame relay: one batcher behind a lock, events go out under that lock so a
/// row's `RowFrames` can never overtake the events around them. Once the sink closes, the run's
/// cancellation token fires so active and queued model calls stop instead of running in the
/// background.
pub(super) struct LiveFrames<'a> {
    sink: &'a dyn EventSink<AiCompareEvent>,
    cancel: &'a CancelToken,
    closed: AtomicBool,
    batcher: Mutex<FrameBatcher>,
}

impl<'a> LiveFrames<'a> {
    pub(super) fn new(sink: &'a dyn EventSink<AiCompareEvent>, cancel: &'a CancelToken) -> Self {
        Self {
            sink,
            cancel,
            closed: AtomicBool::new(false),
            batcher: Mutex::new(FrameBatcher::new(COALESCE_WINDOW)),
        }
    }

    fn batcher(&self) -> MutexGuard<'_, FrameBatcher> {
        self.batcher.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn is_closed(&self) -> bool {
        if self.closed.load(Ordering::Acquire) {
            return true;
        }
        if self.sink.is_gone() {
            self.mark_closed();
            return true;
        }
        false
    }

    fn mark_closed(&self) {
        self.closed.store(true, Ordering::Release);
        self.cancel.cancel();
    }

    /// Sends one compare event. Returns `false` and cancels the run once the sink closes.
    pub(super) fn emit_event(&self, event: AiCompareEvent) -> bool {
        if self.is_closed() {
            return false;
        }
        if !self.sink.emit(event) {
            self.mark_closed();
            return false;
        }
        true
    }

    fn emit(&self, batches: Vec<Batch>) -> bool {
        if self.is_closed() {
            return false;
        }
        for (index, items) in batches {
            if !self.sink.emit(AiCompareEvent::RowFrames { index, items }) {
                self.mark_closed();
                return false;
            }
        }
        true
    }

    /// The sink the call of row `index` reports its frames to.
    pub(super) fn row_sink(&self, index: usize, cancel: CancelToken) -> RowSink<'_, 'a> {
        RowSink {
            frames: self,
            index,
            cancel,
        }
    }

    /// Sends everything `row` still holds; call it before the row's `RowDone`.
    pub(super) fn finish_row(&self, row: usize) {
        let mut batcher = self.batcher();
        if let Some(items) = batcher.take_row(row)
            && !self.emit_event(AiCompareEvent::RowFrames { index: row, items })
        {
            batcher.clear();
        }
    }

    /// Releases held-back frames once a window has passed, for as long as it is polled; never
    /// completes (race it against the rows).
    pub(super) async fn pump(&self) -> Infallible {
        if !self.sink.is_active() {
            std::future::pending::<()>().await;
        }
        let mut ticker = tokio::time::interval(COALESCE_WINDOW);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            ticker.tick().await;
            let closed = {
                let mut batcher = self.batcher();
                if self.is_closed() {
                    batcher.clear();
                    true
                } else {
                    let ready = batcher.poll(Instant::now());
                    if self.emit(ready) {
                        false
                    } else {
                        batcher.clear();
                        true
                    }
                }
            };
            if closed {
                std::future::pending::<()>().await;
            }
        }
    }
}

/// One row's view of [`LiveFrames`]: it takes the `Frames` events of the row's run.
pub(super) struct RowSink<'f, 'a> {
    frames: &'f LiveFrames<'a>,
    index: usize,
    cancel: CancelToken,
}

impl EventSink<AiRunEvent> for RowSink<'_, '_> {
    fn emit(&self, event: AiRunEvent) -> bool {
        if self.frames.is_closed() {
            self.cancel.cancel();
            return false;
        }
        if let AiRunEvent::Frames { items } = event {
            let mut batcher = self.frames.batcher();
            let ready = batcher.push(self.index, items, Instant::now());
            if !self.frames.emit(ready) {
                batcher.clear();
                self.cancel.cancel();
                return false;
            }
        }
        true
    }

    fn is_gone(&self) -> bool {
        self.frames.is_closed()
    }

    fn is_active(&self) -> bool {
        !self.frames.is_closed() && self.frames.sink.is_active()
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;

    fn frame(index: u32) -> CapturedFrame {
        CapturedFrame {
            index,
            t_ms: u64::from(index),
            event: "message".to_owned(),
            data: format!("d{index}"),
        }
    }

    fn at(base: Instant, ms: u64) -> Instant {
        base + Duration::from_millis(ms)
    }

    #[test]
    fn three_fast_rows_get_at_most_one_batch_per_row_and_window_and_keep_the_tail() {
        let base = Instant::now();
        let window = Duration::from_millis(33);
        let mut batcher = FrameBatcher::new(window);
        let mut seen: [Vec<Vec<CapturedFrame>>; 3] = Default::default();
        let mut total = [0_u32; 3];
        // One frame per row per millisecond for 200 ms, polled with the same synthetic clock.
        for ms in 0..200_u64 {
            for (row, count) in total.iter_mut().enumerate() {
                *count += 1;
                let ready = batcher.push(row, vec![frame(*count)], at(base, ms));
                for (index, items) in ready {
                    seen[index].push(items);
                }
            }
        }
        // 200 ms span: windows start at 0, 33, 66, 99, 132, 165, 198 at the latest.
        let windows = 200 / 33 + 1;
        for batches in &seen {
            assert!(
                batches.len() <= windows && batches.len() >= 5,
                "{} batches",
                batches.len()
            );
        }
        // The tail is still pending; the final flush of a row hands it over.
        for (row, batches) in seen.iter_mut().enumerate() {
            let tail = batcher.take_row(row).unwrap();
            assert!(!tail.is_empty());
            batches.push(tail);
            let indexes: Vec<u32> = batches.iter().flatten().map(|f| f.index).collect();
            assert_eq!(indexes, (1..=total[row]).collect::<Vec<_>>(), "row {row}");
            assert!(batcher.take_row(row).is_none());
        }
    }

    #[test]
    fn held_back_frames_are_released_by_a_poll_after_the_window() {
        let base = Instant::now();
        let mut batcher = FrameBatcher::new(Duration::from_millis(33));
        assert_eq!(batcher.push(0, vec![frame(1)], base).len(), 1);
        assert!(batcher.push(0, vec![frame(2)], at(base, 10)).is_empty());
        assert!(batcher.push(1, vec![frame(1)], at(base, 20)).is_empty());
        assert!(batcher.poll(at(base, 32)).is_empty());
        let ready = batcher.poll(at(base, 33));
        assert_eq!(
            ready
                .iter()
                .map(|(row, items)| (*row, items.len()))
                .collect::<Vec<_>>(),
            [(0, 1), (1, 1)]
        );
        assert!(batcher.poll(at(base, 90)).is_empty(), "nothing pending");
    }

    #[test]
    fn row_sink_returns_false_and_cancels_when_sink_closes() {
        let all = CancelToken::new();
        let row = CancelToken::new();
        let sink = |_event: AiCompareEvent| false;
        let frames = LiveFrames::new(&sink, &all);
        let row_sink = frames.row_sink(0, row.clone());
        assert!(!row_sink.emit(AiRunEvent::Frames {
            items: vec![frame(1)],
        }));
        assert!(all.is_cancelled());
        assert!(row.is_cancelled());
        assert!(row_sink.is_gone());
        assert!(!row_sink.is_active());
        assert!(!row_sink.emit(AiRunEvent::Frames {
            items: vec![frame(2)],
        }));
    }
}
