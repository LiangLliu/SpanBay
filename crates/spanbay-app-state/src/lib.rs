#![forbid(unsafe_code)]

//! The composition root ([`AppState`]) and the infrastructure it owns.
//!
//! Single responsibility: build and hold the one SpanBay application handle (database, secrets,
//! settings, LLM and agent runtimes, mock servers, sync hook, undo holds, body cache) so every
//! use-case crate (`spanbay-app`, `spanbay-app-llm`, `spanbay-app-agent`, `spanbay-app-sync`)
//! depends on it without depending on each other's use-cases. Settings use-cases live here
//! because constructing the state loads them and every use-case crate patches them.
//!
//! Nothing in this crate knows about UI toolkits, windows or dialogs. See
//! `docs/architecture.md` §2–§3.

use std::path::Path;
use std::sync::{Arc, Weak};

use spanbay_agent::agent::recovery;
use spanbay_agent::agent::runtime::AgentRuntime;
use spanbay_attachments::{AttachmentLimits, AttachmentStore};
use spanbay_base::cancel::CancellationRegistry;
use spanbay_base::error::AppError;
use spanbay_base::platform::DataDirs;
use spanbay_base::secrets::SecretStore;
use spanbay_base::time;
use spanbay_llm::llm::client::LlmClient;
use spanbay_llm::llm::runtime::LlmRuntime;
use spanbay_model::settings::{NetworkSettings, Settings, SettingsHub};
use spanbay_store::{
    Db, DbConnection, SetAsideDatabase, StorageError, secrets::SqliteSecretStore, workspace,
};
use spanbay_workbench::mock::{MockHistoryWriter, MockServerManager};

use bodies::BodyStore;
use sync_runtime::SyncRuntime;

pub mod bodies;
pub mod mcp_stale;
pub mod mock_history;
pub mod run_activity;
pub mod settings_service;
pub mod startup_notices;
pub mod sync_runtime;
pub mod undo_store;
pub mod user_files;

// Shell-facing API: the settings use-cases the desktop host and UI shell call.
pub use settings_service::{
    settings_get_impl, settings_reset_all_impl, settings_reset_section_impl, settings_restore_impl,
    settings_secret_set_impl, settings_subscribe_impl, settings_undo_last_reset_impl,
    settings_unsubscribe_impl, settings_update_impl,
};
pub use undo_store::UndoToken;

/// The whole SpanBay application: one SQLite database, the running mock servers, the secrets and
/// the cancellable operations in flight.
///
/// A cheap handle (`Clone`, `Send + Sync`, `'static`): every use-case takes `&AppState`, while a
/// background task (an agent run, a sub-agent) clones the handle and outlives the use-case call
/// that started it. Fields live in [`AppStateInner`] and are reached through `Deref`.
#[derive(Clone)]
pub struct AppState(Arc<AppStateInner>);

/// A handle that does not keep the state alive: a background job holding it ends once the last
/// [`AppState`] is dropped.
#[derive(Clone)]
pub struct WeakAppState(Weak<AppStateInner>);

impl WeakAppState {
    /// The state, while some [`AppState`] still holds it.
    #[must_use]
    pub fn upgrade(&self) -> Option<AppState> {
        self.0.upgrade().map(AppState)
    }
}

impl std::ops::Deref for AppState {
    type Target = AppStateInner;

    fn deref(&self) -> &AppStateInner {
        &self.0
    }
}

/// The shared contents of an [`AppState`].
pub struct AppStateInner {
    /// The application handle: one connection, borrowed for short synchronous work and never
    /// held across an `.await`.
    db: Db,
    /// Credentials at rest (see `secrets`). On disk it runs on pooled connections and never
    /// borrows [`AppStateInner::db`]'s; the in-memory state shares that one connection (see
    /// [`AppStateInner::secrets`]).
    secrets: Arc<dyn SecretStore>,
    /// Where the data lives; `None` for an in-memory state.
    dirs: Option<DataDirs>,
    /// Mock servers currently bound by this process.
    pub mocks: MockServerManager,
    /// Writer thread of the history rows the mock servers produce; flushed at shutdown.
    pub mock_history: Arc<MockHistoryWriter>,
    /// Tokens of the executions the UI may still cancel by id.
    pub cancellations: Arc<CancellationRegistry>,
    /// Full bodies of large responses, fetched by handle.
    pub bodies: BodyStore,
    /// The live global settings (see `settings`).
    pub settings: SettingsHub,
    /// The settings before the last reset-all and the settings write count (see
    /// `settings_service`).
    pub(crate) settings_undo: settings_service::ResetUndoStore,
    /// LLM providers, the chat client and the local gateway (see `llm`).
    pub llm: Arc<LlmRuntime>,
    /// MCP connections, pending tool approvals and skill folders (see `agent`).
    pub agent: AgentRuntime,
    /// Config sync: the last export and the debounced auto-exporter (see `sync_runtime`).
    pub sync: SyncRuntime,
    /// Environments deleted in the last 7 s, restorable with their secrets (see
    /// `environment_service`).
    pub env_undo: undo_store::EnvironmentUndoStore,
    /// Requests, folders and collections deleted in the last 60 s, restorable with their
    /// secrets (see `tree_service`).
    pub delete_undo: undo_store::DeleteUndoStore,
    /// History rows deleted in the last 60 s, restorable by token (see
    /// `history_cookies_service`).
    pub history_undo: undo_store::HistoryUndoStore,
    /// Flow, collection and test-bench runs in flight (see `run_activity`).
    pub run_activity: run_activity::RunActivity,
    /// Files the user chose in a save dialog and the core wrote (what `reveal_path` may show).
    user_files: user_files::UserFiles,
    /// What the post-paint start routine reported (see `startup_notices`).
    pub startup_notices: startup_notices::StartupNotices,
}

impl AppState {
    /// Opens (or creates) the store at `path`; the data directory is its parent.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, StorageError> {
        let path = path.as_ref();
        Self::with_db(Db::open(path)?, Some(DataDirs::for_database(path)))
    }

    /// [`AppState::open`] for the app start: a database another SpanBay build created is moved
    /// aside (with its `.secrets` vault, see `Db::open_or_set_aside`) and a fresh one
    /// is opened; the moved files come back so the start can tell the user where they are.
    pub fn open_or_set_aside(
        path: impl AsRef<Path>,
    ) -> Result<(Self, Option<SetAsideDatabase>), StorageError> {
        let path = path.as_ref();
        let (db, aside) = Db::open_or_set_aside(path)?;
        Ok((
            Self::with_db(db, Some(DataDirs::for_database(path)))?,
            aside,
        ))
    }

    /// A handle that does not keep the state alive (see [`WeakAppState`]).
    #[must_use]
    pub fn downgrade(&self) -> WeakAppState {
        WeakAppState(Arc::downgrade(&self.0))
    }

    /// Opens an in-memory store: headless tests, previews and CLI runs.
    pub fn open_in_memory() -> Result<Self, StorageError> {
        Self::with_db(Db::open_in_memory()?, None)
    }

    fn with_db(db: Db, dirs: Option<DataDirs>) -> Result<Self, StorageError> {
        let (settings, active_profile) = {
            let conn = db.conn()?;
            (
                settings_service::load_settings(&conn)?,
                workspace::active_global_profile(&conn)?,
            )
        };
        let skills_dir = dirs.as_ref().map(|dirs| dirs.skills.clone());
        let sync = SyncRuntime::new();
        let mock_history =
            Arc::new(mock_history::mock_history_writer(db.clone()).map_err(StorageError::Io)?);
        let mocks = MockServerManager::with_history(Arc::clone(&mock_history));
        settings_service::apply_to_mocks(&mocks, &settings.snapshot());
        // One handle for everyone: the use-cases, the gateway, the log writer and the secrets.
        let secrets: Arc<dyn SecretStore> = Arc::new(SqliteSecretStore::new(db.clone()));
        let llm = LlmRuntime::attach(&settings, db.clone(), Arc::clone(&secrets))
            .map_err(|error| StorageError::Io(std::io::Error::other(error.to_string())))?;
        llm.set_active_profile(active_profile);
        let agent = AgentRuntime::new(skills_dir);
        agent.mcp.set_network(llm.effective_network());
        Ok(Self(Arc::new(AppStateInner {
            db,
            secrets,
            dirs,
            mocks,
            mock_history,
            cancellations: Arc::new(CancellationRegistry::new()),
            bodies: BodyStore::new(),
            settings,
            settings_undo: settings_service::ResetUndoStore::default(),
            llm,
            agent,
            sync,
            env_undo: undo_store::EnvironmentUndoStore::default(),
            delete_undo: undo_store::DeleteUndoStore::default(),
            history_undo: undo_store::HistoryUndoStore::default(),
            run_activity: run_activity::RunActivity::default(),
            user_files: user_files::UserFiles::default(),
            startup_notices: startup_notices::StartupNotices::default(),
        })))
    }

    /// The cheap part of the start: prepares the data directory and marks agent runs a previous
    /// process left active as interrupted. It does no file scan and no network, so the
    /// window can paint right after it; everything else is `AppLifecycleExt::bootstrap_ai`. Call
    /// once, right after opening, and only while this process holds the data directory's lock:
    /// the recovery treats every unfinished run as a previous process's.
    ///
    /// # Errors
    /// [`AppError::Io`] when the data directory cannot be created, [`AppError::Database`] when
    /// the recovery update fails.
    pub fn on_start(&self) -> Result<(), AppError> {
        let now = time::now_ms();
        if let Some(dirs) = &self.dirs {
            dirs.ensure()
                .map_err(|error| AppError::io(format!("{}: {error}", dirs.root.display())))?;
            let _ = std::fs::remove_dir_all(dirs.tmp.join("open"));
        }
        recovery::recover_on_start(&self.db, &self.agent, now)?;
        Ok(())
    }
}

impl AppStateInner {
    /// The current global settings. Cheap (a read lock and an `Arc` clone): take one snapshot per
    /// operation instead of reading each value separately.
    #[must_use]
    pub fn settings(&self) -> std::sync::Arc<Settings> {
        self.settings.snapshot()
    }

    /// Effective outbound network settings for LLM providers, gateway, MCP, and agent tools:
    /// merges `Settings.network` with the active Global Profile, always enforcing TLS verification.
    #[must_use]
    pub fn effective_llm_network(&self) -> NetworkSettings {
        self.llm.effective_network()
    }

    /// Effective outbound network settings for API requests (honours profile `verify_tls`).
    #[must_use]
    pub fn effective_api_network(&self) -> NetworkSettings {
        self.llm.effective_api_network()
    }

    /// The LLM runtime: providers' shared state, health and the local gateway.
    #[must_use]
    pub fn llm(&self) -> &Arc<LlmRuntime> {
        &self.llm
    }

    /// A handle for in-process chat calls to any configured alias or provider model.
    #[must_use]
    pub fn llm_client(&self) -> LlmClient {
        LlmClient::new(Arc::clone(&self.llm))
    }

    /// Credentials at rest. With an on-disk database every call runs on a pooled connection, so
    /// it may be called while holding a connection of [`AppStateInner::db`] (a write then waits
    /// for the busy timeout if that holder has a write transaction open). The in-memory state
    /// (tests, previews) has one connection: there it must not be called while holding it (that
    /// fails with `NestedBorrow`).
    #[must_use]
    pub fn secrets(&self) -> &Arc<dyn SecretStore> {
        &self.secrets
    }

    /// The data directory layout; `None` for an in-memory state.
    #[must_use]
    pub fn data_dirs(&self) -> Option<&DataDirs> {
        self.dirs.as_ref()
    }

    /// The application database handle: `db().conn()?` borrows the connection for short
    /// synchronous work, `db().write(..)` runs one write transaction. Never hold a connection
    /// across an `.await`.
    #[must_use]
    pub fn db(&self) -> &Db {
        &self.db
    }

    /// Attachment blob store under `DataDirs::attachments`, capped by agent settings.
    ///
    /// # Errors
    /// [`AppError::Unsupported`] for an in-memory state with no data directory.
    pub fn attachment_store(&self) -> Result<AttachmentStore, AppError> {
        let dirs = self
            .data_dirs()
            .ok_or_else(|| AppError::unsupported("attachments need an on-disk data directory"))?;
        let settings = self.settings();
        let agent = &settings.ai.agent;
        Ok(AttachmentStore::new(
            dirs.attachments.clone(),
            AttachmentLimits::from_mb(agent.max_image_mb, agent.max_file_mb),
        ))
    }

    /// Runs `work` on the blocking pool with a pooled connection of its own; an in-memory
    /// database (one connection) runs it inline, as before.
    ///
    /// # Errors
    /// The error of `work`, a connection that cannot be borrowed, or [`AppError::Internal`] when
    /// the task panicked.
    pub async fn db_blocking<T: Send + 'static, E: Into<AppError>>(
        &self,
        work: impl FnOnce(&DbConnection) -> Result<T, E> + Send + 'static,
    ) -> Result<T, AppError> {
        let db = self.db.clone();
        if db.path().is_none() {
            return work(&*db.conn()?).map_err(Into::into);
        }
        tokio::task::spawn_blocking(move || work(&*db.conn()?).map_err(Into::into))
            .await
            .map_err(|error| AppError::internal(format!("database task failed: {error}")))?
    }
}
