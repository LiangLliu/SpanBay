//! Desktop application lifecycle, shared Tokio runtime, data-directory lock, and logging.
//!
//! Completely independent of any GUI toolkit: callers open [`DesktopRuntime`] before building
//! windows, display any [`StartFailure`] or set-aside notice via their [`crate::services::HostDialog`],
//! run [`DesktopRuntime::start_background_services`] after the first paint, and invoke
//! [`DesktopRuntime::shutdown_blocking`] on exit.

pub mod instance_lock;
pub use instance_lock::DataDirLock;

use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::Duration;

use tokio::runtime::{Builder, Handle, Runtime};
use tokio::task::JoinHandle;

use spanbay_core::{
    AppLifecycleExt as _,
    app::{AppState, StartOptions, start_chat_retention_job, workspace_seed_default_impl},
    error::AppError,
    logging::{LogGuard, LogLevel, init_logging, install_panic_hook, log_line},
    platform::{DataDirs, default_database_path},
    store::{SetAsideDatabase, StorageError},
};

use crate::persistence::{ChatDraftsStore, PersistenceWorker, UiLocalState};

/// Title of the native error dialog shown when the database cannot be opened.
pub const FAILURE_DIALOG_TITLE: &str = "SpanBay could not open its database";

/// Title of the notice shown when a database of another build was moved aside.
pub const SET_ASIDE_DIALOG_TITLE: &str = "SpanBay started with a new database";

/// Title of the notice shown when another SpanBay process uses the same data directory.
pub const RUNNING_DIALOG_TITLE: &str = "SpanBay is already running";

/// Holds the data-directory lock for the life of the process.
static INSTANCE_LOCK: OnceLock<DataDirLock> = OnceLock::new();

/// Keeps the rotating diagnostic log open for the life of the process.
static LOG_GUARD: OnceLock<LogGuard> = OnceLock::new();

/// Why startup stopped: dialog title, human-readable message, and intended process exit code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartFailure {
    pub title: &'static str,
    pub message: String,
    pub status: i32,
}

impl StartFailure {
    pub fn failed(message: String) -> Self {
        Self {
            title: FAILURE_DIALOG_TITLE,
            message,
            status: 1,
        }
    }
}

/// How long dropping [`DesktopRuntime`] waits for blocking-pool work before abandoning it.
const RUNTIME_DROP_TIMEOUT: Duration = Duration::from_secs(5);

/// Pure-Rust desktop runtime shared across the UI shell and all background services.
pub struct DesktopRuntime {
    state: AppState,
    data_dirs: Option<DataDirs>,
    tokio: Handle,
    /// Owned so `Drop` can bound the wait for blocking tasks; `None` only once dropped.
    runtime: Option<Runtime>,
    /// Post-paint startup work, cancelled before the core shuts down so it cannot start
    /// services (the gateway) behind the shutdown.
    startup_tasks: Mutex<Vec<JoinHandle<()>>>,
    set_aside_notice: Option<String>,
    persistence: PersistenceWorker,
}

impl DesktopRuntime {
    /// Opens the default SpanBay database (respecting `SPANBAY_DATA_DIR` and debug/release
    /// separation), acquires the process data-directory lock, and initializes logging.
    pub fn open_default() -> Result<Self, StartFailure> {
        let dev_build = cfg!(debug_assertions);
        let path = default_database_path(dev_build)
            .map_err(|error| StartFailure::failed(failure_message(None, &error)))?;
        let dirs = DataDirs::for_database(&path);
        if dev_build {
            log_line(
                LogLevel::Info,
                "startup",
                &format!("data directory: {}", dirs.root.display()),
            );
        }
        lock_data_dir(&dirs)?;
        start_logging(&dirs);
        let (state, aside) = AppState::open_or_set_aside(&path)
            .map_err(|error| StartFailure::failed(open_failure_message(&path, &error)))?;
        state
            .on_start()
            .map_err(|error| StartFailure::failed(failure_message(Some(&path), error.message())))?;
        seed_default_workspace(&state);
        Self::from_parts(
            state,
            Some(dirs),
            aside.map(|info| set_aside_message(&info)),
        )
    }

    #[cfg(any(test, feature = "test-support"))]
    /// Opens a database at an explicit path without taking the global process `OnceLock` lock
    /// (intended for isolated headless tests and custom embedded sessions).
    pub fn open_at(path: &Path) -> Result<Self, StartFailure> {
        let dirs = DataDirs::for_database(path);
        let (state, aside) = AppState::open_or_set_aside(path)
            .map_err(|error| StartFailure::failed(open_failure_message(path, &error)))?;
        state
            .on_start()
            .map_err(|error| StartFailure::failed(failure_message(Some(path), error.message())))?;
        seed_default_workspace(&state);
        Self::from_parts(
            state,
            Some(dirs),
            aside.map(|info| set_aside_message(&info)),
        )
    }

    /// Opens an in-memory `AppState` for fast unit/headless tests.
    pub fn open_in_memory() -> Result<Self, StartFailure> {
        let state = AppState::open_in_memory()
            .map_err(|error| StartFailure::failed(format!("in-memory store failed: {error}")))?;
        Self::from_parts(state, None, None)
    }

    fn from_parts(
        state: AppState,
        data_dirs: Option<DataDirs>,
        set_aside_notice: Option<String>,
    ) -> Result<Self, StartFailure> {
        let _ = crate::i18n::detect_system_language();
        let runtime = Builder::new_multi_thread()
            .thread_name("spanbay-core")
            .enable_all()
            .build()
            .map_err(|error| {
                StartFailure::failed(format!("failed to start async runtime: {error}"))
            })?;
        Ok(Self {
            state,
            data_dirs,
            tokio: runtime.handle().clone(),
            runtime: Some(runtime),
            startup_tasks: Mutex::new(Vec::new()),
            set_aside_notice,
            persistence: PersistenceWorker::new(),
        })
    }

    /// Core application state (cheaply cloneable handle backed by `Arc`).
    #[must_use]
    pub fn state(&self) -> &AppState {
        &self.state
    }

    /// Cloned `AppState` for async tasks.
    #[must_use]
    pub fn state_cloned(&self) -> AppState {
        self.state.clone()
    }

    /// Handle to the shared multi-threaded Tokio runtime.
    #[must_use]
    pub fn tokio_handle(&self) -> Handle {
        self.tokio.clone()
    }

    /// Notice explaining where a mismatched-schema database was moved aside, if any.
    #[must_use]
    pub fn set_aside_notice(&self) -> Option<&str> {
        self.set_aside_notice.as_deref()
    }

    /// Root data directory when backed by disk (`None` for in-memory test instances).
    #[must_use]
    pub fn data_root(&self) -> Option<&Path> {
        self.data_dirs.as_ref().map(|d| d.root.as_path())
    }

    /// Path for the local UI state JSON file.
    #[must_use]
    pub fn ui_state_path(&self) -> Option<PathBuf> {
        self.data_root().map(|root| root.join("ui_state.json"))
    }

    /// Path for the local unsent chat drafts JSON file.
    #[must_use]
    pub fn chat_drafts_path(&self) -> Option<PathBuf> {
        self.data_root().map(|root| root.join("chat_drafts.json"))
    }

    /// Loads persisted local UI state (falling back to defaults on missing/corrupt file).
    #[must_use]
    pub fn load_ui_state(&self) -> UiLocalState {
        self.ui_state_path()
            .map(|p| self.persistence.load_ui_state(&p))
            .unwrap_or_default()
    }

    /// Saves local UI state atomically with `0600` permissions on Unix.
    pub fn save_ui_state(&self, ui: &UiLocalState) {
        if let Some(path) = self.ui_state_path() {
            self.persistence.save_ui_state(path, ui);
        }
    }

    /// Loads unsent chat drafts.
    #[must_use]
    pub fn load_chat_drafts(&self) -> ChatDraftsStore {
        self.chat_drafts_path()
            .map(|p| self.persistence.load_chat_drafts(&p))
            .unwrap_or_default()
    }

    /// Saves unsent chat drafts atomically with `0600` permissions on Unix.
    pub fn save_chat_drafts(&self, drafts: &ChatDraftsStore) {
        if let Some(path) = self.chat_drafts_path() {
            self.persistence.save_chat_drafts(path, drafts);
        }
    }

    /// Flushes any queued `ui_state.json` and `chat_drafts.json` writes to disk synchronously.
    pub fn flush_persistence(&self) {
        self.persistence.flush();
    }

    /// Spawns an async task on the shared core Tokio runtime.
    pub fn spawn_async<F>(&self, future: F) -> JoinHandle<F::Output>
    where
        F: Future + Send + 'static,
        F::Output: Send + 'static,
    {
        self.tokio.spawn(future)
    }

    /// Spawns a blocking task (SQLite / filesystem work) on the Tokio blocking pool.
    pub fn spawn_blocking<F, R>(&self, work: F) -> JoinHandle<R>
    where
        F: FnOnce() -> R + Send + 'static,
        R: Send + 'static,
    {
        self.tokio.spawn_blocking(work)
    }

    /// Runs a synchronous core use-case against a cloned `AppState` on the blocking pool.
    pub fn run_state<T, F>(&self, work: F) -> JoinHandle<T>
    where
        T: Send + 'static,
        F: FnOnce(&AppState) -> T + Send + 'static,
    {
        let state = self.state.clone();
        self.tokio.spawn_blocking(move || work(&state))
    }

    /// Launches the post-paint background startup routines (`bootstrap_ai` and daily chat
    /// retention). Invokes `on_notices` once startup notices are ready.
    pub fn start_background_services<F>(&self, on_notices: F)
    where
        F: FnOnce(Vec<String>) + Send + 'static,
    {
        let state = self.state.clone();
        self.track_startup(self.tokio.spawn(async move {
            state.bootstrap_ai(StartOptions::default()).await;
            let notices = state.startup_notices.get().unwrap_or_default();
            on_notices(notices);
        }));

        let retention_state = self.state.clone();
        self.track_startup(self.tokio.spawn(async move {
            if let Err(error) = start_chat_retention_job(&retention_state) {
                log_line(
                    LogLevel::Error,
                    "startup",
                    &format!("chat retention did not start: {}", error.message()),
                );
            }
        }));
    }

    fn track_startup(&self, task: JoinHandle<()>) {
        self.startup_tasks
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(task);
    }

    /// Cancels unfinished startup work, then runs `AppState::shutdown()` to completion, stopping
    /// agent runs, MCP children, mock servers, the balance scheduler, and the local gateway.
    pub fn shutdown_blocking(&self) {
        self.persistence.flush();
        let startup = std::mem::take(
            &mut *self
                .startup_tasks
                .lock()
                .unwrap_or_else(PoisonError::into_inner),
        );
        let state = self.state.clone();
        self.tokio.block_on(async move {
            for task in &startup {
                task.abort();
            }
            // Wait until each cancelled task is gone, so none resumes behind the shutdown.
            for task in startup {
                let _ = task.await;
            }
            state.shutdown().await;
        });
    }
}

impl Drop for DesktopRuntime {
    fn drop(&mut self) {
        let Some(runtime) = self.runtime.take() else {
            return;
        };
        // A blocking wait panics inside an async context; elsewhere a stuck blocking task must
        // not hang the exit forever.
        if Handle::try_current().is_ok() {
            runtime.shutdown_background();
        } else {
            runtime.shutdown_timeout(RUNTIME_DROP_TIMEOUT);
        }
    }
}

/// Gives a data folder without workspaces (first launch, or a sync deleted them all) a real one,
/// named in the UI language. A failure is logged and does not stop startup.
fn seed_default_workspace(state: &AppState) {
    let language = crate::i18n::resolve_language(state.settings().general.language);
    let name = crate::i18n::tr(language).shell().workspace_default_name();
    if let Err(error) = workspace_seed_default_impl(state, name) {
        log_line(
            LogLevel::Warn,
            "startup",
            &format!(
                "could not create the default workspace: {}",
                error.message()
            ),
        );
    }
}

fn start_logging(dirs: &DataDirs) {
    match init_logging(dirs) {
        Ok(guard) => {
            let _ = LOG_GUARD.set(guard);
        }
        Err(error) => log_line(
            LogLevel::Warn,
            "startup",
            &format!("log file unavailable: {}", error.message()),
        ),
    }
    install_panic_hook();
}

fn lock_data_dir(dirs: &DataDirs) -> Result<(), StartFailure> {
    let lock = DataDirLock::acquire(dirs).map_err(|error| lock_failure(dirs, &error))?;
    let _ = INSTANCE_LOCK.set(lock);
    Ok(())
}

/// Turns a data-directory lock error into a calm exit (when held by another instance) or failure.
#[must_use]
pub fn lock_failure(dirs: &DataDirs, error: &AppError) -> StartFailure {
    match error {
        AppError::Conflict { .. } => StartFailure {
            title: RUNNING_DIALOG_TITLE,
            message: format!(
                "Another SpanBay window is already using the data folder:\n{}\n\n\
                 Switch to it from the Dock, the menu bar or the app switcher. To run a second \
                 copy, start it with SPANBAY_DATA_DIR pointing at another folder.",
                dirs.root.display()
            ),
            status: 0,
        },
        _ => StartFailure::failed(failure_message(Some(&dirs.db), error.message())),
    }
}

/// Notice text after a database of another build was moved aside.
#[must_use]
pub fn set_aside_message(aside: &SetAsideDatabase) -> String {
    let files = aside
        .moved
        .iter()
        .map(|path| format!("  {}", path.display()))
        .collect::<Vec<_>>()
        .join("\n");
    format!(
        "The database was created by a different SpanBay build (schema {}) that this build \
         cannot open, so SpanBay moved it aside and started with an empty database.\n\n\
         The old files and folders are kept at:\n{files}\n\n\
         The .secrets file holds your secrets in plaintext: keep it private. To use the old data \
         again, move all of them back (without the .bak suffix) and start the SpanBay build \
         that created them.",
        aside.version
    )
}

/// Builds a human-readable database failure dialog message.
#[must_use]
pub fn failure_message(path: Option<&Path>, error: &str) -> String {
    match path {
        Some(path) => format!(
            "SpanBay could not open its database at:\n{}\n\n{error}\n\n\
             Make sure the file is writable and not in use by another SpanBay instance, \
             then start SpanBay again.",
            path.display()
        ),
        None => format!("SpanBay could not locate its data directory.\n\n{error}"),
    }
}

fn open_failure_message(path: &Path, error: &StorageError) -> String {
    match error {
        // The message says what to do (a schema from another build, a non-UTF-8 data path):
        // the generic "writable, not in use" hint would point the wrong way.
        StorageError::UnsupportedSchemaVersion { .. } => {
            format!(
                "SpanBay could not open its database at:\n{}\n\n{error}",
                path.display()
            )
        }
        StorageError::Io(inner) if inner.kind() == std::io::ErrorKind::InvalidInput => {
            format!(
                "SpanBay could not open its database at:\n{}\n\n{error}",
                path.display()
            )
        }
        _ => failure_message(Some(path), &error.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn in_memory_runtime_opens_and_shuts_down_cleanly() {
        let runtime = DesktopRuntime::open_in_memory().expect("in-memory runtime opens");
        assert!(runtime.data_root().is_none());
        let workspaces =
            spanbay_core::app::workspace_list_impl(runtime.state()).expect("list workspaces");
        assert!(workspaces.is_empty());
        runtime.shutdown_blocking();
    }

    #[test]
    fn shutdown_cancels_unfinished_startup_work_before_the_core_stops() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};

        struct SetOnDrop(Arc<AtomicBool>);
        impl Drop for SetOnDrop {
            fn drop(&mut self) {
                self.0.store(true, Ordering::SeqCst);
            }
        }

        let runtime = DesktopRuntime::open_in_memory().expect("in-memory runtime opens");
        let cancelled = Arc::new(AtomicBool::new(false));
        let guard = SetOnDrop(Arc::clone(&cancelled));
        runtime.track_startup(runtime.spawn_async(async move {
            let _guard = guard;
            std::future::pending::<()>().await;
        }));
        runtime.shutdown_blocking();
        assert!(cancelled.load(Ordering::SeqCst));
    }

    #[test]
    fn a_file_database_always_opens_with_at_least_one_workspace() {
        use spanbay_core::app::{
            workspace_create_impl, workspace_delete_impl, workspace_delete_synced_impl,
            workspace_list_impl,
        };

        let dir = std::env::temp_dir().join(format!("spanbay-desktop-seed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        let path = dir.join("spanbay.sqlite3");
        let list = |runtime: &DesktopRuntime| workspace_list_impl(runtime.state()).expect("list");

        let runtime = DesktopRuntime::open_at(&path).expect("runtime opens");
        let seeded = list(&runtime);
        let language = crate::i18n::resolve_language(runtime.state().settings().general.language);
        assert_eq!(seeded.len(), 1);
        assert_eq!(
            seeded[0].name,
            crate::i18n::tr(language).shell().workspace_default_name()
        );
        let only = seeded[0].id.as_str().to_owned();
        assert!(matches!(
            workspace_delete_impl(runtime.state(), only.clone()),
            Err(AppError::Validation { .. })
        ));
        workspace_create_impl(runtime.state(), "ws_second".into(), "Second".into())
            .expect("create");
        workspace_delete_impl(runtime.state(), only).expect("delete one of two");
        runtime.shutdown_blocking();
        drop(runtime);

        let runtime = DesktopRuntime::open_at(&path).expect("runtime reopens");
        let kept = list(&runtime);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].id.as_str(), "ws_second");
        workspace_delete_synced_impl(runtime.state(), "ws_second".into()).expect("synced delete");
        assert!(list(&runtime).is_empty());
        runtime.shutdown_blocking();
        drop(runtime);

        let runtime = DesktopRuntime::open_at(&path).expect("runtime reopens");
        assert_eq!(list(&runtime).len(), 1);
        runtime.shutdown_blocking();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn held_data_folder_produces_calm_zero_exit_and_other_errors_fail() {
        let dirs = DataDirs::for_database(Path::new("/data/spanbay.sqlite3"));
        let running = lock_failure(&dirs, &AppError::conflict("held"));
        assert_eq!((running.title, running.status), (RUNNING_DIALOG_TITLE, 0));
        assert!(running.message.contains("/data"));

        let broken = lock_failure(&dirs, &AppError::io("read-only file system"));
        assert_eq!((broken.title, broken.status), (FAILURE_DIALOG_TITLE, 1));
        assert!(broken.message.contains("read-only file system"));
    }

    #[test]
    fn set_aside_notice_names_schema_and_moved_files() {
        let notice = set_aside_message(&SetAsideDatabase {
            version: 42,
            moved: vec![
                "/data/spanbay.sqlite3.bak-20260101-000000".into(),
                "/data/spanbay.sqlite3.secrets.bak-20260101-000000".into(),
            ],
        });
        assert!(notice.contains("schema 42"));
        assert!(notice.contains("spanbay.sqlite3.bak-20260101-000000"));
        assert!(notice.contains("spanbay.sqlite3.secrets.bak-20260101-000000"));
    }
}
