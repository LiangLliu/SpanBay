//! Agent data retention and attachment-blob clearing, invoked by `spanbay-app::app::data_service`.
//!
//! Keep chat-retention selection/soft-deletion and attachment-blob clearing
//! inside the agent domain while `spanbay-app::app::data_service` orchestrates settings, storage
//! reporting and background scheduling.

use std::path::Path;

use spanbay_attachments::{AttachmentStore, blobs_lock};
use spanbay_base::error::AppError;
use spanbay_store::{Db, agent, workspace};

use crate::agent::runtime::AgentRuntime;

const DAY_MS: i64 = 24 * 60 * 60 * 1000;

/// Longest "older than" age accepted (ten years).
pub const MAX_RETENTION_DAYS: u32 = 3650;

/// Summary of cleared attachment blobs.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AttachmentClearSummary {
    /// Non-derived attachments removed.
    pub removed: u64,
    /// Bytes freed on disk.
    pub freed_bytes: u64,
    /// Chats with a message that showed a removed attachment.
    pub chats: u64,
}

/// Validates a retention age (`0..=MAX_RETENTION_DAYS`).
///
/// # Errors
/// [`AppError::Validation`] when `days > MAX_RETENTION_DAYS`.
pub fn checked_days(days: u32) -> Result<u32, AppError> {
    if days > MAX_RETENTION_DAYS {
        return Err(AppError::validation(format!(
            "days must be between 1 and {MAX_RETENTION_DAYS}"
        )));
    }
    Ok(days)
}

fn retention_cutoff(now_ms: i64, days: u32) -> i64 {
    now_ms.saturating_sub(i64::from(days) * DAY_MS)
}

/// How many chats deleting those last used more than `days` ago would remove; 0 days is "Off".
///
/// # Errors
/// [`AppError::Validation`] for more than 3650 days, [`AppError::Database`] on a read failure.
pub fn chat_retention_preview(db: &Db, days: u32, now_ms: i64) -> Result<u64, AppError> {
    if checked_days(days)? == 0 {
        return Ok(0);
    }
    let cutoff = retention_cutoff(now_ms, days);
    let chats = workspace::retention_candidates(&*db.conn()?, cutoff)?;
    Ok(u64::try_from(chats.len()).unwrap_or(u64::MAX))
}

/// Soft-deletes chats last used more than `days` ago at `now_ms` (0 days is "Off": nothing).
///
/// # Errors
/// [`AppError::Validation`] for more than 3650 days, [`AppError::Database`] on a DB failure.
pub fn chat_retention_apply(
    db: &Db,
    agent_rt: &AgentRuntime,
    days: u32,
    now_ms: i64,
) -> Result<u64, AppError> {
    if checked_days(days)? == 0 {
        return Ok(0);
    }
    let candidates = workspace::retention_candidates(&*db.conn()?, retention_cutoff(now_ms, days))?;
    let mut deleted = 0;
    for id in candidates {
        if agent_rt.has_active_chat_or_board_work(&id) {
            continue;
        }
        if db
            .conn()
            .ok()
            .and_then(|conn| {
                let active_run = agent::has_active_agent_run(&conn, &id).ok()?;
                let active_board = agent::load_board(&conn, &id).ok()?.is_some_and(|board| {
                    matches!(
                        board.status,
                        spanbay_model::agent::board::BoardStatus::Running
                            | spanbay_model::agent::board::BoardStatus::Attention
                    )
                });
                Some(active_run || active_board)
            })
            .unwrap_or(true)
        {
            continue;
        }
        match db.write(|tx| agent_rt.cancel_and_soft_delete(tx, &id, now_ms)) {
            Ok(true) => deleted += 1,
            Ok(false) => {}
            Err(error) => return Err(AppError::from(error)),
        }
    }
    Ok(deleted)
}

/// Removes stored files of attachments older than `older_than_days` (`None` = all) together with
/// derived PDF text; when `dry_run` is true, reports without deleting.
///
/// # Errors
/// [`AppError::Validation`] for an age over 3650 days, [`AppError::Io`] / [`AppError::Database`]
/// on failure.
pub fn clear_attachments(
    db: &Db,
    store: &AttachmentStore,
    open_tmp_dir: Option<&Path>,
    older_than_days: Option<u32>,
    dry_run: bool,
    now_ms: i64,
) -> Result<AttachmentClearSummary, AppError> {
    let cutoff = older_than_days
        .map(|days| checked_days(days).map(|days| retention_cutoff(now_ms, days)))
        .transpose()?;
    let _blobs = blobs_lock();
    let (present, linked, chats) = db.read(|connection| -> Result<_, AppError> {
        let keep = agent::journal_blob_shas(connection)?;
        let present: Vec<_> = workspace::clearable_attachments(connection, cutoff, &keep)?
            .into_iter()
            .filter(|row| store.exists(&row.sha256))
            .collect();
        let linked: Vec<String> = present
            .iter()
            .filter(|row| row.linked)
            .map(|row| row.id.clone())
            .collect();
        let chats = workspace::chats_with_attachments(connection, &linked)?;
        Ok((present, linked, chats))
    })?;
    let summary = AttachmentClearSummary {
        removed: u64::try_from(present.iter().filter(|row| !row.derived).count())
            .unwrap_or(u64::MAX),
        freed_bytes: present.iter().map(|row| row.size_bytes).sum(),
        chats,
    };
    if dry_run {
        return Ok(summary);
    }
    if let Some(dir) = open_tmp_dir {
        let _ = std::fs::remove_dir_all(dir);
    }
    for row in &present {
        store.remove(&row.sha256)?;
    }
    let unlinked: Vec<String> = present
        .iter()
        .filter(|row| !row.linked)
        .map(|row| row.id.clone())
        .collect();
    db.write(|tx| {
        workspace::forget_attachment_previews(tx, &linked)?;
        agent::delete_attachment_rows(tx, &unlinked)
    })?;
    Ok(summary)
}
