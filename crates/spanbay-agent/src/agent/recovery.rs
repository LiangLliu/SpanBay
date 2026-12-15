//! Startup recovery: interrupted runs (judged resumable or not, D-407), incomplete agent
//! file-change journals left behind by a crash.

use std::path::Path;

use spanbay_base::crypto::sha256_hex;
use spanbay_base::error::AppError;
use spanbay_model::agent::resume::{RESUME_FORMAT, ResumeState, UnresumableReason};
use spanbay_model::agent::{AgentRunKind, AgentRunSummary};
use spanbay_store::{Db, DbConnection, agent, write};

use super::limits::MAX_RESUMES;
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
    // The journal first: a resume reads it to tell what an interrupted file change did.
    recover_file_journal(&store)?;
    judge_interrupted_runs(&store)?;
    agent_rt.refresh_restored_gates(&store);
    Ok(())
}

/// Why `run` (interrupted by the restart) cannot be resumed; `None` when it can. A board's root
/// is resumed through its board, a `task` sub-agent through its parent's call; the rest is
/// the user's choice.
fn unresumable(
    store: &DbConnection,
    run: &AgentRunSummary,
) -> Result<Option<UnresumableReason>, AppError> {
    if run.kind == AgentRunKind::Background {
        return Ok(Some(UnresumableReason::Kind));
    }
    let Some((counters, format)) = agent::run_counters(store, &run.run_id)? else {
        return Ok(Some(UnresumableReason::Deleted));
    };
    if format != RESUME_FORMAT {
        return Ok(Some(UnresumableReason::Format));
    }
    if counters.resumes >= MAX_RESUMES {
        return Ok(Some(UnresumableReason::Limit));
    }
    let Some(session) = agent::get_agent_session(store, &run.session_id)?
        .filter(|session| session.deleted_at_ms.is_none())
    else {
        return Ok(Some(UnresumableReason::Deleted));
    };
    if session.target.is_none() {
        return Ok(Some(UnresumableReason::Model));
    }
    if session
        .workspace_dir
        .as_deref()
        .is_some_and(|dir| !Path::new(dir).is_dir())
    {
        return Ok(Some(UnresumableReason::Workspace));
    }
    if run.kind == AgentRunKind::Subagent
        && let Some(parent_id) = &run.parent_run_id
        && !subagent_parent_allows_resume(store, parent_id)?
    {
        return Ok(Some(UnresumableReason::Kind));
    }
    Ok(None)
}

/// Whether `parent_id` can still carry on its interrupted sub-agent: a board's background root
/// (resumed through its board) or a main run whose resume chain has a resumable run.
fn subagent_parent_allows_resume(store: &DbConnection, parent_id: &str) -> Result<bool, AppError> {
    let Some(parent) = agent::get_agent_run(store, parent_id)? else {
        return Ok(false);
    };
    if parent.kind == AgentRunKind::Background {
        return Ok(true);
    }
    if parent.kind != AgentRunKind::Main {
        return Ok(false);
    }
    match parent.resume.as_ref().map(|resume| resume.state) {
        Some(ResumeState::Resumable) => Ok(true),
        Some(ResumeState::Resumed) => {
            let Some(tip) =
                agent::resumable_run_of_session(store, &parent.session_id, AgentRunKind::Main)?
            else {
                return Ok(false);
            };
            let chain = agent::resume_chain_run_ids(store, &tip.run_id)?;
            Ok(chain.iter().any(|id| id == &parent.run_id))
        }
        _ => Ok(false),
    }
}

/// Judges every run the restart interrupted: resumable, or not with the reason. What an
/// unresumable run left goes as a finished run's would: its steers to the chat's queue (a child's
/// are dropped) and its open gates are moot. A board root keeps its gates for the board's resume.
fn judge_interrupted_runs(store: &DbConnection) -> Result<(), AppError> {
    // Judge main runs first so sub-agent checks see their parent's final resume state.
    let mut runs = agent::unjudged_interrupted_runs(store)?;
    runs.sort_by_key(|run| match run.kind {
        AgentRunKind::Main => 0_u8,
        AgentRunKind::Background => 1,
        AgentRunKind::Subagent => 2,
    });
    for run in runs {
        let reason = unresumable(store, &run)?;
        write(store, |tx| -> Result<(), AppError> {
            match reason {
                None => {
                    agent::switch_resume_state(
                        tx,
                        &run.run_id,
                        ResumeState::None,
                        ResumeState::Resumable,
                        None,
                    )?;
                }
                Some(reason) => {
                    agent::switch_resume_state(
                        tx,
                        &run.run_id,
                        ResumeState::None,
                        ResumeState::Unresumable,
                        Some(reason.as_str()),
                    )?;
                    if run.kind == AgentRunKind::Main {
                        agent::release_steers(tx, &run.run_id)?;
                        // A parent that was resumed once before may still have resumable
                        // sub-agents under an earlier ancestor in its chain.
                        for ancestor in agent::resume_chain_run_ids(tx, &run.run_id)? {
                            agent::dismiss_child_runs(tx, &ancestor)?;
                        }
                    } else {
                        agent::drop_steers(tx, &run.run_id)?;
                    }
                    if run.kind != AgentRunKind::Background {
                        agent::close_run_gates(tx, &run.run_id)?;
                    }
                }
            }
            Ok(())
        })?;
    }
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
