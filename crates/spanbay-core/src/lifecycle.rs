//! Cross-domain startup and shutdown orchestration for [`spanbay_app::app::AppState`].

use std::{future::Future, path::Path, time::UNIX_EPOCH};

use spanbay_app::app::{AppState, current_time_ms};
use spanbay_app_agent::{
    agent_attachment_gc_impl, agent_work_stop_impl, remove_session_temp_dir,
    sweep_session_temp_dirs, warm_login_path,
};
use spanbay_app_llm::{
    GatewayStart, StartOptions, StartReport, llm_start_routine_impl, stop_balance_scheduler,
};
use spanbay_base::logging::{LogLevel, log_line};
use spanbay_store::agent;

/// What [`AppLifecycleExt::bootstrap_ai`] did.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct BootstrapReport {
    /// The LLM start routine's outcome (gateway, catalog, balance scheduler).
    pub llm: StartReport,
    /// Cleanup steps that failed or notices worth showing, in words; the rest still ran.
    pub warnings: Vec<String>,
}

/// Session scratch folders older than this are removed at start.
const SESSION_TEMP_MAX_AGE: std::time::Duration = std::time::Duration::from_secs(7 * 24 * 60 * 60);

/// How long a deleted chat stays restorable before startup purges it.
const DELETED_SESSION_GRACE_MS: i64 = 24 * 60 * 60 * 1000;

/// Spilled tool output older than this is removed at startup.
const TOOL_OUTPUT_MAX_AGE_MS: i64 = 7 * 24 * 60 * 60 * 1000;

/// Lifecycle methods connecting `spanbay-app`, `spanbay-app-llm`, `spanbay-app-agent`, and
/// `spanbay-app-sync`.
pub trait AppLifecycleExt {
    /// Post-paint background startup: process ledger recovery, file cleanup, auto-sync wiring,
    /// shell probe, and the LLM start routine.
    fn bootstrap_ai(&self, options: StartOptions) -> impl Future<Output = BootstrapReport> + Send;

    /// Stops agent runs, background processes, mock servers, balance scheduler, gateway, and
    /// flushes queued mock history.
    fn shutdown(&self) -> impl Future<Output = ()> + Send;
}

impl AppLifecycleExt for AppState {
    async fn bootstrap_ai(&self, options: StartOptions) -> BootstrapReport {
        spanbay_app_sync::attach_auto_export(self);
        let mut warnings = Vec::new();
        spanbay_agent::agent::process_ledger::install(self.db().clone());
        let reaped =
            spanbay_agent::agent::process_ledger::reap_leftover_processes(self.db().clone()).await;
        if reaped.tool_calls > 0 {
            warnings.push(format!(
                "stopped {} leftover process(es) of a previous run",
                reaped.tool_calls
            ));
        }
        let state = self.clone();
        match tokio::task::spawn_blocking(move || bootstrap_ai_blocking(&state)).await {
            Ok(found) => warnings.extend(found),
            Err(error) => warnings.push(format!("start-up cleanup stopped: {error}")),
        }
        warm_login_path().await;
        for warning in &warnings {
            log_line(LogLevel::Warn, "startup", warning);
        }
        let llm = llm_start_routine_impl(self, options).await;
        if let GatewayStart::Failed { error } = &llm.gateway {
            log_line(
                LogLevel::Error,
                "startup",
                &format!("gateway did not start: {}", error.message),
            );
        }
        let report = BootstrapReport { llm, warnings };
        self.startup_notices.finish(startup_notices(&report));
        report
    }

    async fn shutdown(&self) {
        // Runs first (their tool calls are answered), then MCP children and process groups;
        // mock servers and the gateway follow.
        agent_work_stop_impl(self).await;
        self.mocks.stop_all();
        stop_balance_scheduler(self);
        let state = self.clone();
        // The gateway drains in-flight requests for a few seconds: keep that off the runtime.
        let _ = tokio::task::spawn_blocking(move || {
            state.llm.gateway.shutdown(&state.llm, true);
        })
        .await;
        self.mock_history.flush();
    }
}

/// What the page shows after the start routine (`app_startup_report_impl`): a gateway that did
/// not start, then the LLM routine's failed steps, then this routine's own notices (leftover
/// processes stopped, cleanup that failed). Each is already in the diagnostic log.
#[must_use]
pub fn startup_notices(report: &BootstrapReport) -> Vec<String> {
    let gateway = match &report.llm.gateway {
        GatewayStart::Failed { error } => Some(format!("gateway did not start: {}", error.message)),
        _ => None,
    };
    gateway
        .into_iter()
        .chain(report.llm.warnings.iter().cloned())
        .chain(report.warnings.iter().cloned())
        .collect()
}

fn bootstrap_ai_blocking(state: &AppState) -> Vec<String> {
    let now = current_time_ms();
    let mut warnings = Vec::new();
    let dirs = state.data_dirs();
    if let Some(dirs) = dirs
        && let Err(error) =
            sweep_old_files(&dirs.root.join("tool-output"), TOOL_OUTPUT_MAX_AGE_MS, now)
    {
        warnings.push(format!("old tool output was not fully cleaned: {error}"));
    }
    sweep_session_temp_dirs(SESSION_TEMP_MAX_AGE);
    if let Err(error) = state
        .db()
        .write(spanbay_store::secrets::prune_orphan_transport)
    {
        warnings.push(format!("orphan transport secrets were not pruned: {error}"));
    }
    match state
        .db()
        .write(|tx| agent::purge_deleted_sessions(tx, now - DELETED_SESSION_GRACE_MS))
    {
        Ok(purged) => {
            for session_id in &purged {
                let _ = remove_session_temp_dir(session_id);
                if let Some(dirs) = dirs {
                    spanbay_agent::agent::tool_output_files::remove_session(
                        &dirs.root.join("tool-output"),
                        session_id,
                    );
                }
            }
        }
        Err(error) => warnings.push(format!("deleted chats were not purged: {error}")),
    }
    if dirs.is_some()
        && let Err(error) = agent_attachment_gc_impl(state)
    {
        warnings.push(format!("attachment cleanup failed: {}", error.message()));
    }
    warnings
}

fn sweep_old_files(dir: &Path, max_age_ms: i64, now_ms: i64) -> std::io::Result<()> {
    // Best-effort symlink guard without a dirfd dependency: check root and child entries with
    // non-following metadata (`symlink_metadata` / `DirEntry::file_type`) and unlink only regular
    // files. A narrow path-based TOCTOU window remains if a concurrent local process swaps a
    // checked entry for a symlink before `read_dir`/`remove_file`.
    fn is_expired(meta: &std::fs::Metadata, max_age_ms: i64, now_ms: i64) -> std::io::Result<bool> {
        Ok(meta
            .modified()?
            .duration_since(UNIX_EPOCH)
            .ok()
            .and_then(|age| i64::try_from(age.as_millis()).ok())
            .is_some_and(|modified_ms| now_ms.saturating_sub(modified_ms) > max_age_ms))
    }
    fn remember_err(first_err: &mut Option<std::io::Error>, error: std::io::Error) {
        if error.kind() != std::io::ErrorKind::NotFound && first_err.is_none() {
            *first_err = Some(error);
        }
    }
    fn remove_old_files(
        dir: &Path,
        max_age_ms: i64,
        now_ms: i64,
        first_err: &mut Option<std::io::Error>,
    ) -> bool {
        let entries = match std::fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(error) => {
                remember_err(first_err, error);
                return false;
            }
        };
        let mut removed_any = false;
        for entry in entries {
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) => {
                    remember_err(first_err, error);
                    continue;
                }
            };
            let file_type = match entry.file_type() {
                Ok(file_type) => file_type,
                Err(error) => {
                    remember_err(first_err, error);
                    continue;
                }
            };
            if file_type.is_symlink() || !file_type.is_file() {
                continue;
            }
            let path = entry.path();
            let meta = match std::fs::symlink_metadata(&path) {
                Ok(meta) => meta,
                Err(error) => {
                    remember_err(first_err, error);
                    continue;
                }
            };
            if meta.file_type().is_symlink() || !meta.file_type().is_file() {
                continue;
            }
            match is_expired(&meta, max_age_ms, now_ms) {
                Ok(true) => match std::fs::remove_file(&path) {
                    Ok(()) => removed_any = true,
                    Err(error) => remember_err(first_err, error),
                },
                Ok(false) => {}
                Err(error) => remember_err(first_err, error),
            }
        }
        removed_any
    }
    let root_meta = match std::fs::symlink_metadata(dir) {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    if root_meta.file_type().is_symlink() || !root_meta.is_dir() {
        return Ok(());
    }
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    let mut first_err: Option<std::io::Error> = None;
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => {
                remember_err(&mut first_err, error);
                continue;
            }
        };
        let file_type = match entry.file_type() {
            Ok(file_type) => file_type,
            Err(error) => {
                remember_err(&mut first_err, error);
                continue;
            }
        };
        if file_type.is_symlink() || !file_type.is_dir() {
            continue;
        }
        let session = entry.path();
        let session_meta = match std::fs::symlink_metadata(&session) {
            Ok(meta) => meta,
            Err(error) => {
                remember_err(&mut first_err, error);
                continue;
            }
        };
        if session_meta.file_type().is_symlink() || !session_meta.is_dir() {
            continue;
        }
        let removed_any = remove_old_files(&session, max_age_ms, now_ms, &mut first_err);
        let remove_empty = removed_any
            || match is_expired(&session_meta, max_age_ms, now_ms) {
                Ok(expired) => expired,
                Err(error) => {
                    remember_err(&mut first_err, error);
                    false
                }
            };
        if remove_empty {
            match std::fs::remove_dir(&session) {
                Ok(()) => {}
                Err(error)
                    if matches!(
                        error.kind(),
                        std::io::ErrorKind::DirectoryNotEmpty | std::io::ErrorKind::NotFound
                    ) => {}
                Err(error) => remember_err(&mut first_err, error),
            }
        }
    }
    remove_old_files(dir, max_age_ms, now_ms, &mut first_err);
    match first_err {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retention_removes_old_spills_and_preserves_fresh_empty_session_dirs() {
        use std::time::{Duration, SystemTime};
        let root =
            std::env::temp_dir().join(format!("spanbay-spill-retention-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let old_dir = root.join("old-session");
        let live_dir = root.join("live-session");
        let fresh_empty_dir = root.join("fresh-empty-session");
        std::fs::create_dir_all(&old_dir).unwrap();
        std::fs::create_dir_all(&live_dir).unwrap();
        std::fs::create_dir_all(&fresh_empty_dir).unwrap();
        let old = old_dir.join("call");
        let fresh = live_dir.join("call");
        std::fs::write(&old, "old").unwrap();
        std::fs::write(&fresh, "fresh").unwrap();
        let old_time = SystemTime::now() - Duration::from_secs(8 * 24 * 60 * 60);
        std::fs::OpenOptions::new()
            .write(true)
            .open(&old)
            .unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(old_time))
            .unwrap();
        sweep_old_files(&root, TOOL_OUTPUT_MAX_AGE_MS, current_time_ms()).unwrap();
        assert!(!old.exists() && !old_dir.exists());
        assert!(fresh.exists());
        assert!(
            fresh_empty_dir.exists(),
            "freshly created empty session dir must not be deleted while active"
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn retention_ignores_symlinked_root_and_child_entries() {
        use std::os::unix::fs::symlink;
        use std::time::{Duration, SystemTime};

        let base =
            std::env::temp_dir().join(format!("spanbay-spill-symlink-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let target_dir = base.join("external-target");
        let target_subdir = base.join("external-child");
        let root_link = base.join("root-link");
        let real_root = base.join("real-root");
        std::fs::create_dir_all(&target_dir).unwrap();
        std::fs::create_dir_all(&target_subdir).unwrap();
        std::fs::create_dir_all(&real_root).unwrap();

        let old_time = SystemTime::now() - Duration::from_secs(8 * 24 * 60 * 60);
        let write_old = |path: &Path| {
            std::fs::write(path, "old").unwrap();
            std::fs::OpenOptions::new()
                .write(true)
                .open(path)
                .unwrap()
                .set_times(std::fs::FileTimes::new().set_modified(old_time))
                .unwrap();
        };
        let root_target_file = target_dir.join("keep-root");
        let child_target_file = target_subdir.join("keep-child");
        let file_target = base.join("keep-file");
        write_old(&root_target_file);
        write_old(&child_target_file);
        write_old(&file_target);

        symlink(&target_dir, &root_link).unwrap();
        sweep_old_files(&root_link, TOOL_OUTPUT_MAX_AGE_MS, current_time_ms()).unwrap();
        assert!(
            root_target_file.exists(),
            "symlinked root must not be swept"
        );

        symlink(&target_subdir, real_root.join("linked-session")).unwrap();
        symlink(&file_target, real_root.join("linked-file")).unwrap();
        sweep_old_files(&real_root, TOOL_OUTPUT_MAX_AGE_MS, current_time_ms()).unwrap();
        assert!(
            child_target_file.exists(),
            "symlinked child directory must not be entered"
        );
        assert!(
            file_target.exists(),
            "symlinked file target must not be deleted"
        );
        assert!(
            real_root.join("linked-file").symlink_metadata().is_ok(),
            "symlinked file entry must be skipped"
        );

        std::fs::remove_dir_all(&base).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn retention_continues_past_unreadable_child_and_returns_first_error() {
        use std::os::unix::fs::PermissionsExt;
        use std::time::{Duration, SystemTime};

        let root =
            std::env::temp_dir().join(format!("spanbay-spill-continue-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let blocked = root.join("a-blocked");
        let cleanable = root.join("z-cleanable");
        std::fs::create_dir_all(&blocked).unwrap();
        std::fs::create_dir_all(&cleanable).unwrap();
        let old_file = cleanable.join("old");
        let root_old = root.join("root-old");
        let old_time = SystemTime::now() - Duration::from_secs(8 * 24 * 60 * 60);
        for path in [&old_file, &root_old] {
            std::fs::write(path, "old").unwrap();
            std::fs::OpenOptions::new()
                .write(true)
                .open(path)
                .unwrap()
                .set_times(std::fs::FileTimes::new().set_modified(old_time))
                .unwrap();
        }
        std::fs::set_permissions(&blocked, std::fs::Permissions::from_mode(0o000)).unwrap();
        let blocked_error = std::fs::read_dir(&blocked).err().map(|error| error.kind());
        let outcome = sweep_old_files(&root, TOOL_OUTPUT_MAX_AGE_MS, current_time_ms());
        std::fs::set_permissions(&blocked, std::fs::Permissions::from_mode(0o700)).unwrap();

        assert!(!old_file.exists() && !cleanable.exists());
        assert!(!root_old.exists());
        match blocked_error {
            Some(kind) => assert_eq!(outcome.unwrap_err().kind(), kind),
            None => assert!(outcome.is_ok()),
        }
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn retention_removes_expired_empty_dirs_and_ignores_missing_roots() {
        use std::time::{Duration, SystemTime};

        let root =
            std::env::temp_dir().join(format!("spanbay-spill-empty-age-{}", std::process::id()));
        let old_empty = root.join("old-empty-session");
        std::fs::create_dir_all(&old_empty).unwrap();
        std::fs::File::open(&old_empty)
            .unwrap()
            .set_times(
                std::fs::FileTimes::new()
                    .set_modified(SystemTime::now() - Duration::from_secs(8 * 24 * 60 * 60)),
            )
            .unwrap();
        sweep_old_files(&root, TOOL_OUTPUT_MAX_AGE_MS, current_time_ms()).unwrap();
        assert!(!old_empty.exists());
        std::fs::remove_dir_all(&root).unwrap();
        sweep_old_files(&root, TOOL_OUTPUT_MAX_AGE_MS, current_time_ms()).unwrap();
    }

    #[test]
    fn the_page_hears_the_gateway_first_then_the_failed_steps() {
        let llm = StartReport {
            gateway: GatewayStart::Failed {
                error: spanbay_llm::llm::gateway::GatewayError {
                    code: "port_in_use".into(),
                    message: "port 4000 is in use".into(),
                    port: 4000,
                },
            },
            catalog_ready: true,
            catalog_refresh_started: false,
            recovered_probe_runs: 0,
            balance_scheduler_started: true,
            tz_offset_minutes: 0,
            log_rows_pruned: 0,
            captures_pruned: 0,
            warnings: vec!["catalog seed: disk full".into()],
        };
        let report = BootstrapReport {
            llm,
            warnings: vec!["stopped 2 leftover process(es) of a previous run".into()],
        };
        assert_eq!(
            startup_notices(&report),
            [
                "gateway did not start: port 4000 is in use",
                "catalog seed: disk full",
                "stopped 2 leftover process(es) of a previous run",
            ]
        );
        let quiet = BootstrapReport {
            llm: StartReport {
                gateway: GatewayStart::Off,
                warnings: Vec::new(),
                ..report.llm
            },
            warnings: Vec::new(),
        };
        assert!(startup_notices(&quiet).is_empty());
    }
}
