//! Thin Tokio ↔ GPUI executor bridge and frame-coalesced stream subscriptions.
//!
//! All core work executes on [`spanbay_desktop::runtime::DesktopRuntime`]'s multi-threaded Tokio
//! runtime (blocking SQLite/filesystem ops on Tokio's blocking pool), and results return cleanly
//! to GPUI entities on the main UI thread via `cx.spawn` + `WeakEntity::update`.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::future::Future;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::{App, AsyncApp, Context, Global, Task, WeakEntity};
use spanbay_desktop::core::app::AppState;
use spanbay_desktop::core::logging::{LogLevel, log_line};
use spanbay_desktop::runtime::DesktopRuntime;
use spanbay_desktop::streams::{AbortOnDrop, StreamReceiver};

/// GPUI global holding the shared [`DesktopRuntime`].
pub struct CoreBridge {
    runtime: Arc<DesktopRuntime>,
}

impl Global for CoreBridge {}

impl CoreBridge {
    #[must_use]
    pub fn new(runtime: Arc<DesktopRuntime>) -> Self {
        Self { runtime }
    }

    #[must_use]
    pub fn runtime(&self) -> &Arc<DesktopRuntime> {
        &self.runtime
    }
}

/// Accesses the shared [`DesktopRuntime`] from any GPUI `App` context.
#[must_use]
pub fn runtime(cx: &App) -> Arc<DesktopRuntime> {
    Arc::clone(cx.global::<CoreBridge>().runtime())
}

/// Delivers a Tokio `JoinHandle` result onto `this` or logs non-cancellation panics/errors.
fn deliver_join<V, T, E, Done>(
    result: Result<T, E>,
    kind: &str,
    this: &WeakEntity<V>,
    cx: &mut AsyncApp,
    on_done: Done,
) where
    V: 'static,
    E: std::fmt::Display,
    Done: FnOnce(&mut V, T, &mut Context<V>) + 'static,
{
    match result {
        Ok(value) => {
            let _ = this.update(cx, |view, cx| {
                on_done(view, value, cx);
            });
        }
        Err(err) => {
            log_line(LogLevel::Warn, "bridge", &format!("{kind} failed: {err}"));
        }
    }
}

/// Runs a synchronous core closure (`AppState -> T`) on Tokio's blocking pool and applies `on_done`
/// on the GPUI foreground thread once complete.
pub fn spawn_blocking_into<V, T, Work, Done>(
    cx: &mut Context<V>,
    work: Work,
    on_done: Done,
) -> Task<()>
where
    V: 'static,
    T: Send + 'static,
    Work: FnOnce(&AppState) -> T + Send + 'static,
    Done: FnOnce(&mut V, T, &mut Context<V>) + 'static,
{
    let rt = runtime(cx);
    let join = rt.run_state(work);
    cx.spawn(async move |this: WeakEntity<V>, cx| match join.await {
        Err(err) if err.is_cancelled() => {}
        other => deliver_join(other, "blocking task", &this, cx, on_done),
    })
}

/// A blocking core job whose UI callback is cancelled on drop and whose work is skipped if it was
/// superseded before the blocking pool started it (e.g. rapid Pretty/Raw toggles on a large body).
pub struct CancellableTask {
    _task: Task<()>,
    cancelled: Arc<std::sync::atomic::AtomicBool>,
}

impl Drop for CancellableTask {
    fn drop(&mut self) {
        self.cancelled
            .store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

/// Like [`spawn_blocking_into`], but returns a [`CancellableTask`]; `on_done` only runs for work
/// that actually executed.
pub fn spawn_blocking_cancellable<V, T, Work, Done>(
    cx: &mut Context<V>,
    work: Work,
    on_done: Done,
) -> CancellableTask
where
    V: 'static,
    T: Send + 'static,
    Work: FnOnce(&AppState) -> T + Send + 'static,
    Done: FnOnce(&mut V, T, &mut Context<V>) + 'static,
{
    let cancelled = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let flag = Arc::clone(&cancelled);
    let task = spawn_blocking_into(
        cx,
        move |state| (!flag.load(std::sync::atomic::Ordering::Relaxed)).then(|| work(state)),
        move |view, out, cx| {
            if let Some(value) = out {
                on_done(view, value, cx);
            }
        },
    );
    CancellableTask {
        _task: task,
        cancelled,
    }
}

/// Runs an async core future (`AppState -> Future<Output = T>`) on Tokio's multi-threaded runtime
/// and delivers `T` onto `Entity<V>` on the GPUI foreground thread.
pub fn spawn_async_into<V, F, T, Build, Done>(
    cx: &mut Context<V>,
    build: Build,
    on_done: Done,
) -> Task<()>
where
    V: 'static,
    T: Send + 'static,
    F: Future<Output = T> + Send + 'static,
    Build: FnOnce(AppState) -> F,
    Done: FnOnce(&mut V, T, &mut Context<V>) + 'static,
{
    let rt = runtime(cx);
    let state = rt.state_cloned();
    let join = rt.spawn_async(build(state));
    cx.spawn(async move |this: WeakEntity<V>, cx| match join.await {
        Err(err) if err.is_cancelled() => {}
        other => deliver_join(other, "async task", &this, cx, on_done),
    })
}

/// Subscribes an entity to a typed [`StreamReceiver<E>`], greedily batching ready events so bursts
/// coalesce into a single GPUI update / `cx.notify()` pass. Dropping the returned [`Task`] aborts
/// the inner Tokio recv task and drops the receiver, immediately closing the core
/// [`spanbay_desktop::core::model::events::EventSink`].
pub fn subscribe_stream_into<V, E, OnBatch>(
    cx: &mut Context<V>,
    mut rx: StreamReceiver<E>,
    max_batch: usize,
    mut on_batch: OnBatch,
) -> Task<()>
where
    V: 'static,
    E: Send + 'static,
    OnBatch: FnMut(&mut V, Vec<E>, &mut Context<V>) + 'static,
{
    let handle = runtime(cx).tokio_handle();
    cx.spawn(async move |this: WeakEntity<V>, cx| {
        loop {
            let guard = AbortOnDrop::new(handle.spawn(async move {
                let batch = rx.recv_batch(max_batch).await;
                (batch, rx)
            }));
            let Some((Some(batch), next_rx)) = guard.wait().await else {
                break;
            };
            rx = next_rx;
            let alive = this
                .update(cx, |view, cx| {
                    on_batch(view, batch, cx);
                })
                .is_ok();
            if !alive {
                break;
            }
        }
    })
}

/// App-side retention window for undoable resource deletions (Flows and Mock servers).
pub const UNDO_HOLD: std::time::Duration = std::time::Duration::from_secs(60);

/// Spawns a 60s background timer that invokes `on_expire` on `V` when [`UNDO_HOLD`] elapses.
pub fn spawn_undo_timer<V: 'static>(
    cx: &mut Context<V>,
    on_expire: impl FnOnce(&mut V, &mut Context<V>) + 'static,
) -> Task<()> {
    cx.spawn(async move |this: WeakEntity<V>, cx| {
        cx.background_executor().timer(UNDO_HOLD).await;
        let _ = this.update(cx, on_expire);
    })
}

/// Delay before the first resubscribe after a long-lived stream closes; doubles up to the cap.
const RESUBSCRIBE_MIN: std::time::Duration = std::time::Duration::from_millis(250);
const RESUBSCRIBE_MAX: std::time::Duration = std::time::Duration::from_secs(10);

/// Keeps a long-lived core stream alive: when it closes (producer gone, or the consumer fell
/// [`spanbay_desktop::streams::STREAM_BACKLOG_MAX`] events behind) it resubscribes with
/// exponential backoff and calls `on_resync` so the view re-reads its snapshot. Per-run streams
/// that legitimately end use [`subscribe_stream_into`] instead.
pub fn subscribe_stream_resilient<V, E, Sub, OnBatch, OnResync>(
    cx: &mut Context<V>,
    stream: &'static str,
    max_batch: usize,
    subscribe: Sub,
    mut on_batch: OnBatch,
    mut on_resync: OnResync,
) -> Task<()>
where
    V: 'static,
    E: Send + 'static,
    Sub: Fn(
            &AppState,
            Arc<dyn spanbay_desktop::core::model::events::EventSink<E>>,
        ) -> Result<u64, spanbay_desktop::core::error::AppError>
        + 'static,
    OnBatch: FnMut(&mut V, Vec<E>, &mut Context<V>) + 'static,
    OnResync: FnMut(&mut V, &mut Context<V>) + 'static,
{
    let rt = runtime(cx);
    cx.spawn(async move |this: WeakEntity<V>, cx| {
        let handle = rt.tokio_handle();
        let mut backoff = RESUBSCRIBE_MIN;
        let mut first = true;
        loop {
            let (sink, mut rx) = spanbay_desktop::streams::channel_sink::<E>();
            match subscribe(rt.state(), sink) {
                Err(err) => log_line(
                    LogLevel::Warn,
                    "bridge",
                    &format!("{stream} subscription failed: {}", err.message()),
                ),
                Ok(_) if !first => {
                    if this.update(cx, |view, cx| on_resync(view, cx)).is_err() {
                        return;
                    }
                }
                Ok(_) => {}
            }
            first = false;
            loop {
                let guard = AbortOnDrop::new(handle.spawn(async move {
                    let batch = rx.recv_batch(max_batch).await;
                    (batch, rx)
                }));
                let Some((Some(batch), next_rx)) = guard.wait().await else {
                    break;
                };
                rx = next_rx;
                backoff = RESUBSCRIBE_MIN;
                if this
                    .update(cx, |view, cx| on_batch(view, batch, cx))
                    .is_err()
                {
                    return;
                }
            }
            if this.upgrade().is_none() {
                return;
            }
            log_line(
                LogLevel::Info,
                "bridge",
                &format!("{stream} stream closed; resubscribing in {backoff:?}"),
            );
            cx.background_executor().timer(backoff).await;
            backoff = (backoff * 2).min(RESUBSCRIBE_MAX);
        }
    })
}

/// Tracks in-flight one-off GPUI tasks by monotonic id, reclaiming each entry as soon as its
/// completion callback runs.
///
/// Dropping the bag cancels pending GPUI tasks/UI callbacks; underlying Tokio blocking or async
/// tasks detach unless the caller explicitly cancels them (e.g. via a cancellation token or
/// shared sequence counter).
#[derive(Debug)]
pub struct TaskBag<T = Task<()>> {
    next_id: Cell<u64>,
    tasks: Rc<RefCell<BTreeMap<u64, T>>>,
}

impl<T> Default for TaskBag<T> {
    fn default() -> Self {
        Self {
            next_id: Cell::new(0),
            tasks: Rc::new(RefCell::new(BTreeMap::new())),
        }
    }
}

impl<T> Drop for TaskBag<T> {
    fn drop(&mut self) {
        self.clear();
    }
}

impl<T> TaskBag<T> {
    /// Allocates a monotonic task id for manual [`Self::insert`] / [`Self::complete`] tracking.
    #[must_use]
    pub fn alloc_id(&self) -> u64 {
        let id = self.next_id.get();
        self.next_id.set(id.wrapping_add(1));
        id
    }

    /// Retains `task` under `id` without evicting other in-flight tasks.
    pub fn insert(&self, id: u64, task: T) {
        self.tasks.borrow_mut().insert(id, task);
    }

    /// Removes and returns the completed task for `id`, dropping outside the `RefCell` borrow.
    pub fn complete(&self, id: u64) -> Option<T> {
        self.tasks.borrow_mut().remove(&id)
    }

    /// Drops all tracked tasks outside the `RefCell` borrow.
    pub fn clear(&self) {
        let old = std::mem::take(&mut *self.tasks.borrow_mut());
        drop(old);
    }

    /// Number of currently tracked in-flight tasks.
    #[must_use]
    pub fn len(&self) -> usize {
        self.tasks.borrow().len()
    }

    /// Returns `true` when no tasks are currently tracked.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.tasks.borrow().is_empty()
    }
}

impl TaskBag<Task<()>> {
    /// Keeps a GPUI task alive until completion without retaining completed tasks.
    pub fn track<V: 'static>(&self, cx: &mut Context<V>, task: Task<()>) {
        let id = self.alloc_id();
        let tasks = Rc::downgrade(&self.tasks);
        let tracked = cx.spawn(async move |_: WeakEntity<V>, _| {
            task.await;
            if let Some(tasks) = tasks.upgrade() {
                let finished = tasks.borrow_mut().remove(&id);
                drop(finished);
            }
        });
        self.insert(id, tracked);
    }

    /// Runs `work` on Tokio's blocking pool and removes the tracked GPUI task before `on_done`.
    pub fn spawn_blocking<V, T, Work, Done>(&self, cx: &mut Context<V>, work: Work, on_done: Done)
    where
        V: 'static,
        T: Send + 'static,
        Work: FnOnce(&AppState) -> T + Send + 'static,
        Done: FnOnce(&mut V, T, &mut Context<V>) + 'static,
    {
        let id = self.alloc_id();
        let tasks = Rc::downgrade(&self.tasks);
        let rt = runtime(cx);
        let join = rt.run_state(work);
        let task = cx.spawn(async move |this: WeakEntity<V>, cx| {
            let result = join.await;
            if let Some(tasks) = tasks.upgrade() {
                let finished = tasks.borrow_mut().remove(&id);
                drop(finished);
            }
            match result {
                Err(err) if err.is_cancelled() => {}
                other => deliver_join(other, "tracked blocking task", &this, cx, on_done),
            }
        });
        self.insert(id, task);
    }

    /// Runs `build` on Tokio's async runtime and removes the tracked GPUI task before `on_done`.
    pub fn spawn_async<V, F, T, Build, Done>(
        &self,
        cx: &mut Context<V>,
        build: Build,
        on_done: Done,
    ) where
        V: 'static,
        T: Send + 'static,
        F: Future<Output = T> + Send + 'static,
        Build: FnOnce(AppState) -> F,
        Done: FnOnce(&mut V, T, &mut Context<V>) + 'static,
    {
        let id = self.alloc_id();
        let tasks = Rc::downgrade(&self.tasks);
        let rt = runtime(cx);
        let state = rt.state_cloned();
        let join = rt.spawn_async(build(state));
        let task = cx.spawn(async move |this: WeakEntity<V>, cx| {
            let result = join.await;
            if let Some(tasks) = tasks.upgrade() {
                let finished = tasks.borrow_mut().remove(&id);
                drop(finished);
            }
            match result {
                Err(err) if err.is_cancelled() => {}
                other => deliver_join(other, "tracked async task", &this, cx, on_done),
            }
        });
        self.insert(id, task);
    }
}

#[cfg(test)]
mod task_bag_tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use super::TaskBag;

    struct DropCounter(Rc<Cell<usize>>);
    impl Drop for DropCounter {
        fn drop(&mut self) {
            self.0.set(self.0.get() + 1);
        }
    }

    #[test]
    fn never_drops_in_flight_tasks_and_reclaims_only_on_complete_or_drop() {
        let dropped = Rc::new(Cell::new(0));
        let bag = TaskBag::default();
        let mut ids = Vec::new();
        for _ in 0..64 {
            let id = bag.alloc_id();
            bag.insert(id, DropCounter(Rc::clone(&dropped)));
            ids.push(id);
        }
        assert_eq!(dropped.get(), 0, "in-flight tasks must never be evicted");
        assert_eq!(bag.len(), 64);

        for (idx, id) in ids.iter().copied().take(32).enumerate() {
            assert!(bag.complete(id).is_some());
            assert_eq!(dropped.get(), idx + 1);
        }
        assert_eq!(bag.len(), 32);

        drop(bag);
        assert_eq!(
            dropped.get(),
            64,
            "dropping bag must cancel remaining tasks"
        );
    }

    #[cfg(feature = "test-support")]
    #[gpui_kit::test]
    fn concurrent_spawn_blocking_and_async_all_deliver_and_reclaim(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use gpui_kit::{Context, IntoElement, Render, Window, div};
        use spanbay_desktop::runtime::DesktopRuntime;
        use std::sync::Arc;
        use std::time::Duration;

        struct Harness {
            bag: TaskBag,
            done: Vec<usize>,
        }
        impl Render for Harness {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div()
            }
        }

        cx.background_executor.allow_parking();
        let rt = Arc::new(DesktopRuntime::open_in_memory().unwrap());
        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(super::CoreBridge::new(Arc::clone(&rt)));
        });
        let (view, visual) = cx.add_window_view(|_, _| Harness {
            bag: TaskBag::default(),
            done: Vec::new(),
        });
        visual.update(|_, cx| {
            view.update(cx, |this, cx| {
                for i in 0..6 {
                    this.bag.spawn_blocking(
                        cx,
                        move |_| {
                            std::thread::sleep(Duration::from_millis((6 - i) as u64 * 5));
                            i
                        },
                        |this, val, _| this.done.push(val),
                    );
                }
                for i in 6..10 {
                    this.bag.spawn_async(
                        cx,
                        move |_| async move { i },
                        |this, val, _| this.done.push(val),
                    );
                }
                assert_eq!(this.bag.len(), 10);
            });
        });
        for _ in 0..80 {
            visual.run_until_parked();
            if visual.update(|_, cx| view.read(cx).done.len() == 10 && view.read(cx).bag.is_empty())
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        visual.update(|_, cx| {
            let h = view.read(cx);
            assert_eq!(h.done.len(), 10);
            assert!(h.bag.is_empty());
        });
        rt.shutdown_blocking();
    }

    #[cfg(feature = "test-support")]
    #[gpui_kit::test]
    fn tracked_task_runs_to_completion_and_is_reclaimed(cx: &mut gpui_kit::TestAppContext) {
        use gpui_kit::{Context, IntoElement, Render, Window, div};
        use spanbay_desktop::runtime::DesktopRuntime;
        use std::sync::Arc;
        use std::time::Duration;

        struct Harness {
            bag: TaskBag,
            finished: bool,
        }
        impl Render for Harness {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div()
            }
        }

        cx.background_executor.allow_parking();
        let rt = Arc::new(DesktopRuntime::open_in_memory().unwrap());
        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(super::CoreBridge::new(Arc::clone(&rt)));
        });
        let (view, visual) = cx.add_window_view(|_, _| Harness {
            bag: TaskBag::default(),
            finished: false,
        });
        visual.update(|_, cx| {
            view.update(cx, |this, cx| {
                let task = cx.spawn(async move |this, cx| {
                    let _ = this.update(cx, |this, _| this.finished = true);
                });
                this.bag.track(cx, task);
                assert_eq!(this.bag.len(), 1);
            });
        });
        for _ in 0..80 {
            visual.run_until_parked();
            if visual.update(|_, cx| view.read(cx).bag.is_empty()) {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        visual.update(|_, cx| {
            let h = view.read(cx);
            assert!(h.finished, "tracked task must still run its body");
            assert!(h.bag.is_empty(), "completed tracked task must be reclaimed");
        });
        rt.shutdown_blocking();
    }
}
