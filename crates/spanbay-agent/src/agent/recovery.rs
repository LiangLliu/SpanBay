//! Startup recovery for incomplete agent file-change journals left behind by a crash.

use std::path::Path;

use spanbay_base::crypto::sha256_hex;
use spanbay_base::error::AppError;
use spanbay_store::{Db, agent, write};

use super::runtime::AgentRuntime;

/// Runs the cheap, synchronous agent recovery steps on app startup: interrupts runs left active
/// by a previous process and their boards, revokes full-access mode, pauses persisted queues, seeds unseen runs
/// and plans, and reconciles half-written file-change journal rows.
///
/// # Errors
/// [`AppError::Database`] when a recovery query or update fails.
pub fn recover_on_start(db: &Db, agent_rt: &AgentRuntime, now_ms: i64) -> Result<(), AppError> {
    let store = db.conn()?;
    // Full access lasts until the app restarts.
    write(&store, |tx| {
        agent::interrupt_unfinished_agent_runs(tx, now_ms)?;
        // A board that was running waits for the user's Resume (D-397).
        agent::mark_interrupted_boards_on_startup(tx, now_ms)?;
        agent::end_full_access(tx)
    })?;
    // A queue left from the last launch waits for the user instead of sending on its own;
    // the pause lives in memory because the restart itself is the reason.
    for session_id in agent::sessions_with_queue(&store)? {
        agent_rt.runs.pause_queue(&session_id);
    }
    // Counts the finished runs nobody opened and settles a file journal a crash left half
    // written.
    agent_rt.seed_unseen_runs(&store);
    // Plan mode outlives a relaunch.
    agent_rt.seed_plans(&store);
    recover_file_journal(&store)?;
    Ok(())
}
/// Completes or drops the journal rows a crash left `Applying`: a row whose file now holds the
/// expected post-edit hash (for a delete: whose file is gone) is finished (undoable); any other
/// row belongs to an incomplete change and is deleted.
///
/// # Errors
/// [`AppError::Database`] when the journal cannot be read or updated.
pub fn recover_file_journal(store: &spanbay_store::DbConnection) -> Result<(), AppError> {
    let rows = agent::list_applying_file_changes(store)?;
    for row in rows {
        let workspace = match row.folder.clone() {
            Some(folder) => Some(folder),
            None => agent::get_agent_session(store, &row.session_id)?
                .and_then(|session| session.workspace_dir),
        };
        let written = workspace
            .and_then(|dir| std::fs::read(Path::new(&dir).join(&row.path)).ok())
            .map(|bytes| sha256_hex(&bytes));
        // A delete (an edit row without an after hash) is complete once the file is gone.
        let deleted = row.after_sha256.is_none() && row.before_sha256.is_some();
        // One transaction per row: a failed row does not undo the ones settled before it.
        if written == row.after_sha256 && (written.is_some() || deleted) {
            write(store, |tx| agent::finish_file_change(tx, &row.id))?;
        } else {
            write(store, |tx| agent::delete_file_change(tx, &row.id))?;
        }
    }
    Ok(())
}
