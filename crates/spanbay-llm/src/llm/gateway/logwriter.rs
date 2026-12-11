//! The log writer: the one thread that turns finished requests into stored rows.
//!
//! Single responsibility: the log writer thread. The request path only enqueues a
//! [`LogJob`] (bounded queue of 1,024; when it is full the newest job's row is dropped and
//! counted in `log_dropped` while its usage still reaches the rollup; captured bytes waiting in it are bounded too, at 64 MiB: over that a job loses
//! its capture, keeps its row and is counted in `captures_dropped`; nothing here ever blocks the
//! request path or touches a secret). On the writer thread, in
//! this order: the capture decision, redaction of the capture and of error text (needles: every
//! stored secret plus the active client tokens seen on the request path), the cost from the
//! effective price, the daily rollup on the *local* day, one transaction (`store::insert_log`),
//! retention (at start, every 100 inserts and hourly) and the batched `GatewayLogBatch` event
//! (at most one per 100 ms). On shutdown the queue is drained before the thread ends.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender, TrySendError};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use spanbay_base::error::AppError;
use spanbay_base::logging::{LogLevel, log_line};
use spanbay_base::time::now_ms;
use spanbay_model::settings::limits::CAPTURE_MAX_BYTES;
use spanbay_store::{DbConn, DbConnection, write};

use super::auth::SeenTokens;
use crate::llm::capture::{
    BoundedBody, CaptureSource, LogOutcome, RawExchange, redact_exchange_hiding, redact_row_texts,
    redact_text, should_capture,
};
use crate::llm::capture_record::CapturedFrames;
use crate::llm::events::LlmEvent;
use crate::llm::records;
use crate::llm::runtime::LlmRuntime;
use crate::llm::usage::{CostUsage, PriceResolution, RollupDelta};
use crate::llm::{
    records::RequestLogEntry,
    store::{self, LogWrite, PruneLimits},
};

/// Jobs that may wait for the writer.
pub(crate) const LOG_QUEUE: usize = 1024;
/// Jobs a full queue keeps for their usage only: the row is lost, the tokens and cost
/// still reach the rollup. Beyond this the usage is lost too.
const USAGE_OVERFLOW: usize = 4096;
/// `GatewayLogBatch` events are at least this far apart.
const BATCH_EVERY: Duration = Duration::from_millis(100);
/// `ClientsChanged` events (new `last_used`, today's count, "Verified") are at least this far
/// apart: the clients table refreshes every 5 s at most.
const CLIENTS_EVERY: Duration = Duration::from_secs(5);
/// A client's "Verified" instant is written at most this often.
const VERIFIED_EVERY: Duration = Duration::from_secs(30);
/// Retention (log, captures, usage rollup) runs this often when idle...
const MAINTENANCE_EVERY: Duration = Duration::from_secs(3600);
/// ...and after this many inserts.
const PRUNE_EVERY_INSERTS: u32 = 100;
/// Prices cached before the cache restarts.
const MAX_CACHED_PRICES: usize = 1024;
/// Captured bytes that may wait for the writer; at the bound the capture
/// of the next job is dropped and its row kept.
const MAX_QUEUED_CAPTURE_BYTES: u64 = 64 * 1024 * 1024;
/// How long [`LogQueue::shutdown`] waits to hand the writer its stop message.
const STOP_PATIENCE: Duration = Duration::from_secs(5);
/// Maximum queued jobs persisted in one SQLite transaction.
const MAX_WRITE_BATCH: usize = 64;

/// One finished request, as the request path hands it over. Public inside the crate: the chat
/// and stream code build it. Everything in it is bounded and **not yet redacted**.
#[derive(Debug)]
pub(crate) struct LogJob {
    /// The row. `id` is assigned on storage; `request_id`, `client_id`, `client_name`, `peer`
    /// and `source` are stamped by `Context::submit`; cost columns by the writer.
    pub entry: RequestLogEntry,
    /// Token counts for the cost and the rollup; `None` when the provider reported none.
    pub usage: Option<CostUsage>,
    /// The bounded raw exchange; stored (redacted) only when the capture policy says so.
    pub raw: Option<RawExchange>,
    /// Some upstream attempt failed (an `errors only` capture is then written).
    pub any_attempt_failed: bool,
    /// The request's "Keep this exchange in the log" option: an `api` row is captured under
    /// every policy while it is on (the default).
    pub keep_exchange: bool,
}

impl LogJob {
    /// A job for `entry` with no capture, usage taken from the entry's own token counts.
    pub(crate) fn from_entry(entry: RequestLogEntry) -> Self {
        let usage =
            (entry.input_tokens.is_some() || entry.output_tokens.is_some()).then(|| CostUsage {
                input_tokens: entry.input_tokens.unwrap_or(0),
                output_tokens: entry.output_tokens.unwrap_or(0),
                cached_tokens: entry.cached_tokens.unwrap_or(0),
                cache_write_tokens: entry.cache_write_tokens.unwrap_or(0),
                reasoning_tokens: entry.reasoning_tokens.unwrap_or(0),
                tokens_estimated: entry.tokens_estimated,
                // The log keeps no one-hour tier; in-app calls only ask for five-minute writes.
                cache_write_long_tokens: 0,
            });
        Self {
            entry,
            usage,
            raw: None,
            any_attempt_failed: false,
            keep_exchange: true,
        }
    }
}

/// Approximate bytes `raw` holds: bodies, frames, headers and the URL (the hub request is
/// counted as the client body it was decoded from).
fn raw_bytes(raw: &RawExchange) -> u64 {
    let body = |body: &Option<BoundedBody>| body.as_ref().map_or(0, |body| body.text.len());
    let frames = |frames: &Option<CapturedFrames>| {
        frames.as_ref().map_or(0, |frames| {
            frames
                .frames
                .iter()
                .map(|frame| frame.event.len() + frame.data.len())
                .sum()
        })
    };
    let headers = |headers: &[(String, String)]| {
        headers
            .iter()
            .map(|(name, value)| name.len() + value.len())
            .sum::<usize>()
    };
    let hub = if raw.hub_request.is_some() {
        body(&raw.client_req_body)
    } else {
        0
    };
    let total = body(&raw.client_req_body)
        + body(&raw.upstream_req_body)
        + body(&raw.upstream_resp_body)
        + body(&raw.client_resp_body)
        + frames(&raw.upstream_frames)
        + frames(&raw.client_frames)
        + headers(&raw.client_req_headers)
        + headers(&raw.upstream_req_headers)
        + headers(&raw.upstream_resp_headers)
        + headers(&raw.client_resp_headers)
        + raw.upstream_url.len()
        + hub;
    u64::try_from(total).unwrap_or(u64::MAX)
}

enum Message {
    /// A job, the captured bytes it holds in the queue, and a runtime reference that keeps the
    /// writer able to store it after the last other owner is gone.
    Job(Box<LogJob>, u64, Arc<LlmRuntime>),
    /// Everything queued before this message is stored and announced; then the sender is told.
    Flush(mpsc::Sender<()>),
    Stop,
}

/// The request path's side of the writer. One per runtime (see `LlmRuntime::log`): the gateway
/// and the in-process chat client share it, so Chat logs its calls with the gateway stopped. The
/// writer thread holds only a weak reference to the runtime and ends when the queue is dropped
/// (after storing what is queued).
pub(crate) struct LogQueue {
    tx: SyncSender<Message>,
    /// Weak so the runtime's own queue never keeps it alive; every job carries a strong one.
    llm: Weak<LlmRuntime>,
    seen: Arc<SeenTokens>,
    dropped: Arc<AtomicU64>,
    captures_dropped: Arc<AtomicU64>,
    /// Captured bytes waiting in the queue.
    queued_capture_bytes: Arc<AtomicU64>,
    /// Jobs the full queue refused, kept for the rollup.
    overflow: Arc<Mutex<Vec<LogJob>>>,
    writer: Mutex<Option<JoinHandle<()>>>,
}

impl LogQueue {
    /// Starts the writer thread with room for `capacity` waiting jobs. `seen` collects the client
    /// tokens the request path met, which the writer redacts like stored secrets.
    pub(crate) fn spawn(
        llm: Arc<LlmRuntime>,
        seen: Arc<SeenTokens>,
        capacity: usize,
    ) -> Result<Self, AppError> {
        let (tx, rx) = mpsc::sync_channel(capacity);
        let weak = Arc::downgrade(&llm);
        let dropped = Arc::new(AtomicU64::new(0));
        let queued_capture_bytes = Arc::new(AtomicU64::new(0));
        let overflow: Arc<Mutex<Vec<LogJob>>> = Arc::default();
        let captures_dropped = Arc::new(AtomicU64::new(0));
        let writer = Writer::new(
            Arc::downgrade(&llm),
            Arc::clone(&seen),
            Arc::clone(&dropped),
            Arc::clone(&captures_dropped),
            Arc::clone(&queued_capture_bytes),
            Arc::clone(&overflow),
        );
        let handle = std::thread::Builder::new()
            .name("spanbay-gateway-log".to_owned())
            .spawn(move || writer.run(&rx))
            .map_err(|error| {
                AppError::io(format!("cannot start the gateway log writer: {error}"))
            })?;
        Ok(Self {
            tx,
            llm: weak,
            seen,
            dropped,
            captures_dropped,
            queued_capture_bytes,
            overflow,
            writer: Mutex::new(Some(handle)),
        })
    }

    /// Queues `job`. Never blocks; a full queue drops the job's row and counts it but keeps its
    /// usage for the rollup, a queue holding 64 MiB of captures drops the job's capture and
    /// counts that.
    pub(crate) fn submit(&self, mut job: LogJob) {
        let bytes = job.raw.as_ref().map_or(0, raw_bytes);
        if bytes > 0
            && self.queued_capture_bytes.load(Ordering::Relaxed) + bytes > MAX_QUEUED_CAPTURE_BYTES
        {
            job.raw = None;
            self.captures_dropped.fetch_add(1, Ordering::Relaxed);
        }
        let bytes = job.raw.as_ref().map_or(0, raw_bytes);
        let Some(llm) = self.llm.upgrade() else {
            // The runtime and its database are gone: the row is moot.
            self.queued_capture_bytes
                .fetch_sub(bytes, Ordering::Relaxed);
            return;
        };
        self.queued_capture_bytes
            .fetch_add(bytes, Ordering::Relaxed);
        match self.tx.try_send(Message::Job(Box::new(job), bytes, llm)) {
            Ok(()) => {}
            Err(TrySendError::Full(message)) => {
                self.queued_capture_bytes
                    .fetch_sub(bytes, Ordering::Relaxed);
                self.dropped.fetch_add(1, Ordering::Relaxed);
                if let Message::Job(mut job, _, _) = message {
                    job.raw = None;
                    let mut overflow = self.overflow.lock().unwrap_or_else(PoisonError::into_inner);
                    if overflow.len() < USAGE_OVERFLOW {
                        overflow.push(*job);
                    }
                }
            }
            // The writer is gone (shutdown raced a late request): the row is moot.
            Err(TrySendError::Disconnected(_)) => {
                self.queued_capture_bytes
                    .fetch_sub(bytes, Ordering::Relaxed);
            }
        }
    }

    /// Captures lost so far (their rows were kept).
    pub(crate) fn captures_dropped(&self) -> u64 {
        self.captures_dropped.load(Ordering::Relaxed)
    }

    /// Jobs lost so far: the queue was full or the row could not be stored.
    pub(crate) fn dropped(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }

    /// The client tokens seen by the request path (redaction needles of the writer).
    pub(crate) fn seen(&self) -> &Arc<SeenTokens> {
        &self.seen
    }

    /// Waits until everything queued before this call is stored and announced (at most
    /// [`STOP_PATIENCE`]); the writer keeps running. The gateway calls it once its last request
    /// is gone, so a stopped gateway has all its rows in the log.
    pub(crate) fn flush(&self) {
        let (done, wait) = mpsc::channel();
        let give_up = Instant::now() + STOP_PATIENCE;
        let mut message = Message::Flush(done);
        loop {
            match self.tx.try_send(message) {
                Ok(()) => break,
                Err(TrySendError::Disconnected(_)) => return,
                Err(TrySendError::Full(back)) if Instant::now() < give_up => {
                    message = back;
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(TrySendError::Full(_)) => return,
            }
        }
        let _ = wait.recv_timeout(STOP_PATIENCE);
    }

    /// Lets the writer store everything queued, then ends it. Dropping the queue does the same.
    pub(crate) fn shutdown(&self) {
        let Some(handle) = self
            .writer
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        else {
            return;
        };
        let give_up = Instant::now() + STOP_PATIENCE;
        loop {
            match self.tx.try_send(Message::Stop) {
                Ok(()) => break,
                Err(TrySendError::Disconnected(_)) => return,
                Err(TrySendError::Full(_)) if Instant::now() < give_up => {
                    std::thread::sleep(Duration::from_millis(10));
                }
                // A writer stuck for seconds: leave it; it ends when the queue is dropped.
                Err(TrySendError::Full(_)) => return,
            }
        }
        // The last runtime reference may be dropped by the writer thread itself: no self-join.
        if handle.thread().id() != std::thread::current().id() {
            let _ = handle.join();
        }
    }
}

impl Drop for LogQueue {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Price resolutions by `(provider, model)`, valid for one configuration version.
#[derive(Default)]
struct PriceCache {
    version: u64,
    prices: HashMap<(String, String), PriceResolution>,
}

impl PriceCache {
    fn lookup(
        &mut self,
        llm: &LlmRuntime,
        connection: &DbConnection,
        version: u64,
        provider: &str,
        model: &str,
    ) -> Option<PriceResolution> {
        if self.version != version || self.prices.len() >= MAX_CACHED_PRICES {
            self.prices.clear();
            self.version = version;
        }
        let key = (provider.to_owned(), model.to_owned());
        if let Some(price) = self.prices.get(&key) {
            return Some(price.clone());
        }
        // Reuse the runtime's warm PriceBook when already cached for this version (zero SQL);
        // fall back to a targeted lookup when cold so headless gateways don't load the whole book.
        let price = if let Some(book) = llm.cached_price_book() {
            book.resolve_price(provider, model)
        } else {
            // A failed read is not cached: the next row tries again.
            store::resolve_price(connection, provider, model).ok()?
        };
        self.prices.insert(key, price.clone());
        Some(price)
    }
}

/// The names of every provider's extra headers: their values are secrets of any length, so the
/// capture masks them by name (the snapshot is cached until the next `touch`).
fn extra_header_names(llm: &LlmRuntime) -> Result<Vec<String>, AppError> {
    let snapshot = llm.snapshot_blocking()?;
    let mut names: Vec<String> = snapshot
        .providers
        .values()
        .flat_map(|provider| provider.quirks.extra_headers.keys().cloned())
        .collect();
    names.sort_unstable();
    names.dedup();
    Ok(names)
}

fn capture_source(source: &str) -> CaptureSource {
    match source {
        "api" => CaptureSource::Api,
        "agent" => CaptureSource::Agent,
        "probe" => CaptureSource::Probe,
        _ => CaptureSource::Gateway,
    }
}

fn log_outcome(outcome: &str) -> LogOutcome {
    match outcome {
        "success" => LogOutcome::Success,
        "canceled" => LogOutcome::Canceled,
        _ => LogOutcome::Failure,
    }
}

struct Writer {
    llm: Weak<LlmRuntime>,
    seen: Arc<SeenTokens>,
    dropped: Arc<AtomicU64>,
    captures_dropped: Arc<AtomicU64>,
    queued_capture_bytes: Arc<AtomicU64>,
    overflow: Arc<Mutex<Vec<LogJob>>>,
    connection: Option<DbConn>,
    /// Stored rows not yet announced.
    pending: Vec<RequestLogEntry>,
    last_batch: Option<Instant>,
    inserts_since_prune: u32,
    next_maintenance: Instant,
    /// A stored row named a client since the last `ClientsChanged`.
    clients_dirty: bool,
    last_clients_event: Option<Instant>,
    /// When each client's "Verified" instant was last written.
    verified_marks: HashMap<String, Instant>,
    prices: PriceCache,
    /// Cached sorted provider extra header names keyed by `llm.version()`.
    extra_headers_cache: Option<(u64, Vec<String>)>,
    /// Running estimate of stored capture bytes; invalidated on prune, confirmed against SQLite
    /// only when crossing `CAPTURE_MAX_BYTES`.
    capture_bytes_estimate: Option<u64>,
}

impl Writer {
    fn new(
        llm: Weak<LlmRuntime>,
        seen: Arc<SeenTokens>,
        dropped: Arc<AtomicU64>,
        captures_dropped: Arc<AtomicU64>,
        queued_capture_bytes: Arc<AtomicU64>,
        overflow: Arc<Mutex<Vec<LogJob>>>,
    ) -> Self {
        Self {
            llm,
            seen,
            dropped,
            captures_dropped,
            queued_capture_bytes,
            overflow,
            connection: None,
            pending: Vec::new(),
            last_batch: None,
            inserts_since_prune: 0,
            next_maintenance: Instant::now() + MAINTENANCE_EVERY,
            clients_dirty: false,
            last_clients_event: None,
            verified_marks: HashMap::new(),
            prices: PriceCache::default(),
            extra_headers_cache: None,
            capture_bytes_estimate: None,
        }
    }
    /// The runtime, while it lives (the writer must not keep it alive).
    fn runtime(&self) -> Option<Arc<LlmRuntime>> {
        self.llm.upgrade()
    }

    fn run(mut self, rx: &Receiver<Message>) {
        self.maintain();
        let mut batch: Vec<(LogJob, Arc<LlmRuntime>)> = Vec::with_capacity(MAX_WRITE_BATCH);
        loop {
            let mut flush_done: Option<mpsc::Sender<()>> = None;
            let mut stop = false;
            match rx.recv_timeout(self.wait()) {
                Ok(Message::Job(job, bytes, llm)) => {
                    self.queued_capture_bytes
                        .fetch_sub(bytes, Ordering::Relaxed);
                    batch.push((*job, llm));
                    while batch.len() < MAX_WRITE_BATCH {
                        match rx.try_recv() {
                            Ok(Message::Job(next_job, next_bytes, next_llm)) => {
                                self.queued_capture_bytes
                                    .fetch_sub(next_bytes, Ordering::Relaxed);
                                batch.push((*next_job, next_llm));
                            }
                            Ok(Message::Flush(done)) => {
                                flush_done = Some(done);
                                break;
                            }
                            Ok(Message::Stop) | Err(mpsc::TryRecvError::Disconnected) => {
                                stop = true;
                                break;
                            }
                            Err(mpsc::TryRecvError::Empty) => break,
                        }
                    }
                    self.write_batch(&mut batch);
                }
                Ok(Message::Flush(done)) => {
                    flush_done = Some(done);
                }
                Ok(Message::Stop) => break,
                Err(RecvTimeoutError::Disconnected) => {
                    // The queue was dropped without a stop message (a full channel made
                    // `shutdown` give up): store everything still queued before ending.
                    while let Ok(message) = rx.try_recv() {
                        if let Message::Job(job, bytes, llm) = message {
                            self.queued_capture_bytes
                                .fetch_sub(bytes, Ordering::Relaxed);
                            batch.push((*job, llm));
                        }
                    }
                    self.write_batch(&mut batch);
                    break;
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
            self.roll_up_overflow();
            if let Some(done) = flush_done {
                self.flush();
                let _ = done.send(());
            }
            if stop || self.llm.strong_count() == 0 {
                break;
            }
            self.tick();
        }
        self.roll_up_overflow();
        self.flush();
    }

    /// The usage of the jobs a full queue refused goes into the rollup; their rows stay lost.
    fn roll_up_overflow(&mut self) {
        let jobs =
            std::mem::take(&mut *self.overflow.lock().unwrap_or_else(PoisonError::into_inner));
        if jobs.is_empty() {
            return;
        }
        let Some(llm) = self.runtime() else {
            return;
        };
        let (version, tz_offset_minutes) = (llm.version(), llm.tz_offset_minutes());
        if self.connection().is_none() {
            return;
        }
        // Apply the same redaction / fail-closed policy as `write_batch` so overflow rollup
        // labels (`model`, `alias`) never bypass secret protection.
        let needles = match llm.secrets().try_active_redaction_needles() {
            Ok(mut needles) => {
                needles.extend(self.seen.snapshot());
                Some(needles)
            }
            Err(_) => {
                log_line(
                    LogLevel::Warn,
                    "gateway.log",
                    "secret store unreadable, overflow rollup labels withheld",
                );
                None
            }
        };
        let Some(connection) = self.connection.as_ref() else {
            return;
        };
        let mut deltas = Vec::with_capacity(jobs.len());
        for LogJob {
            mut entry, usage, ..
        } in jobs
        {
            if !counts_in_usage(&entry) {
                continue;
            }
            let mut delta = priced_delta(
                &mut self.prices,
                &llm,
                connection,
                version,
                tz_offset_minutes,
                &mut entry,
                usage.as_ref(),
            );
            sanitize_rollup_labels(&mut delta, needles.as_deref());
            deltas.push(delta);
        }
        // Best effort, like the rows they stand for, in one WAL transaction.
        if let Err(error) = write(connection, |tx| store::upsert_rollup_batch(tx, &deltas)) {
            log_line(
                LogLevel::Warn,
                "llm.gateway",
                &format!("overflow rollups not stored: {error}"),
            );
        }
    }
    /// How long to wait for the next job before something else is due.
    fn wait(&self) -> Duration {
        let now = Instant::now();
        let mut due = self.next_maintenance;
        if !self.pending.is_empty() {
            due = due.min(self.batch_due(now));
        }
        if self.clients_dirty {
            due = due.min(self.clients_due(now));
        }
        due.saturating_duration_since(now)
    }

    /// When the next batch may go out: `now` when none went yet (a later clock reading would
    /// never compare as due against the `now` the caller holds).
    fn batch_due(&self, now: Instant) -> Instant {
        self.last_batch.map_or(now, |at| at + BATCH_EVERY)
    }

    /// When the next `ClientsChanged` may go out (see [`Writer::batch_due`]).
    fn clients_due(&self, now: Instant) -> Instant {
        self.last_clients_event.map_or(now, |at| at + CLIENTS_EVERY)
    }

    fn tick(&mut self) {
        let now = Instant::now();
        if !self.pending.is_empty() && now >= self.batch_due(now) {
            self.flush();
        }
        if self.clients_dirty && now >= self.clients_due(now) {
            self.clients_dirty = false;
            self.last_clients_event = Some(now);
            if let Some(llm) = self.runtime() {
                llm.emit(LlmEvent::ClientsChanged);
            }
        }
        if now >= self.next_maintenance {
            self.maintain();
        }
    }

    /// A stored row names a client: its `last_used` and today's count moved, and a passed gateway
    /// request is the client's "Verified" instant (written at most every
    /// [`VERIFIED_EVERY`] per client, so a busy client costs no write per request).
    fn note_client(&mut self, entry: &RequestLogEntry) {
        let Some(client) = entry.client_id.as_deref().filter(|id| !id.is_empty()) else {
            return;
        };
        self.clients_dirty = true;
        if entry.source != "gateway" {
            return;
        }
        // The first request counts once it finished (model allowed, upstream answered).
        if let (Some(llm), Some(request_id)) = (self.runtime(), entry.request_id.as_deref()) {
            llm.services
                .client_watch
                .first_requests
                .mark(client, request_id, entry.status);
        }
        if !(200..300).contains(&entry.status) {
            return;
        }
        let now = Instant::now();
        if self
            .verified_marks
            .get(client)
            .is_some_and(|at| now.duration_since(*at) < VERIFIED_EVERY)
        {
            return;
        }
        self.verified_marks.insert(client.to_owned(), now);
        if let Some(connection) = self.connection.as_ref() {
            // A failed write only leaves the client unverified until the next passed request.
            let _ = write(connection, |tx| {
                store::mark_client_verified(tx, client, entry.ts_ms)
            });
        }
    }

    /// Announces the stored rows as one batch.
    fn flush(&mut self) {
        if self.pending.is_empty() {
            return;
        }
        self.last_batch = Some(Instant::now());
        let entries = std::mem::take(&mut self.pending);
        if let Some(llm) = self.runtime() {
            llm.emit(LlmEvent::GatewayLogBatch { entries });
        }
    }

    fn connection(&mut self) -> Option<&DbConnection> {
        if self.connection.is_none() {
            self.connection = self.runtime().and_then(|llm| llm.conn().ok());
        }
        self.connection.as_deref()
    }

    /// Retention of the log, the captures and the usage rollup.
    fn maintain(&mut self) {
        self.next_maintenance = Instant::now() + MAINTENANCE_EVERY;
        self.prune_log();
        let Some(llm) = self.runtime() else {
            return;
        };
        let retention = llm.settings().ai.providers.usage_retention_days;
        if let Some(connection) = self.connection() {
            // Best effort: a failed prune is retried at the next trigger.
            let _ = write(connection, |tx| store::prune_usage(tx, retention, now_ms()));
        }
    }

    /// Cached provider extra header names for the current config version.
    fn cached_extra_header_names(&mut self, llm: &LlmRuntime, version: u64) -> Option<&[String]> {
        let stale = self
            .extra_headers_cache
            .as_ref()
            .is_none_or(|(cached_ver, _)| *cached_ver != version);
        if stale {
            // Never cache a failed snapshot read: stale or empty header names would leak custom
            // provider auth headers into captures until the next config change.
            let names = extra_header_names(llm).ok()?;
            self.extra_headers_cache = Some((version, names));
        }
        self.extra_headers_cache
            .as_ref()
            .map(|(_, names)| names.as_slice())
    }

    /// The stored captures passed the byte cap (a prune brings them back under it).
    fn captures_over_cap(&mut self, added_bytes: u64) -> bool {
        let est = match self.capture_bytes_estimate {
            Some(current) => current.saturating_add(added_bytes),
            None => {
                let Some(total) = self
                    .connection()
                    .and_then(|connection| store::capture_bytes_total(connection).ok())
                else {
                    return false;
                };
                total
            }
        };
        self.capture_bytes_estimate = Some(est);
        if est <= CAPTURE_MAX_BYTES {
            return false;
        }
        // Confirm against SQLite (other actions may have deleted captures since our estimate).
        let Some(actual) = self
            .connection()
            .and_then(|connection| store::capture_bytes_total(connection).ok())
        else {
            self.capture_bytes_estimate = None;
            return false;
        };
        self.capture_bytes_estimate = Some(actual);
        actual > CAPTURE_MAX_BYTES
    }

    fn prune_log(&mut self) {
        self.inserts_since_prune = 0;
        self.capture_bytes_estimate = None;
        let limits = PruneLimits::default();
        if let Some(connection) = self.connection() {
            let _ = write(connection, |tx| store::prune_log(tx, &limits, now_ms()));
        }
    }

    /// Redacts, prices, rolls up and stores a batch of queued jobs in one SQLite transaction.
    fn write_batch(&mut self, jobs: &mut Vec<(LogJob, Arc<LlmRuntime>)>) {
        let Some((_, queued_with)) = jobs.first() else {
            return;
        };
        // Jobs keep their runtime alive until they are stored; the runtime may still be alive for
        // the rest of the queue after this batch.
        let llm = Arc::clone(queued_with);
        let version = llm.version();
        let tz_offset_minutes = llm.tz_offset_minutes();
        let capture_mode = llm.settings().ai.gateway.capture_mode;

        struct PreparedJob {
            entry: RequestLogEntry,
            usage: Option<CostUsage>,
            raw: Option<RawExchange>,
            needs_redaction: bool,
        }
        let mut prepared = Vec::with_capacity(jobs.len());
        let mut any_needs_redaction = false;
        let mut any_has_capture = false;
        for (job, _) in jobs.drain(..) {
            let wanted = should_capture(
                capture_mode,
                capture_source(&job.entry.source),
                job.entry.status,
                log_outcome(&job.entry.outcome),
                job.any_attempt_failed,
                job.keep_exchange,
            );
            let capture = job.raw.filter(|_| wanted);
            let has_attempts = job.entry.attempts.as_array().is_some_and(|a| !a.is_empty());
            let has_free_names = !job.entry.requested_model.is_empty()
                || job.entry.provider_name.is_some()
                || job.entry.upstream_model.is_some()
                || job.entry.client_name.is_some()
                || job.entry.alias.is_some()
                || job.entry.upstream_request_id.is_some();
            let needs_redaction =
                capture.is_some() || job.entry.error.is_some() || has_attempts || has_free_names;
            any_needs_redaction |= needs_redaction;
            any_has_capture |= capture.is_some();
            prepared.push(PreparedJob {
                entry: job.entry,
                usage: job.usage,
                raw: capture,
                needs_redaction,
            });
        }

        // Read at most once per batch; an unreadable store fails closed: captures are dropped
        // AND free-text error/attempt strings are replaced with a static notice so no unredacted
        // upstream secret echo can reach the database.
        let needles = if any_needs_redaction {
            match llm.secrets().try_active_redaction_needles() {
                Ok(mut needles) => {
                    needles.extend(self.seen.snapshot());
                    Some(needles)
                }
                Err(_) => {
                    if any_has_capture {
                        for job in &mut prepared {
                            if job.raw.take().is_some() {
                                self.captures_dropped.fetch_add(1, Ordering::Relaxed);
                            }
                        }
                    }
                    log_line(
                        LogLevel::Warn,
                        "gateway.log",
                        "secret store unreadable, captures dropped and free text withheld",
                    );
                    None
                }
            }
        } else {
            Some(Vec::new())
        };
        // Fail closed on snapshot read failure: drop this batch's captures rather than persisting
        // headers without knowing every provider's configured `extra_headers` names.
        let hidden: Option<Vec<String>> = if any_has_capture {
            self.cached_extra_header_names(&llm, version)
                .map(<[String]>::to_vec)
        } else {
            Some(Vec::new())
        };

        struct StagedJob {
            entry: RequestLogEntry,
            usage: Option<CostUsage>,
            captured: Option<crate::llm::capture_record::CapturedExchange>,
            rollup: Option<RollupDelta>,
        }
        let mut staged = Vec::with_capacity(prepared.len());
        for mut item in prepared {
            if item.needs_redaction
                && let Some(needles) = needles.as_deref()
            {
                redact_row_texts(item.entry.error.as_mut(), &mut item.entry.attempts, needles);
            }
            let captured =
                needles
                    .as_deref()
                    .zip(hidden.as_deref())
                    .and_then(|(needles, hidden)| {
                        item.raw
                            .map(|raw| redact_exchange_hiding(raw, needles, hidden).0)
                    });
            staged.push(StagedJob {
                entry: item.entry,
                usage: item.usage,
                captured,
                rollup: None,
            });
        }

        if self.connection().is_none() {
            self.dropped
                .fetch_add(staged.len() as u64, Ordering::Relaxed);
            return;
        }
        let results = {
            let Some(connection) = self.connection.as_ref() else {
                return;
            };
            for item in &mut staged {
                if counts_in_usage(&item.entry) {
                    item.rollup = Some(priced_delta(
                        &mut self.prices,
                        &llm,
                        connection,
                        version,
                        tz_offset_minutes,
                        &mut item.entry,
                        item.usage.as_ref(),
                    ));
                }
            }
            // Price with the real target first; redact (normal mode) or withhold (fail-closed)
            // free-text display names and rollup labels before any persistence or announcement so
            // normal mode is never weaker than fail-closed mode.
            match needles.as_deref() {
                Some(needles) => {
                    for item in &mut staged {
                        redact_row_names(&mut item.entry, needles);
                        if let Some(delta) = &mut item.rollup {
                            sanitize_rollup_labels(delta, Some(needles));
                        }
                    }
                }
                None => {
                    for item in &mut staged {
                        withhold_row_texts(&mut item.entry);
                        if let Some(delta) = &mut item.rollup {
                            sanitize_rollup_labels(delta, None);
                        }
                    }
                }
            }
            let writes: Vec<LogWrite<'_>> = staged
                .iter()
                .map(|item| LogWrite {
                    entry: &item.entry,
                    capture: item.captured.as_ref(),
                    rollup: item.rollup.as_ref(),
                })
                .collect();
            let mut results = match write(connection, |tx| store::insert_log_batch(tx, &writes)) {
                Ok(res) => res,
                Err(_) => {
                    self.dropped
                        .fetch_add(staged.len() as u64, Ordering::Relaxed);
                    return;
                }
            };
            drop(writes);
            // Defence against a colliding `request_id`: retry once under a fresh id so neither
            // the log row nor its usage rollup is lost.
            for (item, res) in staged.iter_mut().zip(&mut results) {
                if res.is_err()
                    && item.entry.request_id.as_deref().is_some_and(|id| {
                        matches!(store::log_id_for_request_id(connection, id), Ok(Some(_)))
                    })
                {
                    item.entry.request_id = Some(store::new_request_id());
                    *res = write(connection, |tx| {
                        store::insert_log(
                            tx,
                            &LogWrite {
                                entry: &item.entry,
                                capture: item.captured.as_ref(),
                                rollup: item.rollup.as_ref(),
                            },
                        )
                    });
                }
            }
            results
        };

        let mut added_capture_bytes: u64 = 0;
        for (mut item, res) in staged.into_iter().zip(results) {
            let Ok(id) = res else {
                self.dropped.fetch_add(1, Ordering::Relaxed);
                continue;
            };
            item.entry.id = id;
            if let Some(cap) = &item.captured {
                item.entry.has_capture = true;
                added_capture_bytes = added_capture_bytes.saturating_add(cap.bytes_total);
            }
            self.note_client(&item.entry);
            // The announced row equals the one a read returns, derived words included.
            records::derive_log_reason(&mut item.entry);
            self.pending.push(item.entry);
            self.inserts_since_prune = self.inserts_since_prune.saturating_add(1);
        }
        if self.inserts_since_prune >= PRUNE_EVERY_INSERTS
            || (added_capture_bytes > 0 && self.captures_over_cap(added_capture_bytes))
        {
            self.prune_log();
        }
    }
}

/// Static placeholder stored in place of upstream free text when the secret store cannot be read.
const REDACTION_UNAVAILABLE_TEXT: &str =
    "[redaction unavailable: text withheld because the secret store could not be read]";

/// Redacts free-text display names of a log row with `needles` after pricing has already resolved
/// against the real model id.
fn redact_row_names(entry: &mut RequestLogEntry, needles: &[String]) {
    if !entry.requested_model.is_empty() {
        entry.requested_model = redact_text(&entry.requested_model, needles).0;
    }
    for text in [
        &mut entry.provider_name,
        &mut entry.upstream_model,
        &mut entry.client_name,
        &mut entry.alias,
        &mut entry.upstream_request_id,
    ]
    .into_iter()
    .flatten()
    {
        *text = redact_text(text, needles).0;
    }
}

/// Sanitizes rollup label columns (`model`, `alias`): redacts with `needles` when available, or
/// replaces non-empty labels with [`REDACTION_UNAVAILABLE_TEXT`] when the secret store is
/// unreadable.
fn sanitize_rollup_labels(delta: &mut RollupDelta, needles: Option<&[String]>) {
    match needles {
        Some(needles) => {
            if !delta.model.is_empty() {
                delta.model = redact_text(&delta.model, needles).0;
            }
            if !delta.alias.is_empty() {
                delta.alias = redact_text(&delta.alias, needles).0;
            }
        }
        None => {
            if !delta.model.is_empty() {
                delta.model = REDACTION_UNAVAILABLE_TEXT.to_owned();
            }
            if !delta.alias.is_empty() {
                delta.alias = REDACTION_UNAVAILABLE_TEXT.to_owned();
            }
        }
    }
}

/// Replaces free-text strings of a log row when redaction needles could not be loaded, preserving
/// only constrained internal IDs (`provider_id`, `key_id`, `client_id`, `request_id`,
/// `session_id`, `run_id`, `message_id`), protocols, statuses, outcomes, latencies and
/// `retry_after_s`. Free-text display names (`provider_name`, `requested_model`, `upstream_model`,
/// `client_name`, `alias`, `attempts[].provider`, `attempts[].model`, `attempts[].error`) may
/// originate from variable-expanded custom URLs or user input and are withheld.
fn withhold_row_texts(entry: &mut RequestLogEntry) {
    const STRUCTURED_KEYS: &[&str] = &[
        "key_id",
        "protocol",
        "status",
        "outcome",
        "latency_ms",
        "retry_after_s",
    ];
    if let Some(error) = &mut entry.error {
        *error = REDACTION_UNAVAILABLE_TEXT.to_owned();
    }
    if !entry.requested_model.is_empty() {
        entry.requested_model = REDACTION_UNAVAILABLE_TEXT.to_owned();
    }
    for text in [
        &mut entry.provider_name,
        &mut entry.upstream_model,
        &mut entry.client_name,
        &mut entry.alias,
        &mut entry.upstream_request_id,
    ]
    .into_iter()
    .flatten()
    {
        *text = REDACTION_UNAVAILABLE_TEXT.to_owned();
    }
    if let Some(rows) = entry.attempts.as_array_mut() {
        for row in rows {
            if let Some(map) = row.as_object_mut() {
                for (key, value) in map.iter_mut() {
                    if !STRUCTURED_KEYS.contains(&key.as_str()) {
                        withhold_value_strings(value);
                    }
                }
            } else {
                withhold_value_strings(row);
            }
        }
    } else {
        withhold_value_strings(&mut entry.attempts);
    }
}

fn withhold_value_strings(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::String(text) => *text = REDACTION_UNAVAILABLE_TEXT.to_owned(),
        serde_json::Value::Array(items) => items.iter_mut().for_each(withhold_value_strings),
        // Unconstrained object keys can contain free text too.
        serde_json::Value::Object(_) => {
            *value = serde_json::Value::String(REDACTION_UNAVAILABLE_TEXT.to_owned())
        }
        serde_json::Value::Null | serde_json::Value::Bool(_) | serde_json::Value::Number(_) => {}
    }
}

/// Whether `entry` was routed to a configured provider and belongs in usage statistics.
/// Pre-routing refusals (bad token, unknown model, quota, body too large) and ad-hoc custom URLs
/// remain in `llm_request_log` for debugging, never as a synthetic "Unrouted" provider in rollups.
fn counts_in_usage(entry: &RequestLogEntry) -> bool {
    entry
        .provider_id
        .as_deref()
        .is_some_and(|id| !id.is_empty())
}

/// Prices `entry` (its cost columns and `price_source`, C-$5) and returns its rollup delta.
fn priced_delta(
    prices: &mut PriceCache,
    llm: &LlmRuntime,
    connection: &DbConnection,
    version: u64,
    tz_offset_minutes: i16,
    entry: &mut RequestLogEntry,
    usage: Option<&CostUsage>,
) -> RollupDelta {
    let resolution = entry
        .provider_id
        .as_deref()
        .zip(entry.upstream_model.as_deref())
        .and_then(|(provider, model)| prices.lookup(llm, connection, version, provider, model))
        .unwrap_or_default();
    records::book_entry(entry, &resolution, usage, tz_offset_minutes)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use std::sync::Arc;

    use spanbay_base::time::now_ms;
    use spanbay_store::write;

    use super::{LogJob, LogQueue};
    use crate::llm::{
        records::{self, RequestLogEntry},
        store,
    };

    // A full queue costs log rows, never the usage behind them.
    #[test]
    fn a_full_queue_loses_rows_but_never_their_usage() {
        let h = super::super::tests::Harness::build(|_| {});
        let queue = LogQueue::spawn(Arc::clone(&h.llm), Arc::default(), 1).unwrap();
        for _ in 0..200 {
            queue.submit(LogJob::from_entry(RequestLogEntry {
                ts_ms: now_ms(),
                source: "gateway".into(),
                provider_id: Some("p".into()),
                status: 200,
                outcome: "success".into(),
                requested_model: "m".into(),
                input_tokens: Some(10),
                output_tokens: Some(1),
                ..RequestLogEntry::default()
            }));
        }
        queue.flush();
        assert!(queue.dropped() > 0, "the queue never filled");
        let rows = store::today_gateway_rows(&h.db, now_ms(), h.llm.tz_offset_minutes()).unwrap();
        let requests: u64 = rows.iter().map(|row| row.requests).sum();
        let input: u64 = rows.iter().map(|row| row.input_tokens).sum();
        assert_eq!((requests, input), (200, 2000));
    }

    #[test]
    fn unrouted_rows_are_logged_but_excluded_from_usage_rollups() {
        let h = super::super::tests::Harness::build(|_| {});
        let queue = LogQueue::spawn(Arc::clone(&h.llm), Arc::default(), 16).unwrap();
        queue.submit(LogJob::from_entry(RequestLogEntry {
            ts_ms: now_ms(),
            source: "gateway".into(),
            provider_id: None,
            status: 401,
            outcome: "failure".into(),
            requested_model: String::new(),
            error: Some("bad token".into()),
            ..RequestLogEntry::default()
        }));
        queue.submit(LogJob::from_entry(RequestLogEntry {
            ts_ms: now_ms(),
            source: "agent".into(),
            provider_id: Some("p".into()),
            key_id: Some("k".into()),
            status: 200,
            outcome: "success".into(),
            requested_model: "p/m".into(),
            upstream_model: Some("m".into()),
            input_tokens: Some(12),
            output_tokens: Some(4),
            ..RequestLogEntry::default()
        }));
        queue.flush();
        let logged = store::list_log(&h.db, &records::LogPage::default()).unwrap();
        assert_eq!(logged.len(), 2, "both rows stay in the call log");
        let daily: i64 =
            h.db.query_row("SELECT COUNT(*) FROM llm_usage_daily", [], |r| r.get(0))
                .unwrap();
        let minute: i64 =
            h.db.query_row("SELECT COUNT(*) FROM llm_usage_minute", [], |r| r.get(0))
                .unwrap();
        let failures: i64 =
            h.db.query_row("SELECT COUNT(*) FROM llm_usage_failures", [], |r| r.get(0))
                .unwrap();
        assert_eq!((daily, minute, failures), (1, 1, 0));
    }

    #[test]
    fn batched_writes_persist_rows_rollups_and_isolate_invalid_rows() {
        let h = super::super::tests::Harness::build(|_| {});
        let queue = LogQueue::spawn(Arc::clone(&h.llm), Arc::default(), 256).unwrap();
        let ts = now_ms();
        for i in 0..40_i64 {
            // Interleave an invalid source row in the middle of the batch: per-row savepoints
            // must isolate it without rolling back valid neighbours or their rollups.
            if i == 20 {
                queue.submit(LogJob::from_entry(RequestLogEntry {
                    ts_ms: ts + i,
                    source: "invalid-source".into(),
                    provider_id: Some("p".into()),
                    status: 200,
                    outcome: "success".into(),
                    requested_model: "m".into(),
                    input_tokens: Some(999),
                    output_tokens: Some(999),
                    ..RequestLogEntry::default()
                }));
            }
            queue.submit(LogJob::from_entry(RequestLogEntry {
                ts_ms: ts + i,
                source: "gateway".into(),
                provider_id: Some("p".into()),
                upstream_model: Some("m".into()),
                status: 200,
                outcome: "success".into(),
                requested_model: "m".into(),
                request_id: Some(format!("rq-batch-{i}")),
                input_tokens: Some(10),
                output_tokens: Some(5),
                ..RequestLogEntry::default()
            }));
        }
        queue.flush();
        assert_eq!(queue.dropped(), 1, "only the invalid-source row is dropped");
        let rows = store::today_gateway_rows(&h.db, ts, h.llm.tz_offset_minutes()).unwrap();
        let requests: u64 = rows.iter().map(|r| r.requests).sum();
        let input: u64 = rows.iter().map(|r| r.input_tokens).sum();
        let output: u64 = rows.iter().map(|r| r.output_tokens).sum();
        assert_eq!((requests, input, output), (40, 400, 200));
    }

    #[test]
    fn snapshot_failure_does_not_poison_extra_headers_cache_or_leak_capture() {
        use spanbay_model::settings::Settings;
        use spanbay_store::Db;

        use crate::llm::capture::RawExchange;
        use crate::llm::runtime::LlmRuntime;
        use crate::llm::wire::Protocol;

        let h = super::super::tests::Harness::build(|_| {});
        let broken_llm = Arc::new(
            LlmRuntime::new(
                Db::open_in_memory().unwrap(),
                Arc::new(Settings::default()),
                Arc::clone(h.llm.secrets()),
            )
            .unwrap(),
        );
        let mut writer = super::Writer::new(
            Arc::downgrade(&broken_llm),
            Arc::default(),
            Arc::default(),
            Arc::default(),
            Arc::default(),
            Arc::default(),
        );
        // Give the writer a live SQLite connection while `broken_llm.snapshot_blocking()` fails.
        writer.connection = Some(h.llm.conn().unwrap());
        let mut job = LogJob::from_entry(RequestLogEntry {
            ts_ms: now_ms(),
            source: "api".into(),
            provider_id: Some("p".into()),
            status: 200,
            outcome: "success".into(),
            requested_model: "m".into(),
            ..RequestLogEntry::default()
        });
        job.raw = Some(RawExchange {
            request_log_id: 0,
            ts_ms: now_ms(),
            client_protocol: Protocol::OpenaiChat,
            client_req_headers: Vec::new(),
            client_req_body: None,
            hub_request: None,
            upstream_url: "https://example.test/v1/chat/completions".into(),
            upstream_req_headers: vec![("x-custom-secret".into(), "plain-value".into())],
            upstream_req_body: None,
            upstream_status: Some(200),
            upstream_resp_headers: Vec::new(),
            upstream_resp_body: None,
            client_resp_headers: Vec::new(),
            client_resp_body: None,
            upstream_frames: None,
            client_frames: None,
            translation_notes: Vec::new(),
            timing: Default::default(),
        });
        let mut batch = vec![(job, Arc::clone(&broken_llm))];
        writer.write_batch(&mut batch);

        assert!(
            writer.extra_headers_cache.is_none(),
            "snapshot failure must not poison extra_headers_cache"
        );
        let rows = store::list_log(&h.db, &records::LogPage::default()).unwrap();
        assert_eq!(rows.len(), 1, "log row itself is still persisted");
        assert!(
            !rows[0].has_capture,
            "capture must be dropped rather than written without extra header names"
        );
        let captures: i64 =
            h.db.query_row("SELECT COUNT(*) FROM llm_debug_captures", [], |r| r.get(0))
                .unwrap();
        assert_eq!(captures, 0);

        // Once a healthy runtime answers, the cache populates cleanly for its version.
        let names = writer.cached_extra_header_names(&h.llm, h.llm.version());
        assert!(names.is_some());
        assert!(writer.extra_headers_cache.is_some());
    }

    #[test]
    fn batched_writes_derive_log_reason_and_retry_duplicate_request_ids() {
        use spanbay_model::events::Sequenced;

        use crate::llm::events::LlmEvent;

        let h = super::super::tests::Harness::build(|_| {});
        let (tx, rx) = std::sync::mpsc::channel();
        let _sub = h
            .llm
            .events()
            .subscribe(
                None,
                Arc::new(move |ev: Sequenced<LlmEvent>| {
                    if let LlmEvent::GatewayLogBatch { entries } = ev.event {
                        for entry in entries {
                            let _ = tx.send(entry);
                        }
                    }
                    true
                }),
            )
            .unwrap();
        let queue = LogQueue::spawn(Arc::clone(&h.llm), Arc::default(), 64).unwrap();
        let ts = now_ms();
        // Failed refusal + rate-limit retry_after_s must carry derived `reason` and `retry_after_s`.
        queue.submit(LogJob::from_entry(RequestLogEntry {
            ts_ms: ts,
            source: "gateway".into(),
            status: 401,
            outcome: "failure".into(),
            error: Some("token_unknown".into()),
            ..RequestLogEntry::default()
        }));
        queue.submit(LogJob::from_entry(RequestLogEntry {
            ts_ms: ts + 1,
            source: "gateway".into(),
            provider_id: Some("p".into()),
            upstream_model: Some("m".into()),
            status: 429,
            outcome: "failure".into(),
            attempts: serde_json::json!([{"outcome": "failure", "retry_after_s": 17}]),
            ..RequestLogEntry::default()
        }));
        // Two rows colliding on the same `request_id`: the second retries with a fresh id.
        for i in 0..2 {
            queue.submit(LogJob::from_entry(RequestLogEntry {
                ts_ms: ts + 2 + i,
                source: "gateway".into(),
                provider_id: Some("p".into()),
                upstream_model: Some("m".into()),
                status: 200,
                outcome: "success".into(),
                requested_model: "m".into(),
                request_id: Some("rq-dup-collision".into()),
                input_tokens: Some(10),
                output_tokens: Some(5),
                ..RequestLogEntry::default()
            }));
        }
        queue.flush();
        assert_eq!(
            queue.dropped(),
            0,
            "duplicate request_id must be retried, not dropped"
        );

        let mut announced = Vec::new();
        while let Ok(entry) = rx.try_recv() {
            announced.push(entry);
        }
        assert_eq!(announced.len(), 4);
        assert_eq!(announced[0].reason.as_deref(), Some("token unknown"));
        assert_eq!(announced[1].retry_after_s, Some(17));
        assert_eq!(announced[1].reason.as_deref(), Some("retry-after 17"));
        assert_ne!(announced[2].request_id, announced[3].request_id);

        let rows = store::today_gateway_rows(&h.db, ts, h.llm.tz_offset_minutes()).unwrap();
        let input: u64 = rows.iter().map(|r| r.input_tokens).sum();
        assert_eq!(input, 20, "both colliding rows must reach usage rollups");
    }

    #[test]
    fn captures_over_cap_keeps_estimate_unset_when_query_fails() {
        use spanbay_model::settings::Settings;
        use spanbay_model::settings::limits::CAPTURE_MAX_BYTES;
        use spanbay_store::Db;

        use crate::llm::runtime::LlmRuntime;

        let h = super::super::tests::Harness::build(|_| {});
        let broken_llm = Arc::new(
            LlmRuntime::new(
                Db::open_in_memory().unwrap(),
                Arc::new(Settings::default()),
                Arc::clone(h.llm.secrets()),
            )
            .unwrap(),
        );
        let mut writer = super::Writer::new(
            Arc::downgrade(&broken_llm),
            Arc::default(),
            Arc::default(),
            Arc::default(),
            Arc::default(),
            Arc::default(),
        );
        assert!(!writer.captures_over_cap(1024));
        assert!(
            writer.capture_bytes_estimate.is_none(),
            "failed initial total query must not cache Some(0)"
        );

        writer.capture_bytes_estimate = Some(CAPTURE_MAX_BYTES + 1);
        assert!(!writer.captures_over_cap(1));
        assert!(
            writer.capture_bytes_estimate.is_none(),
            "failed confirmation query must clear stale estimate"
        );
    }

    #[test]
    fn an_unreadable_secret_store_drops_captures_and_withholds_free_text() {
        use spanbay_base::error::AppError;
        use spanbay_base::secrets::{SecretHint, SecretStore};
        use spanbay_model::settings::Settings;
        use spanbay_store::Db;

        use crate::llm::capture::RawExchange;
        use crate::llm::runtime::LlmRuntime;

        struct BrokenSecrets;
        impl SecretStore for BrokenSecrets {
            fn get(&self, _: &str) -> Result<Option<String>, AppError> {
                Err(AppError::database("vault offline"))
            }
            fn put(&self, _: &str, _: &str) -> Result<SecretHint, AppError> {
                Err(AppError::database("vault offline"))
            }
            fn delete(&self, _: &str) -> Result<bool, AppError> {
                Err(AppError::database("vault offline"))
            }
            fn hint(&self, _: &str) -> Result<SecretHint, AppError> {
                Err(AppError::database("vault offline"))
            }
            fn active_redaction_needles(&self) -> Vec<String> {
                Vec::new()
            }
            fn try_active_redaction_needles(&self) -> Result<Vec<String>, AppError> {
                Err(AppError::database("vault offline"))
            }
        }

        let h = super::super::tests::Harness::build(|_| {});
        let model = "m/sk-secret-echo-12345";
        h.add_provider(
            "p",
            1,
            &[crate::llm::wire::Protocol::OpenaiChat],
            &["k"],
            &[model],
        );
        write(&h.db, |tx| {
            store::save_pricing(
                tx,
                crate::llm::model_catalog::ModelPricing {
                    mode: crate::llm::model_catalog::PricingMode::Custom,
                    input_per_mtok: Some(1.0),
                    output_per_mtok: Some(1.0),
                    ..crate::llm::model_catalog::ModelPricing::dynamic("p", model)
                },
                1,
            )
        })
        .unwrap();
        let llm = Arc::new(
            LlmRuntime::new(
                Db::open(h.path.clone()).unwrap(),
                Arc::new(Settings::default()),
                Arc::new(BrokenSecrets),
            )
            .unwrap(),
        );
        let queue = LogQueue::spawn(Arc::clone(&llm), Arc::default(), 16).unwrap();
        let mut job = LogJob::from_entry(RequestLogEntry {
            ts_ms: now_ms(),
            source: "gateway".into(),
            provider_id: Some("p".into()),
            key_id: Some("k".into()),
            provider_name: Some("sk-secret-echo-12345.example.test".into()),
            upstream_model: Some(model.into()),
            alias: Some("alias/sk-secret-echo-12345".into()),
            status: 401,
            outcome: "failure".into(),
            requested_model: model.into(),
            error: Some("Incorrect API key provided: sk-secret-echo-12345".into()),
            attempts: serde_json::json!([{
                "provider": "sk-secret-echo-12345.example.test",
                "key_id": "k",
                "model": model,
                "protocol": "openai_chat",
                "status": 401,
                "outcome": "auth",
                "latency_ms": 42,
                "error": "Incorrect API key provided: sk-secret-echo-12345",
                "detail": {"sk-secret-echo-12345": "unknown free text"}
            }]),
            ..RequestLogEntry::default()
        });
        job.keep_exchange = true;
        job.raw = Some(RawExchange {
            request_log_id: 0,
            ts_ms: now_ms(),
            client_protocol: crate::llm::wire::Protocol::OpenaiChat,
            client_req_headers: Vec::new(),
            client_req_body: None,
            hub_request: None,
            upstream_url: "https://api.example/v1/chat".into(),
            upstream_req_headers: Vec::new(),
            upstream_req_body: None,
            upstream_status: Some(401),
            upstream_resp_headers: Vec::new(),
            upstream_resp_body: None,
            client_resp_headers: Vec::new(),
            client_resp_body: None,
            upstream_frames: None,
            client_frames: None,
            translation_notes: Vec::new(),
            timing: Default::default(),
        });
        queue.submit(job);
        queue.submit(LogJob::from_entry(RequestLogEntry {
            ts_ms: now_ms(),
            source: "gateway".into(),
            provider_id: Some("p".into()),
            key_id: Some("k".into()),
            upstream_model: Some(model.into()),
            requested_model: model.into(),
            alias: Some("alias/sk-secret-echo-12345".into()),
            status: 200,
            outcome: "success".into(),
            input_tokens: Some(1_000_000),
            output_tokens: Some(0),
            ..RequestLogEntry::default()
        }));
        queue.flush();

        assert_eq!(queue.captures_dropped(), 1);
        let rows = store::list_log(&h.db, &records::LogPage::default()).unwrap();
        assert_eq!(rows.len(), 2);
        let row = rows.iter().find(|row| row.status == 401).unwrap();
        assert!(!row.has_capture);
        assert_eq!(
            row.error.as_deref(),
            Some(super::REDACTION_UNAVAILABLE_TEXT)
        );
        assert!(!row.attempts.to_string().contains("sk-secret-echo-12345"));
        assert_eq!(
            row.attempts[0]["error"].as_str(),
            Some(super::REDACTION_UNAVAILABLE_TEXT)
        );
        assert_eq!(row.provider_id.as_deref(), Some("p"));
        assert_eq!(row.key_id.as_deref(), Some("k"));
        assert_eq!(row.requested_model, super::REDACTION_UNAVAILABLE_TEXT);
        assert_eq!(row.attempts[0]["key_id"], "k");
        assert_eq!(row.attempts[0]["status"], 401);
        assert_eq!(row.attempts[0]["latency_ms"], 42);
        assert_eq!(
            row.attempts[0]["provider"].as_str(),
            Some(super::REDACTION_UNAVAILABLE_TEXT)
        );
        assert_eq!(
            row.attempts[0]["model"].as_str(),
            Some(super::REDACTION_UNAVAILABLE_TEXT)
        );
        assert_eq!(row.attempts[0]["outcome"], "auth");
        assert!(
            !serde_json::to_string(&rows)
                .unwrap()
                .contains("sk-secret-echo-12345")
        );
        let billed = rows.iter().find(|row| row.status == 200).unwrap();
        assert_eq!(billed.cost_micro_usd, Some(1_000_000));
        assert_eq!(billed.price_source.as_deref(), Some("override"));
        let leaked_labels: i64 = h.db.query_row(
            "SELECT COUNT(*) FROM llm_usage_daily WHERE model LIKE '%sk-secret-echo-12345%' OR alias LIKE '%sk-secret-echo-12345%'",
            [], |row| row.get(0),
        ).unwrap();
        assert_eq!(leaked_labels, 0);
    }

    #[test]
    fn readable_secret_store_redacts_row_names_and_rollup_labels_after_pricing() {
        let h = super::super::tests::Harness::build(|_| {});
        let secret = "opaque-display-secret-777";
        h.llm.secrets().put("display-secret", secret).unwrap();
        let model = format!("m/{secret}");
        h.add_provider(
            "p",
            1,
            &[crate::llm::wire::Protocol::OpenaiChat],
            &["k"],
            &[&model],
        );
        write(&h.db, |tx| {
            store::save_pricing(
                tx,
                crate::llm::model_catalog::ModelPricing {
                    mode: crate::llm::model_catalog::PricingMode::Custom,
                    input_per_mtok: Some(1.0),
                    output_per_mtok: Some(1.0),
                    ..crate::llm::model_catalog::ModelPricing::dynamic("p", &model)
                },
                1,
            )
        })
        .unwrap();
        let queue = LogQueue::spawn(Arc::clone(&h.llm), Arc::default(), 16).unwrap();
        queue.submit(LogJob::from_entry(RequestLogEntry {
            ts_ms: now_ms(),
            source: "gateway".into(),
            provider_id: Some("p".into()),
            provider_name: Some(format!("host-{secret}.example")),
            key_id: Some("k".into()),
            requested_model: model.clone(),
            upstream_model: Some(model),
            client_name: Some(format!("client-{secret}")),
            alias: Some(format!("alias-{secret}")),
            upstream_request_id: Some(format!("req-{secret}")),
            status: 200,
            outcome: "success".into(),
            input_tokens: Some(1_000_000),
            output_tokens: Some(0),
            ..RequestLogEntry::default()
        }));
        queue.flush();

        let rows = store::list_log(&h.db, &records::LogPage::default()).unwrap();
        assert_eq!(rows.len(), 1);
        let row = &rows[0];
        assert_eq!(row.cost_micro_usd, Some(1_000_000));
        assert_eq!(row.price_source.as_deref(), Some("override"));
        assert!(!serde_json::to_string(row).unwrap().contains(secret));
        let leaked_labels: i64 =
            h.db.query_row(
                "SELECT COUNT(*) FROM llm_usage_daily WHERE model LIKE ?1 OR alias LIKE ?1",
                [format!("%{secret}%")],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(leaked_labels, 0);
    }

    #[test]
    fn overflow_rollup_redacts_when_readable_and_withholds_when_unreadable() {
        use spanbay_base::error::AppError;
        use spanbay_base::secrets::{SecretHint, SecretStore};
        use spanbay_model::settings::Settings;
        use spanbay_store::Db;

        use crate::llm::runtime::LlmRuntime;

        struct BrokenSecrets;
        impl SecretStore for BrokenSecrets {
            fn get(&self, _: &str) -> Result<Option<String>, AppError> {
                Err(AppError::database("vault offline"))
            }
            fn put(&self, _: &str, _: &str) -> Result<SecretHint, AppError> {
                Err(AppError::database("vault offline"))
            }
            fn delete(&self, _: &str) -> Result<bool, AppError> {
                Err(AppError::database("vault offline"))
            }
            fn hint(&self, _: &str) -> Result<SecretHint, AppError> {
                Err(AppError::database("vault offline"))
            }
            fn active_redaction_needles(&self) -> Vec<String> {
                Vec::new()
            }
            fn try_active_redaction_needles(&self) -> Result<Vec<String>, AppError> {
                Err(AppError::database("vault offline"))
            }
        }

        let secret = "opaque-overflow-secret-555";
        for unavailable in [false, true] {
            let h = super::super::tests::Harness::build(|_| {});
            let model = format!("m/{secret}");
            h.add_provider(
                "p",
                1,
                &[crate::llm::wire::Protocol::OpenaiChat],
                &["k"],
                &[&model],
            );
            write(&h.db, |tx| {
                store::save_pricing(
                    tx,
                    crate::llm::model_catalog::ModelPricing {
                        mode: crate::llm::model_catalog::PricingMode::Custom,
                        input_per_mtok: Some(1.0),
                        output_per_mtok: Some(1.0),
                        ..crate::llm::model_catalog::ModelPricing::dynamic("p", &model)
                    },
                    1,
                )
            })
            .unwrap();
            let llm = if unavailable {
                Arc::new(
                    LlmRuntime::new(
                        Db::open(h.path.clone()).unwrap(),
                        Arc::new(Settings::default()),
                        Arc::new(BrokenSecrets),
                    )
                    .unwrap(),
                )
            } else {
                h.llm.secrets().put("overflow-secret", secret).unwrap();
                Arc::clone(&h.llm)
            };
            let overflow = Arc::new(std::sync::Mutex::new(vec![LogJob::from_entry(
                RequestLogEntry {
                    ts_ms: now_ms(),
                    source: "gateway".into(),
                    provider_id: Some("p".into()),
                    key_id: Some("k".into()),
                    requested_model: model.clone(),
                    upstream_model: Some(model),
                    alias: Some(format!("alias-{secret}")),
                    status: 200,
                    outcome: "success".into(),
                    input_tokens: Some(1_000_000),
                    output_tokens: Some(0),
                    ..RequestLogEntry::default()
                },
            )]));
            let mut writer = super::Writer::new(
                Arc::downgrade(&llm),
                Arc::default(),
                Arc::default(),
                Arc::default(),
                Arc::default(),
                Arc::clone(&overflow),
            );
            writer.roll_up_overflow();

            let (stored_model, stored_alias, cost): (String, String, i64) =
                h.db.query_row(
                    "SELECT model, alias, cost_micro_usd FROM llm_usage_daily LIMIT 1",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )
                .unwrap();
            assert_eq!(cost, 1_000_000);
            assert!(!stored_model.contains(secret), "{stored_model}");
            assert!(!stored_alias.contains(secret), "{stored_alias}");
            if unavailable {
                assert_eq!(stored_model, super::REDACTION_UNAVAILABLE_TEXT);
                assert_eq!(stored_alias, super::REDACTION_UNAVAILABLE_TEXT);
            }
        }
    }
}

#[cfg(test)]
mod drain_tests {
    #![allow(clippy::unwrap_used)]

    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use spanbay_model::settings::Settings;
    use spanbay_store::Db;

    use super::super::tests::Harness;
    use crate::llm::runtime::LlmRuntime;
    use crate::llm::{
        records::{LogPage, RequestLogEntry},
        store,
    };

    /// A dropped runtime must not lose the rows it queued: each job carries the runtime until
    /// the writer stored it.
    #[test]
    fn a_dropped_runtime_flushes_every_queued_row() {
        let h = Harness::build(|_| {});
        let path = h.path.clone();
        let llm = Arc::new(
            LlmRuntime::new(
                Db::open(path.clone()).unwrap(),
                Arc::new(Settings::default()),
                Arc::clone(h.llm.secrets()),
            )
            .unwrap(),
        );
        let queue = llm.log_with(256).unwrap();
        for index in 0..24 {
            queue.submit(super::LogJob::from_entry(RequestLogEntry {
                ts_ms: super::now_ms(),
                source: "gateway".into(),
                provider_id: Some("p".into()),
                status: 200,
                outcome: "success".into(),
                requested_model: "m".into(),
                request_id: Some(format!("rq-drain-{index}")),
                input_tokens: Some(10),
                ..RequestLogEntry::default()
            }));
        }
        drop(queue);
        drop(llm);

        let reader = Db::open(path).unwrap().conn().unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let page = store::list_log(
                &reader,
                &LogPage {
                    limit: 64,
                    ..LogPage::default()
                },
            )
            .unwrap();
            if page.len() == 24 {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "queued rows were lost: {} of 24",
                page.len()
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}
