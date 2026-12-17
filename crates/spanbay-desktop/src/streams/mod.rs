//! Framework-agnostic core event stream adapters and Tokio-timed delta coalescing.
//!
//! Typed in-process Rust channels with zero-copy forwarding:
//! dropping the consumer [`StreamReceiver`] closes the channel and causes `EventSink::is_gone()`
//! to immediately return `true`, so core producers reap gone subscribers automatically.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use spanbay_core::model::agent::{AgentEnvelope, AgentEvent};
use spanbay_core::model::events::{EventSink, StreamCoalescer};
use tokio::runtime::Handle;
use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};
use tokio::task::JoinHandle;
use tokio::time::Instant as TokioInstant;

/// Waits before each retry after an agent subscription fails or its stream ends.
pub const AGENT_RESUBSCRIBE_DELAYS: [Duration; 3] = [
    Duration::from_secs(1),
    Duration::from_secs(3),
    Duration::from_secs(9),
];
/// After the retries are spent (the stream is marked degraded), the next attempt waits this long.
pub const AGENT_RESUBSCRIBE_BACKOFF: Duration = Duration::from_secs(60);
/// Unread events a consumer may fall behind by. Past it the stream closes (`is_gone()` turns
/// `true`, `recv` returns `None`), so a stalled UI costs bounded memory and re-reads its snapshot
/// when it resubscribes instead of the producer queueing without limit.
pub const STREAM_BACKLOG_MAX: usize = 65_536;

/// Unread-event accounting shared by one [`ChannelSink`] family and its [`StreamReceiver`].
struct Backlog {
    queued: AtomicUsize,
    overflowed: AtomicBool,
    /// Unread events allowed before the stream closes.
    max: usize,
}

impl Backlog {
    fn new(max: usize) -> Arc<Self> {
        Arc::new(Self {
            queued: AtomicUsize::new(0),
            overflowed: AtomicBool::new(false),
            max,
        })
    }
}

/// Drop-guard that aborts an in-flight Tokio [`JoinHandle`] if the outer UI task is cancelled,
/// ensuring stream receivers drop immediately and upstream [`EventSink::is_gone`] becomes `true`.
pub struct AbortOnDrop<T>(Option<JoinHandle<T>>);

impl<T> AbortOnDrop<T> {
    #[must_use]
    pub fn new(handle: JoinHandle<T>) -> Self {
        Self(Some(handle))
    }

    /// Awaits the inner Tokio task, returning `None` if cancelled/panicked; dropping this future
    /// mid-await immediately aborts the Tokio task.
    pub async fn wait(mut self) -> Option<T> {
        let out = match self.0.as_mut() {
            Some(join) => join.await.ok(),
            None => None,
        };
        self.0 = None;
        out
    }
}

impl<T> Drop for AbortOnDrop<T> {
    fn drop(&mut self) {
        if let Some(handle) = self.0.take() {
            handle.abort();
        }
    }
}

/// Consumer side of an in-process typed core stream.
pub struct StreamReceiver<E> {
    rx: UnboundedReceiver<E>,
    backlog: Arc<Backlog>,
}

impl<E> StreamReceiver<E> {
    /// Awaits the next event, or `None` when the producer finishes or closes, or the consumer
    /// fell [`STREAM_BACKLOG_MAX`] events behind.
    pub async fn recv(&mut self) -> Option<E> {
        if self.backlog.overflowed.load(Ordering::Acquire) {
            return None;
        }
        let event = self.rx.recv().await?;
        self.backlog.queued.fetch_sub(1, Ordering::AcqRel);
        Some(event)
    }

    /// Awaits the first event and greedily drains any immediately queued siblings up to `max_batch`.
    pub async fn recv_batch(&mut self, max_batch: usize) -> Option<Vec<E>> {
        let batch = self.take_batch(max_batch).await?;
        self.backlog.queued.fetch_sub(batch.len(), Ordering::AcqRel);
        Some(batch)
    }

    async fn take_batch(&mut self, max_batch: usize) -> Option<Vec<E>> {
        if self.backlog.overflowed.load(Ordering::Acquire) {
            return None;
        }
        let first = self.rx.recv().await?;
        let mut batch = Vec::with_capacity(max_batch.min(32));
        batch.push(first);
        while batch.len() < max_batch {
            match self.rx.try_recv() {
                Ok(ev) => batch.push(ev),
                Err(_) => break,
            }
        }
        Some(batch)
    }
}

/// Zero-copy [`EventSink`] forwarding typed events directly into a Tokio unbounded channel.
#[derive(Clone)]
pub struct ChannelSink<E> {
    tx: UnboundedSender<E>,
    backlog: Arc<Backlog>,
}

impl<E: Send + 'static> ChannelSink<E> {
    /// Creates a connected `(sink, receiver)` pair that closes past [`STREAM_BACKLOG_MAX`]
    /// unread events.
    #[must_use]
    pub fn pair() -> (Self, StreamReceiver<E>) {
        Self::pair_with_backlog(STREAM_BACKLOG_MAX)
    }

    /// A pair with no backlog limit, for the host's own services (dock, notifications) that
    /// subscribe once and could not recover from a closed stream. Their handlers only compare
    /// small snapshots, so they never fall far behind.
    #[must_use]
    pub fn unbounded_pair() -> (Self, StreamReceiver<E>) {
        Self::pair_with_backlog(usize::MAX)
    }

    fn pair_with_backlog(max: usize) -> (Self, StreamReceiver<E>) {
        let (tx, rx) = mpsc::unbounded_channel();
        let backlog = Backlog::new(max);
        (
            Self {
                tx,
                backlog: Arc::clone(&backlog),
            },
            StreamReceiver { rx, backlog },
        )
    }
}

impl<E: Send + 'static> EventSink<E> for ChannelSink<E> {
    fn emit(&self, event: E) -> bool {
        let backlog = &self.backlog;
        if backlog.overflowed.load(Ordering::Acquire) {
            return false;
        }
        if backlog.queued.fetch_add(1, Ordering::AcqRel) >= backlog.max {
            backlog.queued.fetch_sub(1, Ordering::AcqRel);
            backlog.overflowed.store(true, Ordering::Release);
            return false;
        }
        if self.tx.send(event).is_err() {
            backlog.queued.fetch_sub(1, Ordering::AcqRel);
            return false;
        }
        true
    }

    fn is_gone(&self) -> bool {
        self.tx.is_closed() || self.backlog.overflowed.load(Ordering::Acquire)
    }
}

/// Creates an `Arc<dyn EventSink<E>>` paired with its typed [`StreamReceiver`].
#[must_use]
pub fn channel_sink<E: Send + 'static>() -> (Arc<dyn EventSink<E>>, StreamReceiver<E>) {
    let (sink, rx) = ChannelSink::pair();
    (Arc::new(sink), rx)
}

/// Concrete coalescing sink type for agent streams (exposes [`CoalescingSink::with_bypass`] so
/// resync snapshots never straddle a held-back coalesced delta).
pub type AgentStreamSink = CoalescingSink<AgentEnvelope, ChannelSink<AgentEnvelope>>;

/// Creates a coalescing [`AgentStreamSink`] using Tokio timers (zero parked OS threads) paired
/// with its [`StreamReceiver`].
#[must_use]
pub fn coalesced_agent_sink(
    tokio: Handle,
) -> (Arc<AgentStreamSink>, StreamReceiver<AgentEnvelope>) {
    let (raw_sink, rx) = ChannelSink::pair();
    let coalesced = CoalescingSink::new(raw_sink, tokio, is_agent_delta, merge_agent_delta);
    (Arc::new(coalesced), rx)
}

/// Delivers at most one merged delta per core `COALESCE_WINDOW` (~33 ms) to `S`, and any other
/// event immediately after flushing held-back deltas.
pub struct CoalescingSink<E, S> {
    shared: Arc<Shared<E, S>>,
}

struct Shared<E, S> {
    out: S,
    tokio: Handle,
    state: Mutex<State<E>>,
}

struct State<E> {
    coalescer: StreamCoalescer<E>,
    timer_armed: bool,
    closed: bool,
    bypass_depth: usize,
}

impl<E, S> Clone for CoalescingSink<E, S> {
    fn clone(&self) -> Self {
        Self {
            shared: Arc::clone(&self.shared),
        }
    }
}

impl<E: Send + 'static, S: EventSink<E> + 'static> CoalescingSink<E, S> {
    pub fn new(
        out: S,
        tokio: Handle,
        is_delta: fn(&E) -> bool,
        merge: fn(&mut E, E) -> Result<(), E>,
    ) -> Self {
        Self {
            shared: Arc::new(Shared {
                out,
                tokio,
                state: Mutex::new(State {
                    coalescer: StreamCoalescer::new(is_delta, merge),
                    timer_armed: false,
                    closed: false,
                    bypass_depth: 0,
                }),
            }),
        }
    }

    fn lock(&self) -> MutexGuard<'_, State<E>> {
        self.shared
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn deliver(&self, state: &mut State<E>, events: impl IntoIterator<Item = E>) {
        for event in events {
            if !self.shared.out.emit(event) {
                state.closed = true;
                return;
            }
        }
    }

    /// Runs `f` while flushing any pending coalesced delta beforehand and bypassing coalescing for
    /// any deltas emitted during `f`, so a snapshot taken inside `f` can never land mid-envelope.
    pub fn with_bypass<R>(&self, f: impl FnOnce() -> R) -> R {
        {
            let mut state = self.lock();
            if !state.closed {
                let pending = state.coalescer.flush();
                self.deliver(&mut state, pending);
            }
            state.bypass_depth += 1;
        }
        struct Guard<'a, E, S>(&'a CoalescingSink<E, S>);
        impl<E, S> Drop for Guard<'_, E, S> {
            fn drop(&mut self) {
                let mut state = self
                    .0
                    .shared
                    .state
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                state.bypass_depth = state.bypass_depth.saturating_sub(1);
            }
        }
        let _guard = Guard(self);
        f()
    }

    pub fn push_at(&self, event: E, now: Instant) -> bool {
        let mut state = self.lock();
        if state.closed {
            return false;
        }
        if state.bypass_depth > 0 {
            let pending = state.coalescer.flush();
            self.deliver(&mut state, pending);
            if !state.closed {
                self.deliver(&mut state, std::iter::once(event));
            }
            return !state.closed;
        }
        let ready = state.coalescer.push(event, now);
        self.deliver(&mut state, ready);
        !state.closed
    }

    pub fn poll_at(&self, now: Instant) -> Option<Instant> {
        let mut state = self.lock();
        let due = state.coalescer.poll(now);
        self.deliver(&mut state, due);
        let next = if state.closed {
            None
        } else {
            state.coalescer.next_deadline()
        };
        state.timer_armed = next.is_some();
        next
    }

    fn arm_timer(&self) {
        let deadline = {
            let mut state = self.lock();
            if state.timer_armed || state.closed {
                return;
            }
            let Some(deadline) = state.coalescer.next_deadline() else {
                return;
            };
            state.timer_armed = true;
            deadline
        };
        let sink = self.clone();
        self.shared.tokio.spawn(async move {
            let mut next = Some(deadline);
            while let Some(at) = next {
                tokio::time::sleep_until(TokioInstant::from_std(at)).await;
                next = sink.poll_at(Instant::now());
            }
        });
    }
}

impl<E: Send + 'static, S: EventSink<E> + 'static> EventSink<E> for CoalescingSink<E, S> {
    fn emit(&self, event: E) -> bool {
        let alive = self.push_at(event, Instant::now());
        if alive {
            self.arm_timer();
        }
        alive
    }

    fn is_gone(&self) -> bool {
        self.shared.out.is_gone()
    }
}

/// Whether `envelope` carries a mergeable agent fragment (text, reasoning, tool args/output).
#[must_use]
pub fn is_agent_delta(envelope: &AgentEnvelope) -> bool {
    is_delta_event(&envelope.event)
}

fn is_delta_event(event: &AgentEvent) -> bool {
    match event {
        AgentEvent::TextDelta { .. }
        | AgentEvent::ReasoningDelta { .. }
        | AgentEvent::ToolOutputDelta { .. }
        | AgentEvent::ToolCallArgsDelta { .. } => true,
        AgentEvent::SubagentEvent { event, .. } => is_delta_event(event),
        _ => false,
    }
}

/// Appends `next` to `prev` when both continue the same fragment stream of the same run.
#[expect(
    clippy::result_large_err,
    reason = "returns the unmerged AgentEnvelope by value so callers avoid heap reallocation"
)]
pub fn merge_agent_delta(
    prev: &mut AgentEnvelope,
    next: AgentEnvelope,
) -> Result<(), AgentEnvelope> {
    if prev.run_id != next.run_id || next.first_seq != prev.seq.saturating_add(1) {
        return Err(next);
    }
    let AgentEnvelope {
        seq,
        first_seq,
        ts_ms,
        run_id,
        event,
    } = next;
    match merge_event(&mut prev.event, event) {
        Ok(()) => {
            prev.seq = seq;
            prev.ts_ms = ts_ms;
            Ok(())
        }
        Err(event) => Err(AgentEnvelope {
            seq,
            first_seq,
            ts_ms,
            run_id,
            event,
        }),
    }
}

#[expect(
    clippy::result_large_err,
    reason = "returns the unmerged AgentEvent by value so callers avoid heap reallocation"
)]
fn merge_event(prev: &mut AgentEvent, next: AgentEvent) -> Result<(), AgentEvent> {
    match (prev, next) {
        (AgentEvent::TextDelta { text: a }, AgentEvent::TextDelta { text: b })
        | (AgentEvent::ReasoningDelta { text: a }, AgentEvent::ReasoningDelta { text: b }) => {
            a.push_str(&b);
            Ok(())
        }
        (
            AgentEvent::ToolCallArgsDelta {
                call_id: a_id,
                arguments: a,
            },
            AgentEvent::ToolCallArgsDelta {
                call_id: b_id,
                arguments: b,
            },
        ) if *a_id == b_id => {
            a.push_str(&b);
            Ok(())
        }
        (
            AgentEvent::ToolOutputDelta {
                call_id: a_id,
                stream: a_stream,
                text: a,
            },
            AgentEvent::ToolOutputDelta {
                call_id: b_id,
                stream: b_stream,
                text: b,
            },
        ) if *a_id == b_id && *a_stream == b_stream => {
            a.push_str(&b);
            Ok(())
        }
        (
            AgentEvent::SubagentEvent {
                parent_call_id: a_parent,
                child_run_id: a_child,
                event: a,
            },
            AgentEvent::SubagentEvent {
                parent_call_id: b_parent,
                child_run_id: b_child,
                event: b,
            },
        ) if *a_parent == b_parent && *a_child == b_child => {
            merge_event(a, *b).map_err(|b| AgentEvent::SubagentEvent {
                parent_call_id: b_parent,
                child_run_id: b_child,
                event: Box::new(b),
            })
        }
        (_, next) => Err(next),
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use spanbay_core::model::events::COALESCE_WINDOW;

    use super::*;

    impl<E> StreamReceiver<E> {
        fn drain_ready(&mut self, max_batch: usize) -> Vec<E> {
            let mut batch = Vec::new();
            while batch.len() < max_batch {
                match self.rx.try_recv() {
                    Ok(ev) => batch.push(ev),
                    Err(_) => break,
                }
            }
            batch
        }
    }

    fn text(seq: u64, value: &str) -> AgentEnvelope {
        AgentEnvelope {
            seq,
            first_seq: seq,
            ts_ms: i64::try_from(seq).unwrap() * 10,
            run_id: "run_1".into(),
            event: AgentEvent::TextDelta {
                text: value.to_owned(),
            },
        }
    }

    #[tokio::test]
    async fn channel_sink_reports_is_gone_immediately_on_receiver_drop() {
        let (sink, rx) = channel_sink::<u32>();
        assert!(!sink.is_gone());
        assert!(sink.emit(1));
        drop(rx);
        assert!(sink.is_gone());
        assert!(!sink.emit(2));
    }

    #[tokio::test]
    async fn a_stalled_consumer_closes_the_stream_at_the_backlog_cap() {
        let (sink, mut rx) = channel_sink::<usize>();
        for n in 0..STREAM_BACKLOG_MAX {
            assert!(sink.emit(n));
        }
        assert!(
            !sink.emit(STREAM_BACKLOG_MAX),
            "the cap refuses the next event"
        );
        assert!(sink.is_gone(), "the producer reaps the subscriber");
        assert_eq!(rx.recv().await, None, "the consumer sees the stream end");
    }

    #[tokio::test]
    async fn an_unbounded_service_stream_stays_open_past_the_cap() {
        let (sink, mut rx) = ChannelSink::<usize>::unbounded_pair();
        for n in 0..=STREAM_BACKLOG_MAX {
            assert!(sink.emit(n));
        }
        assert!(!sink.is_gone());
        assert_eq!(rx.recv().await, Some(0));
    }

    #[tokio::test]
    async fn a_consumer_that_keeps_up_never_hits_the_cap() {
        let (sink, mut rx) = channel_sink::<usize>();
        for n in 0..STREAM_BACKLOG_MAX * 2 {
            assert!(sink.emit(n));
            assert_eq!(rx.recv_batch(4).await, Some(vec![n]));
        }
        assert!(!sink.is_gone());
    }

    #[tokio::test]
    async fn coalescing_sink_merges_burst_and_preserves_order() {
        let (raw, mut rx) = ChannelSink::pair();
        let sink = CoalescingSink::new(raw, Handle::current(), is_agent_delta, merge_agent_delta);
        let start = Instant::now();
        assert!(sink.push_at(text(1, "a"), start));
        assert!(sink.push_at(text(2, "b"), start + Duration::from_millis(1)));
        assert!(sink.push_at(text(3, "c"), start + Duration::from_millis(2)));
        assert_eq!(sink.poll_at(start + COALESCE_WINDOW), None);

        let batch = rx.drain_ready(16);
        assert_eq!(batch.len(), 2);
        match &batch[0].event {
            AgentEvent::TextDelta { text } => assert_eq!(text, "a"),
            other => panic!("unexpected: {other:?}"),
        }
        match &batch[1].event {
            AgentEvent::TextDelta { text } => assert_eq!(text, "bc"),
            other => panic!("unexpected: {other:?}"),
        }
        assert_eq!((batch[1].first_seq, batch[1].seq), (2, 3));
    }

    #[test]
    fn merge_agent_delta_refuses_non_contiguous_sequences() {
        let mut prev = text(2, "a");
        let skipped = text(4, "b");
        let err = merge_agent_delta(&mut prev, skipped).unwrap_err();
        assert_eq!(err.seq, 4);
        assert_eq!(prev.seq, 2);
    }

    #[tokio::test]
    async fn coalescing_sink_bypass_flushes_pending_and_delivers_unmerged() {
        let (raw, mut rx) = ChannelSink::pair();
        let sink = CoalescingSink::new(raw, Handle::current(), is_agent_delta, merge_agent_delta);
        let start = Instant::now();
        assert!(sink.push_at(text(1, "a"), start));
        assert!(sink.push_at(text(2, "b"), start + Duration::from_millis(1)));
        // seq 2 is held by coalescer until bypass flushes it and delivers seq 3 unmerged.
        sink.with_bypass(|| {
            assert!(sink.push_at(text(3, "c"), start + Duration::from_millis(2)));
        });
        let batch = rx.drain_ready(16);
        let spans: Vec<(u64, u64)> = batch.iter().map(|e| (e.first_seq, e.seq)).collect();
        assert_eq!(spans, [(1, 1), (2, 2), (3, 3)]);
    }
}
