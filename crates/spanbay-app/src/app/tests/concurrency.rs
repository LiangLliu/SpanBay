//! Concurrency on one file database (R7): every caller shares one pooled `Db`, so writers
//! serialize in SQLite (`BEGIN IMMEDIATE` + busy timeout) instead of on a process lock.
//!
//! The races are forced, not hoped for: another connection takes the write lock, the use-cases
//! run until each one waits for that lock (a busy handler on the pooled connections reports it),
//! and only then is the lock released. A use-case that reads outside its write transaction has
//! read the old data by then; one that reads inside it has not read anything yet.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Condvar, Mutex, PoisonError};
use std::thread::{self, JoinHandle, ThreadId};
use std::time::{Duration, Instant};

use spanbay_app_state::AppState;
use spanbay_base::error::{AppError, ErrorCode};
use spanbay_llm::llm::{
    records::RequestLogEntry,
    store::{self, LogWrite},
};
use spanbay_model::{Collection, Environment, Folder, FolderId, HistoryFilter, WorkspaceId};
use spanbay_store::test_support::DEFAULT_BUSY_TIMEOUT;
use spanbay_store::{DbConn, read, workspace, write};

use super::support::{draft_request_input, env_input, row, temp_path};
use crate::app::history_cookies_service::history_page_impl;
use crate::app::import_export_service::save_imported_environment;
use crate::app::{
    CopyItemInput, CopyItemKind, SaveFolderInput, environment_list_impl, environment_save_impl,
    folder_save_checked_impl, request_save_checked_impl, tree_copy_impl, workspace_create_impl,
};

/// A file-backed state in its own directory, removed on drop.
struct FileState {
    state: AppState,
    dir: PathBuf,
}

impl FileState {
    fn new(name: &str) -> Self {
        let dir = temp_path(name);
        std::fs::create_dir_all(&dir).unwrap();
        let state = AppState::open(dir.join("spanbay.sqlite3")).unwrap();
        workspace_create_impl(&state, "ws".into(), "Workspace".into()).unwrap();
        Self { state, dir }
    }
}

impl Drop for FileState {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Threads that have waited for SQLite's write lock on an instrumented connection.
static BLOCKED: Mutex<Vec<ThreadId>> = Mutex::new(Vec::new());
static BLOCKED_CHANGED: Condvar = Condvar::new();

/// Busy handler of the instrumented connections: records the waiting thread and retries.
fn report_busy(_attempt: i32) -> bool {
    let me = thread::current().id();
    let mut blocked = BLOCKED.lock().unwrap_or_else(PoisonError::into_inner);
    if !blocked.contains(&me) {
        blocked.push(me);
        BLOCKED_CHANGED.notify_all();
    }
    drop(blocked);
    thread::yield_now();
    true
}

/// Fills the pool with idle connections that report to [`BLOCKED`] while they wait for the lock.
fn instrument_pool(state: &AppState) {
    let mut connections: Vec<DbConn> = (0..8).map(|_| state.db().conn().unwrap()).collect();
    for connection in &mut connections {
        connection.busy_handler(Some(report_busy)).unwrap();
    }
}

/// Puts the default 5 s busy timeout back on every idle connection (it replaces the handler), so
/// no instrumented connection serves a later borrower.
fn restore_pool(state: &AppState) {
    let connections: Vec<DbConn> = (0..9).map(|_| state.db().conn().unwrap()).collect();
    for connection in &connections {
        connection.busy_timeout(DEFAULT_BUSY_TIMEOUT).unwrap();
    }
}

/// Returns once every one of `threads` waits for the write lock. Panics when one of them ends
/// first (it returned or panicked before writing, or its connection was not instrumented) or
/// when they are still not all waiting after 10 s.
fn wait_until_blocked<T>(threads: &[&JoinHandle<T>]) {
    let ids: Vec<ThreadId> = threads.iter().map(|handle| handle.thread().id()).collect();
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut blocked = BLOCKED.lock().unwrap_or_else(PoisonError::into_inner);
    while !ids.iter().all(|id| blocked.contains(id)) {
        assert!(
            !threads.iter().any(|handle| JoinHandle::is_finished(handle)),
            "a job ended before waiting for the write lock: it returned or panicked before \
             writing, or borrowed a connection without the test busy handler"
        );
        let left = deadline.saturating_duration_since(Instant::now());
        assert!(
            !left.is_zero(),
            "timed out after 10 s: not every job is waiting for the write lock"
        );
        blocked = BLOCKED_CHANGED
            .wait_timeout(blocked, left.min(Duration::from_millis(50)))
            .unwrap_or_else(PoisonError::into_inner)
            .0;
    }
}

/// Runs `jobs` while another connection holds the write lock; once all of them wait for it,
/// `release` runs on the holder (a competing write, then `COMMIT` or `ROLLBACK`).
fn race_behind_lock<T: Send + 'static>(
    state: &AppState,
    jobs: Vec<Box<dyn FnOnce(AppState) -> T + Send>>,
    release: impl FnOnce(&DbConn),
) -> Vec<T> {
    instrument_pool(state);
    let holder = state.db().conn().unwrap();
    holder.execute_batch("BEGIN IMMEDIATE").unwrap();
    let handles: Vec<JoinHandle<T>> = jobs
        .into_iter()
        .map(|job| {
            let state = state.clone();
            thread::spawn(move || job(state))
        })
        .collect();
    wait_until_blocked(&handles.iter().collect::<Vec<_>>());
    release(&holder);
    drop(holder);
    let results = handles
        .into_iter()
        .map(|handle| handle.join().unwrap())
        .collect();
    restore_pool(state);
    results
}

fn rollback(holder: &DbConn) {
    holder.execute_batch("ROLLBACK").unwrap();
}

fn is_stale(error: &AppError) -> bool {
    error.code() == Some(ErrorCode::StaleWrite)
}

/// Exactly one of two saves from one revision lands; the other is refused as stale.
fn one_saved_one_stale<T: std::fmt::Debug>(results: Vec<Result<T, AppError>>) -> T {
    let mut results = results.into_iter();
    match (results.next().unwrap(), results.next().unwrap()) {
        (Ok(saved), Err(refused)) | (Err(refused), Ok(saved)) if is_stale(&refused) => saved,
        other => panic!("expected one save and one stale conflict, got {other:?}"),
    }
}

#[test]
fn concurrent_imports_of_one_environment_never_share_an_id_or_a_name() {
    let fx = FileState::new("r7-import");
    let import = |state: AppState| {
        save_imported_environment(&state, Environment::new("env_dup", "ws", "Dup").unwrap())
    };
    let saved = race_behind_lock(
        &fx.state,
        vec![Box::new(import), Box::new(import)],
        rollback,
    );
    let ids: HashSet<_> = saved
        .iter()
        .map(|env| env.as_ref().unwrap().id.clone())
        .collect();
    assert_eq!(ids.len(), 2);
    let listed = environment_list_impl(&fx.state, "ws".into()).unwrap();
    let names: HashSet<_> = listed.iter().map(|env| env.name.to_lowercase()).collect();
    assert_eq!((listed.len(), names.len()), (2, 2));
}

#[test]
fn two_environment_saves_from_one_revision_never_lose_an_update() {
    let fx = FileState::new("r7-revision");
    let page = environment_save_impl(
        &fx.state,
        env_input("env_a", "ws", "A", vec![row("host", Some("v0"), false)]),
    )
    .unwrap();
    let save = |value: &'static str, base: String| {
        move |state: AppState| {
            let mut input = env_input("env_a", "ws", "A", vec![row("host", Some(value), false)]);
            input.base_revision = Some(base);
            environment_save_impl(&state, input)
        }
    };
    let results = race_behind_lock(
        &fx.state,
        vec![
            Box::new(save("a", page.revision.clone())),
            Box::new(save("b", page.revision.clone())),
        ],
        rollback,
    );
    let saved = one_saved_one_stale(results);
    let stored = environment_list_impl(&fx.state, "ws".into())
        .unwrap()
        .remove(0);
    assert_eq!(stored.revision, saved.revision);
}

/// The folder with `description` (a name is not content: renames never conflict).
fn folder_input(description: &str) -> SaveFolderInput {
    SaveFolderInput {
        id: "fold_a".into(),
        collection_id: "col_a".into(),
        parent_folder_id: None,
        name: "Folder".into(),
        description: description.into(),
        auth: spanbay_model::AuthConfig::default(),
        pre_request_script: String::new(),
        test_script: String::new(),
        position: 0,
    }
}

fn save_collection(state: &AppState, id: &str) {
    let collection = Collection::new(id, "ws", id).unwrap();
    state
        .db()
        .write(|tx| workspace::save_collection(tx, &collection))
        .unwrap();
}

#[test]
fn two_folder_saves_from_one_revision_never_lose_an_update() {
    let fx = FileState::new("r7-folder");
    save_collection(&fx.state, "col_a");
    let base = folder_save_checked_impl(&fx.state, folder_input("v0"), None)
        .unwrap()
        .revision
        .unwrap();
    let save = |description: &'static str, base: String| {
        move |state: AppState| {
            folder_save_checked_impl(&state, folder_input(description), Some(&base))
        }
    };
    let results = race_behind_lock(
        &fx.state,
        vec![
            Box::new(save("a", base.clone())),
            Box::new(save("b", base.clone())),
        ],
        rollback,
    );
    one_saved_one_stale(results);
}

#[test]
fn two_request_saves_from_one_revision_never_lose_an_update() {
    let fx = FileState::new("r7-request");
    let base = request_save_checked_impl(
        &fx.state,
        draft_request_input("req_a", "ws", "https://a.example/v0".into()),
        None,
    )
    .unwrap()
    .revision
    .unwrap();
    let save = |url: &'static str, base: String| {
        move |state: AppState| {
            request_save_checked_impl(
                &state,
                draft_request_input("req_a", "ws", url.into()),
                Some(&base),
            )
        }
    };
    let results = race_behind_lock(
        &fx.state,
        vec![
            Box::new(save("https://a.example/a", base.clone())),
            Box::new(save("https://a.example/b", base.clone())),
        ],
        rollback,
    );
    one_saved_one_stale(results);
}

#[test]
fn a_folder_copy_never_resurrects_a_folder_deleted_meanwhile() {
    let fx = FileState::new("r7-copy");
    save_collection(&fx.state, "col_src");
    save_collection(&fx.state, "col_dst");
    let ws = WorkspaceId::new("ws").unwrap();
    let source = Folder::new("fold_src", "col_src", "Source").unwrap();
    let doomed = Folder::new("fold_doomed", "col_dst", "Doomed").unwrap();
    fx.state
        .db()
        .write(|tx| {
            workspace::save_folder(tx, &source)?;
            workspace::save_folder(tx, &doomed)
        })
        .unwrap();
    let copy = |state: AppState| {
        tree_copy_impl(
            &state,
            CopyItemInput {
                workspace_id: "ws".into(),
                kind: CopyItemKind::Folder,
                id: "fold_src".into(),
                target_workspace_id: "ws".into(),
                target_collection_id: Some("col_dst".into()),
                target_folder_id: None,
            },
        )
    };
    let doomed_id = FolderId::new("fold_doomed").unwrap();
    let copied = race_behind_lock(&fx.state, vec![Box::new(copy)], |holder| {
        write(holder, |tx| workspace::delete_folder(tx, &ws, &doomed_id)).unwrap();
        holder.execute_batch("COMMIT").unwrap();
    });
    copied.into_iter().next().unwrap().unwrap();
    assert_eq!(
        workspace::get_folder(&fx.state.db().conn().unwrap(), &ws, &doomed_id).unwrap(),
        None,
        "the copy wrote the deleted folder back"
    );
}

fn log_entry(ts_ms: i64, source: &str) -> RequestLogEntry {
    RequestLogEntry {
        ts_ms,
        source: source.to_owned(),
        protocol_in: "openai_chat".to_owned(),
        status: 200,
        outcome: "success".to_owned(),
        ..RequestLogEntry::default()
    }
}

#[test]
fn a_ui_write_waits_for_a_log_batch_and_both_land() {
    let fx = FileState::new("r7-gateway");
    instrument_pool(&fx.state);
    // The log writer's path: its own connection, one transaction per batch, a savepoint per row.
    let writer = fx.state.llm().db().conn().unwrap();
    let entries = [
        log_entry(1, "gateway"),
        log_entry(2, "not-a-source"),
        log_entry(3, "gateway"),
    ];
    let writes: Vec<LogWrite<'_>> = entries
        .iter()
        .map(|entry| LogWrite {
            entry,
            capture: None,
            rollup: None,
        })
        .collect();
    let (rows, ui) = write(&writer, |tx| {
        let first = store::insert_log_batch(tx, &writes[..2])?;
        // The batch holds the write lock: a UI save started now has to wait for it.
        let state = fx.state.clone();
        let ui = thread::spawn(move || {
            environment_save_impl(
                &state,
                env_input("env_ui", "ws", "UI", vec![row("k", Some("v"), false)]),
            )
        });
        wait_until_blocked(&[&ui]);
        let mut rows = first;
        rows.extend(store::insert_log_batch(tx, &writes[2..])?);
        Ok::<_, spanbay_store::StorageError>((rows, ui))
    })
    .unwrap();
    drop(writer);
    ui.join().unwrap().unwrap();
    restore_pool(&fx.state);
    // The invalid row failed alone; its neighbours committed with the batch.
    assert!(
        rows[0].is_ok() && rows[1].is_err() && rows[2].is_ok(),
        "{rows:?}"
    );
    let logged: i64 = fx
        .state
        .db()
        .conn()
        .unwrap()
        .query_row("SELECT count(*) FROM llm_request_log", [], |r| r.get(0))
        .unwrap();
    assert_eq!(logged, 2);
    assert_eq!(
        environment_list_impl(&fx.state, "ws".into()).unwrap().len(),
        1
    );
}

#[test]
fn a_history_search_neither_waits_for_nor_blocks_a_writer() {
    let fx = FileState::new("r7-search");
    let filter = HistoryFilter {
        query: "needle".into(),
        ..HistoryFilter::default()
    };
    // A writer holds the write lock with an uncommitted row: the search runs at once (WAL readers
    // never wait for a writer; a wait would end in `DatabaseBusy`) and does not see the row.
    let writer = fx.state.db().conn().unwrap();
    writer.execute_batch("BEGIN IMMEDIATE").unwrap();
    writer
        .execute(
            "INSERT INTO workspaces (id, name) VALUES ('ws_pending', 'needle')",
            [],
        )
        .unwrap();
    let page = history_page_impl(&fx.state, "ws".into(), filter.clone(), None, None).unwrap();
    assert!(page.entries.is_empty());
    writer.execute_batch("ROLLBACK").unwrap();
    drop(writer);

    // A search snapshot is open (as during a long scan): a UI write still commits, and the
    // snapshot keeps its own view until it ends.
    let reader = fx.state.db().conn().unwrap();
    read(&reader, |snapshot| -> Result<(), AppError> {
        let before = workspace::list_workspaces(snapshot)?.len();
        workspace_create_impl(&fx.state, "ws_new".into(), "New".into())?;
        assert_eq!(workspace::list_workspaces(snapshot)?.len(), before);
        Ok(())
    })
    .unwrap();
    drop(reader);
    assert!(
        workspace::get_workspace(
            &fx.state.db().conn().unwrap(),
            &WorkspaceId::new("ws_new").unwrap()
        )
        .unwrap()
        .is_some()
    );
}
