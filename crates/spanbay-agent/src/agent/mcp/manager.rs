//! The shared registry of live MCP connections, their cached tool lists, status and logs.
//!
//! Single responsibility: one [`McpConnection`] per (server id, working directory), reconnecting
//! when it died or its resolved config changed; a failed connect is remembered for a minute so a
//! broken server is not respawned on every call; `tools/list` answers are cached per server for
//! five minutes, or until the server announces `notifications/tools/list_changed`; every status
//! change of a server is published on a hub ([`McpStatusEvent`]) and
//! the last 200 stderr lines of each stdio server are kept for the settings UI (secrets redacted).
//! A stdio server runs in its configured `cwd`, else the session's workspace, else
//! `<mcp root>/<server id>`, never the home directory. Time comes from an injectable [`Clock`] so
//! expiry is testable without sleeping.

use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use spanbay_base::error::AppError;
use spanbay_base::secrets::redact_secrets;
use spanbay_model::agent::AgentMcpServer;
use spanbay_model::agent::mcp::McpTransportConfig;
use spanbay_model::events::{EventHub, EventSink, Sequenced};

use super::http::is_auth_rejection;
use super::{
    LogSink, McpConnection, McpServerStatus, McpStatusEvent, McpStreamEvent, McpTool,
    TEST_ID_PREFIX, lock, scrub, secret_values, timed_out,
};

/// How long a failed connect is answered with the same error instead of retrying.
const CONNECT_BACKOFF: Duration = Duration::from_secs(60);
/// How long a `tools/list` answer is served from the cache.
const TOOLS_TTL: Duration = Duration::from_secs(5 * 60);
/// Log lines kept per server.
pub const LOG_LINES: usize = 200;
/// Clients that may watch the status hub at once.
const MAX_WATCHERS: usize = 16;
/// Status events remembered for a late subscriber.
const STATUS_RING: usize = 256;

/// A source of the current instant.
pub type Clock = Arc<dyn Fn() -> Instant + Send + Sync>;

/// A connection is shared by sessions with the same server and working directory.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Key {
    server_id: String,
    /// Only stdio servers run in a directory of their own.
    cwd: Option<PathBuf>,
}

/// The last failed connect of a server.
struct Failed {
    config: McpTransportConfig,
    at: Instant,
    error: AppError,
}

/// A cached `tools/list` answer.
struct CachedTools {
    /// Hash of the resolved config the answer belongs to.
    config_hash: u64,
    at: Instant,
    tools: Vec<McpTool>,
}

/// One live connection per server and working directory; see the module documentation.
pub struct McpManager {
    clock: Clock,
    connections: Mutex<HashMap<Key, (McpTransportConfig, Arc<McpConnection>)>>,
    /// The last failed connect per server id.
    failures: Mutex<HashMap<String, Failed>>,
    tools: Mutex<HashMap<String, CachedTools>>,
    /// The status last published per server id.
    statuses: Mutex<HashMap<String, McpServerStatus>>,
    /// Active in-flight connect attempts per server id (drives `Starting` vs `Idle`).
    connecting: Mutex<HashMap<String, usize>>,
    /// Background connect tasks queued on save, aborted on disconnect/re-save/shutdown.
    connect_tasks: Mutex<HashMap<String, tokio::task::AbortHandle>>,
    /// Servers the user trusts: their own read-only hints count (see [`Self::tool_counts`]).
    trusted: Mutex<HashSet<String>>,
    /// Running servers whose referenced `{{global.KEY}}` values changed since connect.
    stale_globals: Mutex<HashSet<String>>,
    /// Effective outbound network config for HTTP/SSE MCP servers (Global Profile + Settings).
    network: std::sync::RwLock<Option<spanbay_model::settings::NetworkSettings>>,
    hub: EventHub<McpStreamEvent>,
    /// The newest log lines per server id.
    logs: Arc<Mutex<HashMap<String, VecDeque<String>>>>,
}

/// Decrements `McpManager::connecting` when an in-flight connect finishes or is cancelled.
struct ConnectGuard<'a> {
    manager: &'a McpManager,
    server_id: String,
    settled: bool,
}

impl Drop for ConnectGuard<'_> {
    fn drop(&mut self) {
        let now_empty = {
            let mut connecting = lock(&self.manager.connecting);
            match connecting.get_mut(&self.server_id) {
                Some(count) if *count > 1 => {
                    *count -= 1;
                    false
                }
                Some(_) => {
                    connecting.remove(&self.server_id);
                    true
                }
                None => true,
            }
        };
        if now_empty && !self.settled {
            let still_starting = lock(&self.manager.statuses).get(&self.server_id)
                == Some(&McpServerStatus::Starting);
            if still_starting {
                let status = self.manager.status(&self.server_id);
                self.manager.publish(&self.server_id, status);
            }
        }
    }
}

impl Default for McpManager {
    fn default() -> Self {
        Self::with_clock(Arc::new(Instant::now))
    }
}

/// A stable hash of a resolved config (secrets included, so a changed secret changes it).
fn config_hash(config: &McpTransportConfig) -> u64 {
    let mut hasher = DefaultHasher::new();
    config.hash(&mut hasher);
    hasher.finish()
}

/// The status a failed connect shows: `NeedsAuth` for a `401`/`403`, else `Error`.
fn failure_status(error: &AppError) -> McpServerStatus {
    if is_auth_rejection(error) {
        McpServerStatus::NeedsAuth
    } else {
        McpServerStatus::Error {
            message: error.message().to_owned(),
        }
    }
}

impl McpManager {
    /// An empty manager on the system clock.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// An empty manager that reads time from `clock`.
    #[must_use]
    pub fn with_clock(clock: Clock) -> Self {
        Self {
            clock,
            connections: Mutex::default(),
            failures: Mutex::default(),
            tools: Mutex::default(),
            statuses: Mutex::default(),
            connecting: Mutex::default(),
            connect_tasks: Mutex::default(),
            trusted: Mutex::default(),
            stale_globals: Mutex::default(),
            network: std::sync::RwLock::new(None),
            hub: EventHub::new(MAX_WATCHERS, STATUS_RING),
            logs: Arc::default(),
        }
    }

    /// Updates the effective outbound network configuration applied to HTTP MCP servers.
    pub fn set_network(&self, network: spanbay_model::settings::NetworkSettings) {
        *self
            .network
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(network);
    }

    /// Marks currently running servers in `server_ids` as needing a restart because a referenced
    /// `{{global.KEY}}` variable or global network profile changed, without killing in-flight tool
    /// calls.
    pub fn mark_stale_if_running(&self, server_ids: &[String]) {
        let mut stale = lock(&self.stale_globals);
        for id in server_ids {
            if self.alive(id) {
                stale.insert(id.clone());
            }
        }
    }

    /// Whether `server_id` is running with stale global variable/network values and should be
    /// restarted to apply the update.
    #[must_use]
    pub fn needs_restart(&self, server_id: &str) -> bool {
        self.alive(server_id) && lock(&self.stale_globals).contains(server_id)
    }

    /// Dedicated private temp/working directory `<system temp>/spanbay-mcp-<uid>/<server id>`
    /// (mode `0700`, verified against symlink/foreign-owner hijacking).
    fn server_temp_dir(server_id: &str) -> Result<PathBuf, AppError> {
        let mut name: String = server_id
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        if name.is_empty() {
            name.push_str("default");
        }
        let root = spanbay_base::platform::private_temp_root("spanbay-mcp")?;
        spanbay_base::platform::ensure_private_root(&root)?;
        let dir = root.join(name);
        spanbay_base::platform::create_private_dir_all(&dir)
            .map_err(|error| AppError::io(format!("cannot create {}: {error}", dir.display())))?;
        Ok(dir)
    }

    /// The directory a stdio server of `server_id` runs in: the config's `cwd` when the user
    /// declared one, else `<system temp>/spanbay-mcp-<uid>/<server id>` (created, owner-only):
    /// never the data folder, the home directory or a chat's folder. `None` for an http server.
    ///
    /// # Errors
    /// [`AppError::Io`] when the default directory cannot be created or the temp root is unsafe.
    pub(super) fn working_dir(
        server_id: &str,
        config: &McpTransportConfig,
    ) -> Result<Option<PathBuf>, AppError> {
        let McpTransportConfig::Stdio { cwd, .. } = config else {
            return Ok(None);
        };
        if let Some(cwd) = cwd.as_deref().filter(|cwd| !cwd.trim().is_empty()) {
            return Ok(Some(PathBuf::from(cwd)));
        }
        Self::server_temp_dir(server_id).map(Some)
    }

    /// The live connection of `server_id`, connecting (outside the lock) when there is none, it
    /// died, or the resolved `config` differs from the cached one. A stdio server runs in the
    /// directory of [`Self::working_dir`], receives its private per-server `TMPDIR`, and gets the
    /// effective proxy variables (from [`Self::set_network`] when installed, else `proxy`). A
    /// racing double connect keeps the first. After a failed connect the same error is returned
    /// without retrying for 60 s, unless the config changed or [`Self::disconnect`] ran. A fresh
    /// connection invalidates the cached tool list. Status changes are published.
    pub async fn connection(
        &self,
        server_id: &str,
        config: &McpTransportConfig,
        proxy: Option<&str>,
        timeout: Duration,
    ) -> Result<Arc<McpConnection>, AppError> {
        let (temp_dir, cwd) = if matches!(config, McpTransportConfig::Stdio { .. }) {
            let (id, config) = (server_id.to_owned(), config.clone());
            tokio::task::spawn_blocking(move || {
                let cwd = Self::working_dir(&id, &config)?;
                let temp_dir = match &config {
                    McpTransportConfig::Stdio { cwd: Some(dir), .. } if !dir.trim().is_empty() => {
                        Some(Self::server_temp_dir(&id)?)
                    }
                    _ => cwd.clone(),
                };
                Ok::<_, AppError>((temp_dir, cwd))
            })
            .await
            .map_err(|error| {
                AppError::internal(format!("MCP temp-directory task failed: {error}"))
            })??
        } else {
            (None, None)
        };
        let key = Key {
            server_id: server_id.to_owned(),
            cwd,
        };
        if let Some(live) = self.cached(&key, config) {
            return Ok(live);
        }
        if let Some(error) = self.recent_failure(server_id, config) {
            return Err(error);
        }
        {
            let mut connecting = lock(&self.connecting);
            *connecting.entry(server_id.to_owned()).or_insert(0) += 1;
        }
        let mut connect_guard = ConnectGuard {
            manager: self,
            server_id: server_id.to_owned(),
            settled: false,
        };
        self.publish(server_id, McpServerStatus::Starting);
        if !matches!(config, McpTransportConfig::Stdio { .. }) {
            self.note_redacted(server_id, config, &connect_log_line(config));
        }
        let log = self.log_sink(server_id, config);
        let network = self
            .network
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        let effective_proxy = network
            .as_ref()
            .map(|n| n.proxy_url.trim())
            .or(proxy.map(str::trim))
            .filter(|p| !p.is_empty() && !p.eq_ignore_ascii_case("direct"));
        let fresh = match McpConnection::connect_with_network(
            config,
            key.cwd.as_deref(),
            temp_dir.as_deref(),
            effective_proxy,
            network.as_ref(),
            timeout,
            log,
        )
        .await
        {
            Ok(connection) => Arc::new(connection),
            Err(error) => {
                self.note_redacted(
                    server_id,
                    config,
                    &format!("[spanbay] connect failed: {}", error.message()),
                );
                self.record_failure(server_id, config, error.clone());
                connect_guard.settled = true;
                return Err(error);
            }
        };
        lock(&self.failures).remove(server_id);
        lock(&self.tools).remove(server_id);
        lock(&self.stale_globals).remove(server_id);
        let (kept, displaced) = {
            let mut connections = lock(&self.connections);
            match connections.get(&key) {
                Some((cached, live)) if cached == config && live.is_alive() => {
                    (Arc::clone(live), Some(fresh))
                }
                _ => {
                    let old = connections
                        .insert(key, (config.clone(), Arc::clone(&fresh)))
                        .map(|(_, old)| old);
                    (fresh, old)
                }
            }
        };
        if let Some(displaced) = displaced {
            displaced.shutdown();
        }
        if !matches!(config, McpTransportConfig::Stdio { .. }) {
            let info = kept.server_info();
            self.note_redacted(
                server_id,
                config,
                &format!(
                    "[spanbay] connected: {} {} (protocol {})",
                    info.name, info.version, info.protocol_version
                ),
            );
        }
        self.publish(server_id, McpServerStatus::Running);
        connect_guard.settled = true;
        Ok(kept)
    }

    /// The tool counts of `server`: `(tool_count, read_only_count)` of its cached `tools/list`,
    /// `(None, None)` until something is cached. A read-only hint counts only when the user trusts
    /// the server. Also records that trust, so a status event published later counts the same way.
    #[must_use]
    pub fn tool_counts(&self, server: &AgentMcpServer) -> (Option<usize>, Option<usize>) {
        {
            let mut trusted = lock(&self.trusted);
            if server.trusted {
                trusted.insert(server.id.clone());
            } else {
                trusted.remove(&server.id);
            }
        }
        self.counts_of(&server.id)
    }

    /// The counts of what is cached for `server_id` (see [`Self::tool_counts`]).
    fn counts_of(&self, server_id: &str) -> (Option<usize>, Option<usize>) {
        let trusted = lock(&self.trusted).contains(server_id);
        self.tools
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(server_id)
            .map_or((None, None), |cached| {
                (
                    Some(cached.tools.len()),
                    Some(
                        cached
                            .tools
                            .iter()
                            .filter(|tool| trusted && tool.read_only)
                            .count(),
                    ),
                )
            })
    }

    /// The sequence number of the latest status event, or 0 before the first: a caller subscribes
    /// from it.
    #[must_use]
    pub fn last_seq(&self) -> u64 {
        self.hub.last_seq()
    }

    /// The cached `tools/list` of `server_id` when it is younger than five minutes, or older while
    /// its connection is still alive (stale-while-revalidate: an expired list is not a cold
    /// start; [`Self::tools_stale`] says to refresh it in the background). Never blocks and never
    /// connects.
    #[must_use]
    pub fn cached_tools(&self, server_id: &str) -> Option<Vec<McpTool>> {
        let tools = {
            let tools = lock(&self.tools);
            let cached = tools.get(server_id)?;
            if (self.clock)().saturating_duration_since(cached.at) < TOOLS_TTL {
                return Some(cached.tools.clone());
            }
            cached.tools.clone()
        };
        self.alive(server_id).then_some(tools)
    }

    /// Whether the cached list of `server_id` is older than five minutes, or the server said
    /// its tools changed since it was read.
    #[must_use]
    pub fn tools_stale(&self, server_id: &str) -> bool {
        let old = lock(&self.tools)
            .get(server_id)
            .is_some_and(|cached| (self.clock)().saturating_duration_since(cached.at) >= TOOLS_TTL);
        old || self.list_changed(server_id)
    }

    /// Whether a live connection of `server_id` announced `notifications/tools/list_changed`
    /// since its last `tools/list`.
    fn list_changed(&self, server_id: &str) -> bool {
        lock(&self.connections)
            .iter()
            .any(|(key, (_, live))| key.server_id == server_id && live.tools_changed())
    }

    /// Whether a live connection of `server_id` declared the `resources` capability: the run
    /// offers the server's resource tool.
    #[must_use]
    pub fn offers_resources(&self, server_id: &str) -> bool {
        lock(&self.connections).iter().any(|(key, (_, live))| {
            key.server_id == server_id && live.is_alive() && live.server_info().resources
        })
    }

    /// Whether a live connection of `server_id` exists (in any working directory).
    fn alive(&self, server_id: &str) -> bool {
        lock(&self.connections)
            .iter()
            .any(|(key, (_, live))| key.server_id == server_id && live.is_alive())
    }

    /// The tools of `server_id`: the cached list when it is fresh, belongs to this resolved
    /// `config` and the server announced no change since, else a `tools/list` over the (possibly
    /// new) connection, which refills the cache.
    /// The whole call is bounded by `timeout`; any failure drops the cached list. A caller that
    /// must not wait connects cold servers in a background task and reads
    /// [`Self::cached_tools`] meanwhile.
    ///
    /// # Errors
    /// The connect or `tools/list` error, secrets scrubbed.
    pub async fn ensure_tools(
        &self,
        server_id: &str,
        config: &McpTransportConfig,
        proxy: Option<&str>,
        timeout: Duration,
    ) -> Result<Vec<McpTool>, AppError> {
        let hash = config_hash(config);
        let now = (self.clock)();
        let changed = self.list_changed(server_id);
        {
            let tools = lock(&self.tools);
            if let Some(cached) = tools.get(server_id)
                && cached.config_hash == hash
                && now.saturating_duration_since(cached.at) < TOOLS_TTL
                && !changed
            {
                return Ok(cached.tools.clone());
            }
        }
        let fetch = async {
            let connection = self.connection(server_id, config, proxy, timeout).await?;
            let (tools, skipped) = connection.list_tools_reporting(timeout).await?;
            for why in skipped {
                self.note(server_id, &format!("[spanbay] tool skipped: {why}"));
            }
            Ok::<_, AppError>(tools)
        };
        let outcome = match tokio::time::timeout(timeout, fetch).await {
            Ok(outcome) => outcome,
            Err(_) => {
                let error = scrub(timed_out(timeout), &secret_values(config));
                self.record_failure(server_id, config, error.clone());
                Err(error)
            }
        };
        match outcome {
            Ok(tools) => {
                if !matches!(config, McpTransportConfig::Stdio { .. }) {
                    self.note(
                        server_id,
                        &format!("[spanbay] listed {} tool(s)", tools.len()),
                    );
                }
                lock(&self.tools).insert(
                    server_id.to_owned(),
                    CachedTools {
                        config_hash: hash,
                        at: (self.clock)(),
                        tools: tools.clone(),
                    },
                );
                self.publish_counts(server_id);
                Ok(tools)
            }
            Err(error) => {
                self.note_redacted(
                    server_id,
                    config,
                    &format!("[spanbay] tools/list failed: {}", error.message()),
                );
                lock(&self.tools).remove(server_id);
                Err(error)
            }
        }
    }

    /// What the settings UI shows for an enabled server: [`McpServerStatus::Running`] while a
    /// connection lives, the last connect failure (`NeedsAuth` for `401`/`403`, else `Error`),
    /// [`McpServerStatus::Starting`] while a connect is actively in flight, and
    /// [`McpServerStatus::Idle`] otherwise.
    #[must_use]
    pub fn status(&self, server_id: &str) -> McpServerStatus {
        let running = lock(&self.connections)
            .iter()
            .any(|(key, (_, live))| key.server_id == server_id && live.is_alive());
        if running {
            return McpServerStatus::Running;
        }
        if let Some(failed) = lock(&self.failures).get(server_id) {
            return failure_status(&failed.error);
        }
        if lock(&self.connecting).contains_key(server_id) {
            return McpServerStatus::Starting;
        }
        McpServerStatus::Idle
    }

    /// The status of every server the manager has seen, by server id. Re-checks each one first,
    /// so a server process that died since is published as changed.
    #[must_use]
    pub fn status_list(&self) -> Vec<McpStatusEvent> {
        let ids: Vec<String> = lock(&self.statuses)
            .iter()
            .filter(|(_, status)| {
                !matches!(
                    status,
                    McpServerStatus::Disabled | McpServerStatus::NeedsReview
                )
            })
            .map(|(id, _)| id.clone())
            .collect();
        for id in ids {
            self.publish(&id, self.status(&id));
        }
        let mut list: Vec<McpStatusEvent> = lock(&self.statuses)
            .iter()
            .map(|(server_id, status)| {
                let (tool_count, read_only_count) = self.counts_of(server_id);
                McpStatusEvent {
                    server_id: server_id.clone(),
                    status: status.clone(),
                    tool_count,
                    read_only_count,
                }
            })
            .collect();
        list.sort_by(|a, b| a.server_id.cmp(&b.server_id));
        list
    }

    /// Watches status changes: replays the remembered events after `from_seq` (all when `None`),
    /// then delivers new ones. A `from_seq` whose events were evicted is announced with
    /// [`McpStreamEvent::Gap`] first, so the subscriber reloads the list instead of guessing.
    ///
    /// # Errors
    /// [`AppError::Conflict`] when there are too many watchers (or `from_seq` is `None` and the
    /// ring no longer starts at 1).
    pub fn subscribe(
        &self,
        from_seq: Option<u64>,
        sink: Arc<dyn EventSink<Sequenced<McpStreamEvent>>>,
    ) -> Result<u64, AppError> {
        self.hub
            .subscribe_announcing_gap(from_seq, sink, |first_seq| McpStreamEvent::Gap {
                first_seq,
            })
    }

    /// Ends a [`Self::subscribe`] subscription.
    pub fn unsubscribe(&self, subscription_id: u64) -> bool {
        self.hub.unsubscribe(subscription_id)
    }

    /// Records that `server_id` is switched off and publishes it.
    pub fn mark_disabled(&self, server_id: &str) {
        self.disconnect(server_id);
        self.publish(server_id, McpServerStatus::Disabled);
    }

    /// Stops `server_id`, clears its cached tools/failures, and publishes `NeedsReview`.
    pub fn mark_needs_review(&self, server_id: &str) {
        self.disconnect(server_id);
        self.publish(server_id, McpServerStatus::NeedsReview);
    }

    /// Stops `server_id` and forgets its failure and cached tools; the next use reconnects.
    /// Publishes `Starting`. The caller reconnects (it owns the resolved config).
    pub fn restart(&self, server_id: &str) {
        self.disconnect(server_id);
        self.publish(server_id, McpServerStatus::Starting);
    }

    /// Stops `server_id` and forgets its failure and cached tools; publishes `Idle`.
    pub fn mark_idle(&self, server_id: &str) {
        self.disconnect(server_id);
        self.publish(server_id, McpServerStatus::Idle);
    }

    /// Publishes `NeedsAuth` for `server_id` without aborting an active caller task.
    pub fn mark_needs_auth(&self, server_id: &str) {
        self.publish(server_id, McpServerStatus::NeedsAuth);
    }

    /// Publishes an `Error` status for `server_id` without aborting an active caller task.
    pub fn mark_error(&self, server_id: &str, message: String) {
        self.publish(server_id, McpServerStatus::Error { message });
    }

    /// Registers a background connect task for `server_id`, aborting any previous background
    /// connect for that server.
    pub fn register_connect_task(&self, server_id: &str, handle: tokio::task::AbortHandle) {
        if let Some(previous) = lock(&self.connect_tasks).insert(server_id.to_owned(), handle) {
            previous.abort();
        }
    }

    /// Forgets everything about a deleted server: connection, state and log.
    pub fn forget(&self, server_id: &str) {
        self.disconnect(server_id);
        lock(&self.statuses).remove(server_id);
        lock(&self.logs).remove(server_id);
    }

    /// The last [`LOG_LINES`] lines `server_id` wrote to stderr (secrets redacted), oldest first.
    #[must_use]
    pub fn log(&self, server_id: &str) -> Vec<String> {
        lock(&self.logs)
            .get(server_id)
            .map(|lines| lines.iter().cloned().collect())
            .unwrap_or_default()
    }

    /// Appends one line of SpanBay's own to the log of `server_id` (test connections keep none).
    fn note(&self, server_id: &str, line: &str) {
        if server_id.starts_with(TEST_ID_PREFIX) {
            return;
        }
        let mut logs = lock(&self.logs);
        let ring = logs.entry(server_id.to_owned()).or_default();
        if ring.len() == LOG_LINES {
            ring.pop_front();
        }
        ring.push_back(line.to_owned());
    }

    /// Appends one redacted diagnostic line for `server_id`.
    fn note_redacted(&self, server_id: &str, config: &McpTransportConfig, line: &str) {
        if server_id.starts_with(TEST_ID_PREFIX) {
            return;
        }
        let clean = redact_secrets(line, &secret_values(config));
        self.note(server_id, &clean);
    }

    /// Closes the connections of `server_id`, aborts any queued background connect, and forgets
    /// its failure and cached tools.
    pub fn disconnect(&self, server_id: &str) {
        if let Some(task) = lock(&self.connect_tasks).remove(server_id) {
            task.abort();
        }
        lock(&self.failures).remove(server_id);
        lock(&self.tools).remove(server_id);
        lock(&self.stale_globals).remove(server_id);
        let removed: Vec<_> = {
            let mut connections = lock(&self.connections);
            let keys: Vec<Key> = connections
                .keys()
                .filter(|key| key.server_id == server_id)
                .cloned()
                .collect();
            keys.iter()
                .filter_map(|key| connections.remove(key))
                .collect()
        };
        for (_, connection) in removed {
            connection.shutdown();
        }
    }

    /// Closes every connection, aborts all queued background connects, and forgets every failure
    /// and cached tool list.
    pub fn disconnect_all(&self) {
        for (_, task) in lock(&self.connect_tasks).drain() {
            task.abort();
        }
        lock(&self.failures).clear();
        lock(&self.tools).clear();
        let removed: Vec<_> = lock(&self.connections).drain().collect();
        for (_, (_, connection)) in removed {
            connection.shutdown();
        }
    }

    /// Stores `status` for `server_id` and publishes it when it differs from the last one.
    /// Throwaway test connections (`test:` ids) are not published.
    fn publish(&self, server_id: &str, status: McpServerStatus) {
        if server_id.starts_with(TEST_ID_PREFIX) {
            return;
        }
        {
            let mut statuses = lock(&self.statuses);
            if statuses.get(server_id) == Some(&status) {
                return;
            }
            statuses.insert(server_id.to_owned(), status.clone());
        }
        let (tool_count, read_only_count) = self.counts_of(server_id);
        self.hub.emit(McpStreamEvent::Status(McpStatusEvent {
            server_id: server_id.to_owned(),
            status,
            tool_count,
            read_only_count,
        }));
    }

    /// Re-emits a `Running` status event after `tools/list` caches fresh counts so subscribers see
    /// updated `tool_count` / `read_only_count`.
    fn publish_counts(&self, server_id: &str) {
        if server_id.starts_with(TEST_ID_PREFIX) {
            return;
        }
        let is_running = lock(&self.statuses).get(server_id) == Some(&McpServerStatus::Running);
        if !is_running {
            return;
        }
        let (tool_count, read_only_count) = self.counts_of(server_id);
        self.hub.emit(McpStreamEvent::Status(McpStatusEvent {
            server_id: server_id.to_owned(),
            status: McpServerStatus::Running,
            tool_count,
            read_only_count,
        }));
    }

    /// A sink that appends redacted stderr lines of `server_id` to its ring; `None` for test
    /// connections.
    fn log_sink(&self, server_id: &str, config: &McpTransportConfig) -> Option<LogSink> {
        if server_id.starts_with(TEST_ID_PREFIX) {
            return None;
        }
        let logs = Arc::clone(&self.logs);
        let id = server_id.to_owned();
        let needles = secret_values(config);
        Some(Arc::new(move |line: String| {
            let line = redact_secrets(&line, &needles);
            let mut logs = lock(&logs);
            let ring = logs.entry(id.clone()).or_default();
            if ring.len() == LOG_LINES {
                ring.pop_front();
            }
            ring.push_back(line);
        }))
    }

    fn record_failure(&self, server_id: &str, config: &McpTransportConfig, error: AppError) {
        let status = failure_status(&error);
        lock(&self.failures).insert(
            server_id.to_owned(),
            Failed {
                config: config.clone(),
                at: (self.clock)(),
                error,
            },
        );
        self.publish(server_id, status);
    }

    /// The error of a failed connect with this exact `config` less than 60 s ago.
    fn recent_failure(&self, server_id: &str, config: &McpTransportConfig) -> Option<AppError> {
        let mut failures = lock(&self.failures);
        let failed = failures.get(server_id)?;
        if failed.config == *config
            && (self.clock)().saturating_duration_since(failed.at) < CONNECT_BACKOFF
        {
            return Some(failed.error.clone());
        }
        failures.remove(server_id);
        None
    }

    fn cached(&self, key: &Key, config: &McpTransportConfig) -> Option<Arc<McpConnection>> {
        let connections = lock(&self.connections);
        let (cached, live) = connections.get(key)?;
        (cached == config && live.is_alive()).then(|| Arc::clone(live))
    }
}

fn connect_log_line(config: &McpTransportConfig) -> String {
    match config {
        McpTransportConfig::Stdio { command, .. } => {
            format!("[spanbay] connecting via stdio: {command}")
        }
        McpTransportConfig::Http { url, .. } => format!(
            "[spanbay] connecting via http: {}",
            url::Url::parse(url.trim()).map_or_else(
                |_| "<invalid url>".to_owned(),
                |parsed| super::http::safe_url_summary(&parsed),
            )
        ),
        McpTransportConfig::Sse { url, .. } => format!(
            "[spanbay] connecting via sse: {}",
            url::Url::parse(url.trim()).map_or_else(
                |_| "<invalid url>".to_owned(),
                |parsed| super::http::safe_url_summary(&parsed),
            )
        ),
    }
}
