//! Push-style events from long-running core operations, independent of any UI framework.
//!
//! Single responsibility: define how the core tells a shell about progress while an operation is
//! still running. A shell passes an [`EventSink`] (a plain trait object or closure, e.g. one that
//! forwards to a channel, a WebSocket or a terminal) and receives typed event enums; the
//! core never learns what is on the other side.

use std::{
    collections::VecDeque,
    sync::{Arc, Condvar, Mutex, PoisonError},
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};

use spanbay_base::{error::AppError, time::now_ms};

use crate::{
    items::{MockCallbackResult, MockTransactionLog},
    runner_item::RunnerItem,
};

/// Receives events of type `E` from the core.
pub trait EventSink<E>: Send + Sync {
    /// Delivers one event. Returns `false` when the consumer is gone for good (closed channel,
    /// dropped subscriber): the producer then stops sending to this sink.
    fn emit(&self, event: E) -> bool;

    /// Whether the consumer is known to be gone without sending anything to it. Lets a hub free
    /// the slot of a subscriber it has not emitted to since (a closure sink cannot tell).
    fn is_gone(&self) -> bool {
        false
    }

    /// False for sinks that discard every event, so producers can skip building them.
    fn is_active(&self) -> bool {
        true
    }
}

impl<E, F> EventSink<E> for F
where
    F: Fn(E) -> bool + Send + Sync,
{
    fn emit(&self, event: E) -> bool {
        self(event)
    }
}

/// A sink that drops every event, for callers that only want the final result.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoEvents;

impl<E> EventSink<E> for NoEvents {
    fn emit(&self, _event: E) -> bool {
        true
    }

    fn is_active(&self) -> bool {
        false
    }
}

/// Progress of a collection run.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum RunnerEvent {
    /// One request finished (successfully or not); events arrive in execution order.
    ItemCompleted { item: RunnerItem },
}

/// A change in a running mock server's request log.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum MockLogEvent {
    /// Every request served and recorded since the previous event of this stream, oldest
    /// first. A stream emits at most one batch per 33 ms window, so a 1,000 req/s
    /// burst reaches the UI as about 30 events carrying all rows.
    Batch { entries: Vec<MockTransactionLog> },
    /// A callback fired by the response of row `log_id` finished (or was dropped); the row in
    /// the server's log carries the same result.
    Callback {
        log_id: String,
        result: MockCallbackResult,
    },
}

/// An event with its position in one stream, so a late or reconnecting subscriber can resume
/// without gaps or duplicates.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Sequenced<E> {
    /// Monotonic position, starting at 1 for the first event of the hub.
    pub seq: u64,
    /// When the event was emitted, in Unix milliseconds.
    pub ts_ms: i64,
    /// The position of the first event folded into this one by the replay ring; `None` for an
    /// event that stands alone (every live delivery). A folded replay slot covers
    /// `first_seq..=seq`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_seq: Option<u64>,
    /// The event itself.
    pub event: E,
}

/// A registered subscriber of an [`EventHub`] and the first sequence number eligible for live
/// delivery (earlier events were already replayed or intentionally skipped on registration).
struct Subscriber<E> {
    id: u64,
    min_seq: u64,
    sink: Arc<dyn EventSink<Sequenced<E>>>,
}

/// One target copied out of [`HubState::subscribers`] for out-of-lock delivery.
type DeliveryTarget<E> = (u64, Arc<dyn EventSink<Sequenced<E>>>);

/// One slot of the replay ring: an event, or adjacent mergeable events folded into one. A folded
/// slot covers sequence numbers `first_seq..=envelope.seq` and carries the last one.
struct RingEntry<E> {
    first_seq: u64,
    bytes: usize,
    envelope: Sequenced<E>,
}

/// The mutable part of an [`EventHub`].
struct HubState<E> {
    next_seq: u64,
    ring: VecDeque<RingEntry<E>>,
    ring_bytes: usize,
    emits_since_compaction: usize,
    bytes_since_compaction: usize,
    #[cfg(test)]
    compactions: usize,
    max_events: usize,
    max_bytes: usize,
    size_of: fn(&E) -> usize,
    merge: Option<fn(&mut E, &E, bool) -> bool>,
    max_subscribers: usize,
    next_subscription: u64,
    subscribers: Vec<Subscriber<E>>,
    /// Committed envelopes awaiting serialized out-of-lock delivery.
    pending_delivery: VecDeque<Sequenced<E>>,
    /// The thread delivering events, if any. Other emitters wait instead of building a backlog.
    draining: Option<std::thread::ThreadId>,
    /// Scratch target buffer reused across deliveries to avoid per-emit Vec allocation.
    deliver_buf: Vec<DeliveryTarget<E>>,
}

impl<E> HubState<E> {
    fn over_limit(&self) -> bool {
        self.ring.len() > self.max_events || self.ring_bytes > self.max_bytes
    }

    /// Appends `envelope` to the ring, then folds old mergeable events and finally evicts the
    /// oldest until the event and byte limits hold.
    fn remember(&mut self, envelope: Sequenced<E>, bytes: usize) {
        self.ring_bytes += bytes;
        self.ring.push_back(RingEntry {
            first_seq: envelope.seq,
            bytes,
            envelope,
        });
        self.emits_since_compaction += 1;
        self.bytes_since_compaction = self.bytes_since_compaction.saturating_add(bytes);
        let event_pressure =
            self.ring.len() > self.max_events && self.emits_since_compaction > self.ring.len() / 4;
        let byte_pressure = self.ring_bytes > self.max_bytes
            && (self.bytes_since_compaction > self.max_bytes / 4
                || self.emits_since_compaction > self.ring.len() / 4);
        if event_pressure || byte_pressure {
            // Under byte pressure only shrinking folds may change the replay spans.
            self.compact(!event_pressure);
        }
        while self.over_limit() {
            let Some(oldest) = self.ring.pop_front() else {
                break;
            };
            self.ring_bytes = self.ring_bytes.saturating_sub(oldest.bytes);
        }
    }

    /// Folds adjacent mergeable events in the older half of the ring; the newest half stays
    /// unfolded so a client that reconnects with a recent `from_seq` can still resume. When
    /// `shrink_bytes_only` is set, a merge is kept only when it reduces byte usage.
    fn compact(&mut self, shrink_bytes_only: bool) {
        self.emits_since_compaction = 0;
        self.bytes_since_compaction = 0;
        #[cfg(test)]
        {
            self.compactions += 1;
        }
        let Some(merge) = self.merge else { return };
        let take = self.ring.len() / 2;
        if take < 2 {
            return;
        }
        let mut folded: Vec<RingEntry<E>> = Vec::with_capacity(take);
        for entry in self.ring.drain(..take) {
            if let Some(prev) = folded.last_mut()
                && merge(
                    &mut prev.envelope.event,
                    &entry.envelope.event,
                    shrink_bytes_only,
                )
            {
                prev.envelope.first_seq = Some(prev.first_seq);
                prev.envelope.seq = entry.envelope.seq;
                prev.envelope.ts_ms = entry.envelope.ts_ms;
                prev.bytes = (self.size_of)(&prev.envelope.event);
                continue;
            }
            folded.push(entry);
        }
        for entry in folded.into_iter().rev() {
            self.ring.push_front(entry);
        }
        self.ring_bytes = self.ring.iter().map(|entry| entry.bytes).sum();
    }
}

/// A broadcast hub: numbers every event, keeps the newest ones in a bounded ring and delivers to
/// any number of subscribers, replaying the ring to a late one.
///
/// Event numbering, optional companion commits ([`EventHub::emit_with`]), and replay-ring updates
/// happen inside the hub's commit lock in strict sequence order. Live delivery to external sinks
/// happens outside the hub and companion locks, serialized in sequence order. Concurrent emitters
/// wait for delivery; an emit from a sink callback is queued until the current delivery finishes.
/// Sinks should remain non-blocking (for example, a channel send). `subscribe` replay still holds
/// the hub lock to stay atomic with registration.
pub struct EventHub<E: Clone + Send + Sync + 'static> {
    state: Mutex<HubState<E>>,
    delivery_finished: Condvar,
    /// The same estimator as [`HubState::size_of`], callable without the lock.
    size_of: fn(&E) -> usize,
}

/// Resets [`HubState::draining`] if an external sink panics while the hub lock is released.
struct DrainGuard<'a, E: Clone + Send + Sync + 'static> {
    hub: &'a EventHub<E>,
    active: bool,
}

impl<E: Clone + Send + Sync + 'static> Drop for DrainGuard<'_, E> {
    fn drop(&mut self) {
        if self.active {
            let mut state = self.hub.lock();
            state.draining = None;
            self.hub.delivery_finished.notify_all();
        }
    }
}

impl<E: Clone + Send + Sync + 'static> EventHub<E> {
    /// A hub serving at most `max_subscribers` sinks and remembering the last `ring_capacity`
    /// events (no byte limit, no folding).
    #[must_use]
    pub fn new(max_subscribers: usize, ring_capacity: usize) -> Self {
        Self::with_limits(max_subscribers, ring_capacity, usize::MAX, |_| 0, None)
    }

    /// A hub whose replay ring holds at most `ring_events` events and about `ring_bytes` bytes
    /// (`size_of` estimates one event). When a limit is exceeded, adjacent events that `merge`
    /// accepts in the older half of the ring are folded first (`merge(prev, next, shrink_only)`
    /// appends `next` to `prev` and returns `true`, or returns `false` and leaves `prev`
    /// untouched; when `shrink_only` is `true`, only folds that shrink byte usage may return
    /// `true`), then the oldest events are evicted.
    /// A folded replay event carries the sequence number of the last event it absorbed and, in
    /// [`Sequenced::first_seq`], the first one, so a replay can skip numbers without looking like
    /// a loss. A subscriber resuming from a number *inside* a folded span gets
    /// [`AppError::Conflict`] (it cannot be split) and must reload persisted state.
    #[must_use]
    pub fn with_limits(
        max_subscribers: usize,
        ring_events: usize,
        ring_bytes: usize,
        size_of: fn(&E) -> usize,
        merge: Option<fn(&mut E, &E, bool) -> bool>,
    ) -> Self {
        Self {
            delivery_finished: Condvar::new(),
            size_of,
            state: Mutex::new(HubState {
                next_seq: 1,
                ring: VecDeque::new(),
                ring_bytes: 0,
                emits_since_compaction: 0,
                bytes_since_compaction: 0,
                #[cfg(test)]
                compactions: 0,
                max_events: ring_events,
                max_bytes: ring_bytes,
                size_of,
                merge,
                max_subscribers,
                next_subscription: 1,
                subscribers: Vec::new(),
                pending_delivery: VecDeque::new(),
                draining: None,
                deliver_buf: Vec::new(),
            }),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HubState<E>> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Numbers `event`, remembers it and delivers it to every subscriber (dropping those whose
    /// consumer is gone). Returns its sequence number.
    pub fn emit(&self, event: E) -> u64 {
        self.emit_with(event, |_, _| {})
    }

    /// Numbers `event`, runs `commit(seq, &event)` inside the hub's minimal commit lock, records
    /// the event in the replay ring, and releases the hub lock before notifying subscribers in
    /// strict sequence order.
    ///
    /// `size_of(&event)` still runs before acquiring the hub lock. `commit` runs in exact sequence
    /// order so companion state can record the committed `seq` atomically with the hub; `commit`
    /// must be fast and must not call back into the hub.
    pub fn emit_with(&self, event: E, commit: impl FnOnce(u64, &E)) -> u64 {
        // Sized before the lock: measuring a big event must not stall every subscriber and
        // emitter of the hub.
        let bytes = (self.size_of)(&event);
        let mut state = self.lock();
        let emitter = std::thread::current().id();
        while state.draining.is_some_and(|owner| owner != emitter) {
            state = self
                .delivery_finished
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
        }
        let seq = state.next_seq;
        commit(seq, &event);
        state.next_seq += 1;
        let envelope = Sequenced {
            seq,
            ts_ms: now_ms(),
            first_seq: None,
            event,
        };
        let idle_and_empty = state.draining.is_none()
            && state.subscribers.is_empty()
            && state.pending_delivery.is_empty();
        if state.max_events > 0 {
            if idle_and_empty {
                state.remember(envelope, bytes);
                return seq;
            }
            state.remember(envelope.clone(), bytes);
        } else if idle_and_empty {
            return seq;
        }
        if state.draining.is_some() {
            state.pending_delivery.push_back(envelope);
            return seq;
        }
        state.draining = Some(emitter);
        let first = if let Some(front) = state.pending_delivery.pop_front() {
            state.pending_delivery.push_back(envelope);
            front
        } else {
            envelope
        };
        self.drain_pending(state, first);
        seq
    }

    fn drain_pending<'a>(
        &'a self,
        mut state: std::sync::MutexGuard<'a, HubState<E>>,
        first: Sequenced<E>,
    ) {
        let mut guard = DrainGuard {
            hub: self,
            active: false,
        };
        let mut targets = std::mem::take(&mut state.deliver_buf);
        let mut dead: Vec<u64> = Vec::new();
        let mut removed_sinks: Vec<Arc<dyn EventSink<Sequenced<E>>>> = Vec::new();
        let mut next = Some(first);
        while let Some(envelope) = next {
            targets.clear();
            for sub in &state.subscribers {
                if envelope.seq >= sub.min_seq {
                    targets.push((sub.id, Arc::clone(&sub.sink)));
                }
            }
            drop(state);
            guard.active = true;
            removed_sinks.clear();
            dead.clear();
            if let Some((last_id, last_sink)) = targets.pop() {
                for (id, sink) in targets.drain(..) {
                    if !sink.emit(envelope.clone()) {
                        dead.push(id);
                    }
                }
                if !last_sink.emit(envelope) {
                    dead.push(last_id);
                }
            }
            guard.active = false;

            state = self.lock();
            if !dead.is_empty() {
                state.subscribers.retain(|sub| {
                    if dead.contains(&sub.id) {
                        removed_sinks.push(Arc::clone(&sub.sink));
                        false
                    } else {
                        true
                    }
                });
            }
            next = state.pending_delivery.pop_front();
        }
        targets.clear();
        state.deliver_buf = targets;
        state.draining = None;
        self.delivery_finished.notify_all();
        drop(state);
        drop(removed_sinks);
    }

    /// The sequence number of the latest event, or 0 before the first.
    #[must_use]
    pub fn last_seq(&self) -> u64 {
        self.lock().next_seq - 1
    }

    /// The sequence number of the oldest event still replayable; `last_seq() + 1` while the ring
    /// is empty.
    #[must_use]
    pub fn first_seq(&self) -> u64 {
        let state = self.lock();
        state
            .ring
            .front()
            .map_or(state.next_seq, |entry| entry.first_seq)
    }

    /// Registers `sink` after replaying every remembered event with `seq > from_seq`
    /// (`None`: everything remembered). Replay and registration are atomic, so no event is lost
    /// or delivered twice. Returns the id for [`EventHub::unsubscribe`].
    ///
    /// # Errors
    /// [`AppError::Conflict`] when events after `from_seq` were already evicted from the ring or
    /// folded with events the subscriber already saw (the caller must reload persisted state
    /// instead) or when the hub has too many subscribers; the sink then receives nothing.
    pub fn subscribe(
        &self,
        from_seq: Option<u64>,
        sink: Arc<dyn EventSink<Sequenced<E>>>,
    ) -> Result<u64, AppError> {
        self.subscribe_inner(from_seq, sink, None)
    }

    /// Like [`EventHub::subscribe`], except that a `from_seq` whose events were evicted or folded
    /// does not fail: the sink first receives `gap(first_seq)` (numbered `first_seq - 1`), where
    /// `first_seq` is the oldest event still replayed, then the whole ring. The subscriber must
    /// reload persisted state. `None` still fails when the ring no longer starts at 1.
    ///
    /// # Errors
    /// [`AppError::Conflict`] when the hub has too many subscribers (or `from_seq` is `None` and
    /// the start was evicted); [`AppError::Cancelled`] when the sink is gone.
    pub fn subscribe_announcing_gap(
        &self,
        from_seq: Option<u64>,
        sink: Arc<dyn EventSink<Sequenced<E>>>,
        gap: fn(u64) -> E,
    ) -> Result<u64, AppError> {
        self.subscribe_inner(from_seq, sink, Some(gap))
    }

    fn subscribe_inner(
        &self,
        from_seq: Option<u64>,
        sink: Arc<dyn EventSink<Sequenced<E>>>,
        gap: Option<fn(u64) -> E>,
    ) -> Result<u64, AppError> {
        let mut state = self.lock();
        // A consumer that is gone but was never emitted to (a reloaded page) must not hold a
        // slot: probe before counting.
        state.subscribers.retain(|sub| !sub.sink.is_gone());
        if state.subscribers.len() >= state.max_subscribers {
            return Err(AppError::conflict("too many subscribers"));
        }
        let mut after = from_seq.unwrap_or(0);
        let oldest = state
            .ring
            .front()
            .map_or(state.next_seq, |entry| entry.first_seq);
        let evicted = after.saturating_add(1) < oldest;
        let split = state
            .ring
            .iter()
            .find(|entry| entry.first_seq <= after && after < entry.envelope.seq)
            .map(|entry| (entry.first_seq, entry.envelope.seq));
        match (gap, from_seq, evicted || split.is_some()) {
            (Some(gap), Some(_), true) => {
                after = oldest - 1;
                let announced = sink.emit(Sequenced {
                    seq: after,
                    ts_ms: now_ms(),
                    first_seq: None,
                    event: gap(oldest),
                });
                if !announced {
                    return Err(AppError::cancelled());
                }
            }
            _ if evicted => {
                return Err(AppError::conflict(format!(
                    "events {}..{} are no longer buffered; reload the persisted state",
                    after + 1,
                    oldest - 1
                )));
            }
            _ => {
                if let Some((first, last)) = split {
                    return Err(AppError::conflict(format!(
                        "events {first}..{last} are buffered as one merged event; reload the persisted state"
                    )));
                }
            }
        }
        for entry in state.ring.iter().filter(|entry| entry.envelope.seq > after) {
            if !sink.emit(entry.envelope.clone()) {
                return Err(AppError::cancelled());
            }
        }
        let id = state.next_subscription;
        state.next_subscription += 1;
        let min_seq = state.next_seq;
        state.subscribers.push(Subscriber { id, min_seq, sink });
        Ok(id)
    }

    /// Registers `sink` for future events only.
    ///
    /// # Errors
    /// [`AppError::Conflict`] when the hub has too many subscribers.
    pub fn subscribe_live(&self, sink: Arc<dyn EventSink<Sequenced<E>>>) -> Result<u64, AppError> {
        let mut state = self.lock();
        state.subscribers.retain(|sub| !sub.sink.is_gone());
        if state.subscribers.len() >= state.max_subscribers {
            return Err(AppError::conflict("too many subscribers"));
        }
        let id = state.next_subscription;
        state.next_subscription += 1;
        let min_seq = state.next_seq;
        state.subscribers.push(Subscriber { id, min_seq, sink });
        Ok(id)
    }

    /// Ends a subscription; returns whether it was still active.
    pub fn unsubscribe(&self, subscription_id: u64) -> bool {
        let mut state = self.lock();
        let before = state.subscribers.len();
        state.subscribers.retain(|sub| sub.id != subscription_id);
        state.subscribers.len() != before
    }
}

/// How often a stream may emit a merged delta: `1/30 s` rounded up (the `33 ms` window),
/// so at most 30 coalesced envelopes fit in any one second.
pub const COALESCE_WINDOW: Duration = Duration::from_nanos(33_334_000);

/// Rate-limits and merges a stream of deltas (text or reasoning chunks) so a consumer sees at
/// most 30 envelopes a second. Pure state machine: the caller passes the clock (`now`) and does
/// the timing, so it is deterministic and works under any executor.
///
/// Items for which `is_delta` is false are never delayed: pending deltas are emitted first, then
/// the item itself. The first delta after a quiet period is emitted at once; deltas arriving
/// within [`COALESCE_WINDOW`] of the last emission are folded into one pending item by `merge`
/// and released by [`StreamCoalescer::poll`] (or the next [`StreamCoalescer::push`]) once the
/// window has passed. Call [`StreamCoalescer::flush`] at the end of the stream.
pub struct StreamCoalescer<E> {
    window: Duration,
    is_delta: fn(&E) -> bool,
    merge: fn(&mut E, E) -> Result<(), E>,
    pending: Option<E>,
    last_emit: Option<Instant>,
}

impl<E> StreamCoalescer<E> {
    /// A coalescer with the [`COALESCE_WINDOW`]. `merge(prev, next)` appends `next` to `prev`
    /// when they are the same kind of delta (`Ok`) or hands `next` back (`Err`; e.g. a reasoning
    /// delta after a text delta), which flushes `prev` and starts a new run.
    #[must_use]
    pub fn new(is_delta: fn(&E) -> bool, merge: fn(&mut E, E) -> Result<(), E>) -> Self {
        Self::with_window(COALESCE_WINDOW, is_delta, merge)
    }

    /// [`StreamCoalescer::new`] with an explicit window.
    #[must_use]
    pub fn with_window(
        window: Duration,
        is_delta: fn(&E) -> bool,
        merge: fn(&mut E, E) -> Result<(), E>,
    ) -> Self {
        Self {
            window,
            is_delta,
            merge,
            pending: None,
            last_emit: None,
        }
    }

    fn due(&self, now: Instant) -> bool {
        self.last_emit
            .is_none_or(|last| now.saturating_duration_since(last) >= self.window)
    }

    fn release(&mut self, now: Instant) -> Option<E> {
        let item = self.pending.take()?;
        self.last_emit = Some(now);
        Some(item)
    }

    /// Feeds one item; returns what is ready to send now, in order (possibly nothing).
    pub fn push(&mut self, item: E, now: Instant) -> Vec<E> {
        let mut out = Vec::new();
        if !(self.is_delta)(&item) {
            out.extend(self.release(now));
            out.push(item);
            return out;
        }
        let unmerged = match self.pending.as_mut() {
            Some(prev) => (self.merge)(prev, item).err(),
            None => Some(item),
        };
        if let Some(item) = unmerged {
            out.extend(self.release(now));
            self.pending = Some(item);
        }
        out.extend(self.poll(now));
        out
    }

    /// The pending merged delta once the window since the last emission has passed.
    pub fn poll(&mut self, now: Instant) -> Option<E> {
        if self.due(now) {
            self.release(now)
        } else {
            None
        }
    }

    /// When [`StreamCoalescer::poll`] will next release the pending delta (`None`: nothing pending).
    #[must_use]
    pub fn next_deadline(&self) -> Option<Instant> {
        self.pending.as_ref()?;
        Some(
            self.last_emit
                .map_or_else(Instant::now, |last| last + self.window),
        )
    }

    /// Takes the pending delta regardless of the window (end of stream).
    pub fn flush(&mut self) -> Option<E> {
        self.pending.take()
    }
}

#[cfg(test)]
mod tests;
