use super::*;

type Collected = Arc<Mutex<Vec<u64>>>;

fn collector() -> (Collected, Arc<dyn EventSink<Sequenced<&'static str>>>) {
    let seen: Collected = Arc::default();
    let sink_seen = Arc::clone(&seen);
    let sink: Arc<dyn EventSink<Sequenced<&'static str>>> =
        Arc::new(move |event: Sequenced<&'static str>| {
            sink_seen.lock().unwrap().push(event.seq);
            true
        });
    (seen, sink)
}

#[test]
fn events_are_numbered_from_one_and_replayed_to_a_late_subscriber_without_gaps() {
    let hub = EventHub::new(4, 16);
    assert_eq!(hub.last_seq(), 0);
    assert_eq!((hub.emit("a"), hub.emit("b"), hub.emit("c")), (1, 2, 3));
    let (seen, sink) = collector();
    hub.subscribe(Some(1), sink).unwrap();
    hub.emit("d");
    assert_eq!(*seen.lock().unwrap(), [2, 3, 4]);
    let (all, sink) = collector();
    hub.subscribe(None, sink).unwrap();
    assert_eq!(*all.lock().unwrap(), [1, 2, 3, 4]);
}

#[test]
fn a_live_subscription_skips_history_and_unsubscribe_stops_delivery() {
    let hub = EventHub::new(4, 16);
    hub.emit("old");
    let (seen, sink) = collector();
    let id = hub.subscribe_live(sink).unwrap();
    hub.emit("new");
    assert!(hub.unsubscribe(id) && !hub.unsubscribe(id));
    hub.emit("later");
    assert_eq!(*seen.lock().unwrap(), [2]);
}

#[test]
fn a_gone_consumer_is_dropped_on_the_next_emit() {
    let hub = EventHub::new(4, 16);
    let sink: Arc<dyn EventSink<Sequenced<&'static str>>> =
        Arc::new(|_: Sequenced<&'static str>| false);
    hub.subscribe_live(sink).unwrap();
    hub.emit("x");
    assert_eq!(hub.lock().subscribers.len(), 0);
}

#[test]
fn evicted_history_is_reported_instead_of_leaving_a_silent_gap() {
    let hub = EventHub::new(4, 3);
    for text in ["a", "b", "c", "d", "e"] {
        hub.emit(text);
    }
    let (seen, sink) = collector();
    let error = hub.subscribe(Some(1), sink).unwrap_err();
    assert!(matches!(error, AppError::Conflict { .. }), "{error:?}");
    assert!(seen.lock().unwrap().is_empty());
    let (seen, sink) = collector();
    hub.subscribe(Some(2), sink).unwrap();
    assert_eq!(*seen.lock().unwrap(), [3, 4, 5]);
}

/// A sink whose consumer has left but that nobody emitted to since (a reloaded page).
struct Reloaded(std::sync::atomic::AtomicBool);

impl EventSink<Sequenced<&'static str>> for Reloaded {
    fn emit(&self, _: Sequenced<&'static str>) -> bool {
        true
    }

    fn is_gone(&self) -> bool {
        self.0.load(std::sync::atomic::Ordering::SeqCst)
    }
}

#[test]
fn a_gone_subscriber_that_was_never_emitted_to_frees_its_slot() {
    let hub = EventHub::<&'static str>::new(1, 4);
    let page = Arc::new(Reloaded(std::sync::atomic::AtomicBool::new(false)));
    hub.subscribe_live(page.clone()).unwrap();
    assert!(
        hub.subscribe_live(collector().1).is_err(),
        "the slot is taken"
    );
    page.0.store(true, std::sync::atomic::Ordering::SeqCst);
    hub.subscribe_live(collector().1)
        .expect("the reloaded page's slot is reclaimed without any emit");
}

#[derive(Debug, Clone, PartialEq)]
enum Ev {
    Text(String),
    Reason(String),
    Mark(u32),
}

fn is_delta(event: &Ev) -> bool {
    matches!(event, Ev::Text(_) | Ev::Reason(_))
}

fn merge_owned(prev: &mut Ev, next: Ev) -> Result<(), Ev> {
    match (prev, next) {
        (Ev::Text(a), Ev::Text(b)) | (Ev::Reason(a), Ev::Reason(b)) => {
            a.push_str(&b);
            Ok(())
        }
        (_, next) => Err(next),
    }
}

fn merge_ref(prev: &mut Ev, next: &Ev, shrink_only: bool) -> bool {
    if shrink_only {
        return false;
    }
    match (prev, next) {
        (Ev::Text(a), Ev::Text(b)) | (Ev::Reason(a), Ev::Reason(b)) => {
            a.push_str(b);
            true
        }
        _ => false,
    }
}

fn size_of(event: &Ev) -> usize {
    match event {
        Ev::Text(text) | Ev::Reason(text) => text.len(),
        Ev::Mark(_) => 8,
    }
}

fn text(chunk: &str) -> Ev {
    Ev::Text(chunk.to_owned())
}

type Seen = Arc<Mutex<Vec<(u64, Ev)>>>;

fn ev_collector() -> (Seen, Arc<dyn EventSink<Sequenced<Ev>>>) {
    let seen: Arc<Mutex<Vec<(u64, Ev)>>> = Arc::default();
    let sink_seen = Arc::clone(&seen);
    let sink: Arc<dyn EventSink<Sequenced<Ev>>> = Arc::new(move |event: Sequenced<Ev>| {
        sink_seen.lock().unwrap().push((event.seq, event.event));
        true
    });
    (seen, sink)
}

#[test]
fn the_ring_is_bounded_by_bytes_as_well_as_events() {
    let hub = EventHub::<Ev>::with_limits(4, 100, 20, size_of, None);
    for n in 0..5 {
        hub.emit(Ev::Mark(n));
    }
    let (seen, sink) = ev_collector();
    hub.subscribe(Some(3), sink).unwrap();
    assert_eq!(*seen.lock().unwrap(), [(4, Ev::Mark(3)), (5, Ev::Mark(4))]);
    let error = hub.subscribe(Some(2), ev_collector().1).unwrap_err();
    assert!(matches!(error, AppError::Conflict { .. }), "{error:?}");
    assert!(hub.lock().ring_bytes <= 20);
}

#[test]
fn byte_pressure_evicts_oldest_entries_without_folding_away_extra_history() {
    let hub = EventHub::<Ev>::with_limits(4, 100, 5, size_of, Some(merge_ref));
    for chunk in ["a", "b", "c", "d", "e", "f"] {
        hub.emit(text(chunk));
    }
    let (seen, sink) = ev_collector();
    hub.subscribe(Some(1), sink).unwrap();
    assert_eq!(
        *seen.lock().unwrap(),
        [
            (2, text("b")),
            (3, text("c")),
            (4, text("d")),
            (5, text("e")),
            (6, text("f"))
        ]
    );
}

#[test]
fn byte_pressure_still_folds_shrinking_output_deltas_to_preserve_earlier_events() {
    fn merge_tail_capped(prev: &mut Ev, next: &Ev, _shrink_only: bool) -> bool {
        if let (Ev::Text(a), Ev::Text(b)) = (prev, next) {
            a.push_str(b);
            if a.len() > 10 {
                let cut = a.len() - 10;
                a.drain(..cut);
            }
            true
        } else {
            false
        }
    }

    // Ring holds up to 100 events and 60 bytes; an initial Mark(1) (8 B) followed by eight
    // 8-byte output chunks (64 B raw) exceeds the byte cap without exceeding the event cap.
    // Shrinking folds keep the older half within 10 B so Mark(1) at seq 1 survives.
    let hub = EventHub::<Ev>::with_limits(4, 100, 60, size_of, Some(merge_tail_capped));
    hub.emit(Ev::Mark(1));
    for i in 0..8_u32 {
        hub.emit(Ev::Text(format!("{i:08}")));
    }
    let (seen, sink) = ev_collector();
    hub.subscribe(None, sink).unwrap();
    let seen = seen.lock().unwrap();
    assert_eq!(seen.first(), Some(&(1, Ev::Mark(1))));
    assert!(hub.lock().ring_bytes <= 60);
}

#[test]
fn steady_state_byte_pressure_throttles_compaction_and_skips_non_shrinking_merges() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static MERGE_CALLS: AtomicUsize = AtomicUsize::new(0);
    fn merge_tracked(prev: &mut Ev, next: &Ev, shrink_only: bool) -> bool {
        MERGE_CALLS.fetch_add(1, Ordering::Relaxed);
        merge_ref(prev, next, shrink_only)
    }

    MERGE_CALLS.store(0, Ordering::Relaxed);
    // 20-slot, 80-byte ring filled with 8-byte unmergeable marks (10 marks = 80 B) plus
    // non-shrinking 4-byte text deltas. Once at capacity, 200 further 4-byte emits (800 B =
    // 10x max_bytes) must compact only once per quarter-ring of bytes/events instead of on
    // every emit, and never clone or mutate under `shrink_only`.
    let hub = EventHub::<Ev>::with_limits(4, 20, 80, size_of, Some(merge_tracked));
    for n in 0..10 {
        hub.emit(Ev::Mark(n));
    }
    let baseline = hub.lock().compactions;
    for _ in 0..200 {
        hub.emit(text("abcd"));
    }
    let compactions = hub.lock().compactions - baseline;
    assert!(
        (1..=45).contains(&compactions),
        "expected throttled compactions, got {compactions}"
    );
    assert!(hub.lock().ring_bytes <= 80);
    assert!(MERGE_CALLS.load(Ordering::Relaxed) > 0);
}

#[test]
fn live_subscriptions_succeed_while_a_zero_capacity_ring_is_emitting() {
    let hub = Arc::new(EventHub::new(1, 0));
    std::thread::scope(|scope| {
        let producer = hub.clone();
        scope.spawn(move || {
            for _ in 0..20_000 {
                producer.emit("event");
            }
        });
        for _ in 0..500 {
            let id = hub.subscribe_live(collector().1).unwrap();
            assert!(hub.unsubscribe(id));
        }
    });
}

#[test]
fn old_adjacent_deltas_are_folded_instead_of_evicted() {
    let hub = EventHub::<Ev>::with_limits(4, 6, usize::MAX, size_of, Some(merge_ref));
    for chunk in ["a", "b", "c", "d", "e", "f"] {
        hub.emit(text(chunk));
    }
    assert_eq!(hub.lock().ring.len(), 6);
    hub.emit(text("g")); // over the limit: the oldest half is folded, nothing is evicted
    let (seen, sink) = ev_collector();
    hub.subscribe(None, sink).unwrap();
    assert_eq!(
        *seen.lock().unwrap(),
        [
            (3, text("abc")),
            (4, text("d")),
            (5, text("e")),
            (6, text("f")),
            (7, text("g"))
        ]
    );
    // Resuming at a span boundary works; inside the folded span it cannot.
    let (seen, sink) = ev_collector();
    hub.subscribe(Some(3), sink).unwrap();
    assert_eq!(seen.lock().unwrap().len(), 4);
    let error = hub.subscribe(Some(1), ev_collector().1).unwrap_err();
    assert!(matches!(error, AppError::Conflict { .. }), "{error:?}");
    assert_eq!(hub.last_seq(), 7);
}

#[test]
fn a_folded_replay_slot_carries_the_first_seq_it_absorbed() {
    type Span = (Option<u64>, u64);
    let hub = EventHub::<Ev>::with_limits(4, 6, usize::MAX, size_of, Some(merge_ref));
    for chunk in ["a", "b", "c", "d", "e", "f", "g"] {
        hub.emit(text(chunk));
    }
    let spans: Arc<Mutex<Vec<Span>>> = Arc::default();
    let sink_spans = Arc::clone(&spans);
    hub.subscribe(
        None,
        Arc::new(move |event: Sequenced<Ev>| {
            sink_spans
                .lock()
                .unwrap()
                .push((event.first_seq, event.seq));
            true
        }),
    )
    .unwrap();
    // "abc" is the folded slot 1..=3; every other slot stands alone.
    assert_eq!(
        *spans.lock().unwrap(),
        [(Some(1), 3), (None, 4), (None, 5), (None, 6), (None, 7)]
    );
}

#[test]
fn folding_stops_at_events_that_do_not_merge() {
    let hub = EventHub::<Ev>::with_limits(4, 8, usize::MAX, size_of, Some(merge_ref));
    for event in [
        text("a"),
        text("b"),
        Ev::Reason("x".into()),
        Ev::Reason("y".into()),
        Ev::Mark(1),
        text("c"),
        text("d"),
        text("e"),
        text("f"),
    ] {
        hub.emit(event);
    }
    let (seen, sink) = ev_collector();
    hub.subscribe(None, sink).unwrap();
    let events: Vec<Ev> = seen
        .lock()
        .unwrap()
        .iter()
        .map(|(_, e)| e.clone())
        .collect();
    assert_eq!(
        events,
        [
            text("ab"),
            Ev::Reason("xy".into()),
            Ev::Mark(1),
            text("c"),
            text("d"),
            text("e"),
            text("f")
        ]
    );
}

fn coalescer() -> (StreamCoalescer<Ev>, Instant) {
    (StreamCoalescer::new(is_delta, merge_owned), Instant::now())
}

fn ms(base: Instant, millis: u64) -> Instant {
    base + Duration::from_millis(millis)
}

#[test]
fn the_first_delta_is_immediate_and_later_ones_wait_for_the_window() {
    let (mut c, t0) = coalescer();
    assert_eq!(c.push(text("a"), t0), [text("a")]);
    assert!(c.push(text("b"), ms(t0, 5)).is_empty());
    assert!(c.push(text("c"), ms(t0, 20)).is_empty());
    assert_eq!(c.next_deadline(), Some(t0 + COALESCE_WINDOW));
    assert_eq!(c.poll(ms(t0, 33)), None);
    assert_eq!(c.poll(ms(t0, 34)), Some(text("bc")));
    assert_eq!(c.poll(ms(t0, 100)), None);
    assert_eq!(c.next_deadline(), None);
    // A quiet period makes the next delta immediate again.
    assert_eq!(c.push(text("d"), ms(t0, 500)), [text("d")]);
}

#[test]
fn a_push_after_the_window_releases_the_merged_delta() {
    let (mut c, t0) = coalescer();
    c.push(text("a"), t0);
    c.push(text("b"), ms(t0, 10));
    assert_eq!(c.push(text("c"), ms(t0, 40)), [text("bc")]);
}

#[test]
fn a_non_delta_flushes_pending_deltas_first_and_is_never_delayed() {
    let (mut c, t0) = coalescer();
    c.push(text("a"), t0);
    c.push(text("b"), ms(t0, 1));
    c.push(text("c"), ms(t0, 2));
    assert_eq!(c.push(Ev::Mark(1), ms(t0, 3)), [text("bc"), Ev::Mark(1)]);
    assert_eq!(c.push(Ev::Mark(2), ms(t0, 4)), [Ev::Mark(2)]);
    assert_eq!(c.flush(), None);
}

#[test]
fn different_kinds_of_delta_do_not_merge() {
    let (mut c, t0) = coalescer();
    c.push(text("a"), t0);
    c.push(text("b"), ms(t0, 1));
    // The text run is flushed, the reasoning run starts a new window.
    assert_eq!(c.push(Ev::Reason("r".into()), ms(t0, 2)), [text("b")]);
    assert!(c.push(Ev::Reason("s".into()), ms(t0, 3)).is_empty());
    assert_eq!(c.poll(ms(t0, 40)), Some(Ev::Reason("rs".into())));
}

#[test]
fn a_second_of_one_millisecond_deltas_makes_at_most_30_envelopes_without_losing_text() {
    let (mut c, t0) = coalescer();
    let mut envelopes = Vec::new();
    let mut expected = String::new();
    for tick in 0..=1000_u64 {
        let chunk = format!("{tick},");
        expected.push_str(&chunk);
        envelopes.extend(c.push(Ev::Text(chunk), ms(t0, tick)));
    }
    let during_the_second = envelopes.len();
    assert!(
        during_the_second <= 30,
        "{during_the_second} envelopes in 1 s"
    );
    envelopes.extend(c.flush());
    let joined: String = envelopes
        .iter()
        .map(|e| match e {
            Ev::Text(t) => t.as_str(),
            _ => "",
        })
        .collect();
    assert_eq!(joined, expected);
}

#[test]
fn emit_with_commits_under_hub_lock_and_allows_reentrant_callbacks() {
    let size_called_unlocked = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let hub = Arc::new(EventHub::<&'static str>::new(4, 16));
    let live: Arc<Mutex<(u64, Vec<&'static str>)>> = Arc::default();
    let observed: Arc<Mutex<Vec<(u64, u64, u64)>>> = Arc::default();

    let hub_cb = Arc::clone(&hub);
    let live_cb = Arc::clone(&live);
    let observed_cb = Arc::clone(&observed);
    let reentered = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let reentered_cb = Arc::clone(&reentered);
    let flag_cb = Arc::clone(&size_called_unlocked);
    hub.subscribe_live(Arc::new(move |event: Sequenced<&'static str>| {
        // Both hub and companion locks are released before sink.emit runs.
        let live_seq = live_cb.lock().unwrap().0;
        let hub_seq = hub_cb.last_seq();
        observed_cb
            .lock()
            .unwrap()
            .push((event.seq, live_seq, hub_seq));
        if event.event == "first" && !reentered_cb.swap(true, std::sync::atomic::Ordering::SeqCst) {
            let live_inner = Arc::clone(&live_cb);
            let seq2 = hub_cb.emit_with("second", |seq, ev| {
                let mut guard = live_inner.lock().unwrap();
                guard.0 = seq;
                guard.1.push(*ev);
            });
            assert_eq!(seq2, 2);
            flag_cb.store(true, std::sync::atomic::Ordering::SeqCst);
        }
        true
    }))
    .unwrap();

    let live_outer = Arc::clone(&live);
    let seq1 = hub.emit_with("first", |seq, ev| {
        let mut guard = live_outer.lock().unwrap();
        guard.0 = seq;
        guard.1.push(*ev);
    });
    assert_eq!(seq1, 1);
    assert!(size_called_unlocked.load(std::sync::atomic::Ordering::SeqCst));
    assert_eq!(*live.lock().unwrap(), (2, vec!["first", "second"]));
    // Delivery stays strictly ordered: first (seq 1) completes before second (seq 2).
    assert_eq!(*observed.lock().unwrap(), vec![(1, 1, 1), (2, 2, 2)]);
}

#[test]
fn concurrent_emit_with_keeps_commit_and_delivery_strictly_ordered() {
    let hub = Arc::new(EventHub::<u64>::new(4, 64));
    let committed: Arc<Mutex<Vec<u64>>> = Arc::default();
    let delivered: Arc<Mutex<Vec<u64>>> = Arc::default();
    let delivered_cb = Arc::clone(&delivered);
    let hub_cb = Arc::clone(&hub);
    hub.subscribe_live(Arc::new(move |event: Sequenced<u64>| {
        // Reentrant read of hub.last_seq() while other threads emit concurrently.
        assert!(hub_cb.last_seq() >= event.seq);
        delivered_cb.lock().unwrap().push(event.seq);
        true
    }))
    .unwrap();

    std::thread::scope(|scope| {
        for _ in 0..4 {
            let hub = Arc::clone(&hub);
            let committed = Arc::clone(&committed);
            scope.spawn(move || {
                for i in 0..50_u64 {
                    hub.emit_with(i, |seq, _| {
                        committed.lock().unwrap().push(seq);
                    });
                }
            });
        }
    });

    let expected: Vec<u64> = (1..=200).collect();
    assert_eq!(*committed.lock().unwrap(), expected);
    assert_eq!(*delivered.lock().unwrap(), expected);
}

#[test]
fn concurrent_emit_waits_for_the_previous_delivery() {
    use std::sync::mpsc::{RecvTimeoutError, channel};

    let hub = Arc::new(EventHub::new(1, 4));
    let (entered_tx, entered_rx) = channel();
    let (release_tx, release_rx) = channel();
    let release_rx = Mutex::new(release_rx);
    hub.subscribe_live(Arc::new(move |event: Sequenced<u64>| {
        if event.seq == 1 {
            entered_tx.send(()).unwrap();
            release_rx.lock().unwrap().recv().unwrap();
        }
        true
    }))
    .unwrap();

    let first_hub = Arc::clone(&hub);
    let first = std::thread::spawn(move || first_hub.emit(1));
    entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    let (started_tx, started_rx) = channel();
    let (finished_tx, finished_rx) = channel();
    let second = std::thread::spawn(move || {
        started_tx.send(()).unwrap();
        finished_tx.send(hub.emit(2)).unwrap();
    });
    started_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    let early = finished_rx.recv_timeout(Duration::from_millis(50));
    release_tx.send(()).unwrap();
    assert_eq!(first.join().unwrap(), 1);
    second.join().unwrap();
    assert_eq!(early, Err(RecvTimeoutError::Timeout));
    assert_eq!(finished_rx.recv_timeout(Duration::from_secs(5)).unwrap(), 2);
}
