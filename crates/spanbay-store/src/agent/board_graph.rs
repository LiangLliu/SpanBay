//! The run board (D-394..D-396, D-402): one per chat, its stages, nodes and node dependencies.
//!
//! A replacement deletes the chat's board and inserts the new one in the caller's write, so the
//! foreign keys drop the old stages, nodes and dependencies and unlink their runs
//! (`agent_runs.board_task_id`). A soft-deleted chat hides its card; purging the chat cascades.

#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};

use rusqlite::{Connection, OptionalExtension, params};

use spanbay_base::id::prefixed_uuid;
use spanbay_model::agent::board::{
    Board, BoardCaps, BoardChangePatch, BoardDraft, BoardSessionCard, BoardStage, BoardStageDraft,
    BoardStageStatus, BoardStatus, BoardTask, BoardTaskDraft, BoardTaskStatus, check_board_change,
    validate_board_stages,
};

use super::{invalid_data, parse_enum, require_session};
use crate::sql::{enum_text, i64_from_usize, to_u32};
use crate::{StorageError, Tx};

/// Node statuses that count toward progress (keep in step with
/// [`BoardTaskStatus::is_finished`]; a cancelled node is not progress).
const FINISHED: &str = "('done', 'skipped')";

/// Replaces chat `session_id`'s board (if any) with `draft`, as `running`, and returns it.
///
/// # Errors
/// [`StorageError::InvalidAgentData`] when the chat does not exist or `draft` breaks a structure
/// rule ([`validate_board_stages`]).
pub fn replace_board(
    tx: &Tx<'_>,
    session_id: &str,
    draft: &BoardDraft,
    caps: BoardCaps,
    now_ms: i64,
) -> Result<Board, StorageError> {
    require_session(tx, session_id)?;
    validate(&draft.title, &draft.stages, caps)?;
    tx.prepare_cached("DELETE FROM agent_boards WHERE session_id = ?1")?
        .execute(params![session_id])?;
    let board_id = prefixed_uuid("bd");
    tx.prepare_cached(
        "INSERT INTO agent_boards
             (session_id, id, title, goal, origin, status, created_at_ms, updated_at_ms)
         VALUES (?1, ?2, ?3, ?4, ?5, 'running', ?6, ?6)",
    )?
    .execute(params![
        session_id,
        board_id,
        draft.title.trim(),
        draft.goal.trim(),
        enum_text(&draft.origin)?,
        now_ms
    ])?;
    for (ord, stage) in draft.stages.iter().enumerate() {
        let stage_id = insert_stage(tx, &board_id, ord, &stage.title)?;
        for (task_ord, task) in stage.tasks.iter().enumerate() {
            insert_task(tx, &board_id, &stage_id, task_ord, task)?;
        }
    }
    insert_deps(tx, &board_id, &draft.stages)?;
    stored_board(tx, session_id)
}

/// Chat `session_id`'s board, stages in order and nodes in stage order.
pub fn load_board(
    connection: &Connection,
    session_id: &str,
) -> Result<Option<Board>, StorageError> {
    let head = connection
        .prepare_cached(
            "SELECT id, title, goal, origin, status, created_at_ms, updated_at_ms
             FROM agent_boards WHERE session_id = ?1",
        )?
        .query_row(params![session_id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, i64>(5)?,
                row.get::<_, i64>(6)?,
            ))
        })
        .optional()?;
    let Some((id, title, goal, origin, status, created_at_ms, updated_at_ms)) = head else {
        return Ok(None);
    };

    let mut stages: Vec<BoardStage> = connection
        .prepare_cached(
            "SELECT id, ord, title FROM agent_board_stages WHERE board_id = ?1 ORDER BY ord",
        )?
        .query_map(params![id], |row| {
            Ok(BoardStage {
                id: row.get(0)?,
                ord: to_u32(row.get(1)?),
                title: row.get(2)?,
                status: BoardStageStatus::Pending,
                started_at_ms: None,
                finished_at_ms: None,
                tasks: Vec::new(),
            })
        })?
        .collect::<Result<_, _>>()?;
    let stage_index: HashMap<String, usize> = stages
        .iter()
        .enumerate()
        .map(|(index, stage)| (stage.id.clone(), index))
        .collect();

    let mut deps: HashMap<String, Vec<String>> = HashMap::new();
    let mut statement = connection.prepare_cached(
        "SELECT d.task_id, up.task_key FROM agent_board_task_deps d
         JOIN agent_board_tasks up ON up.id = d.depends_on
         WHERE up.board_id = ?1 ORDER BY up.ord, up.task_key",
    )?;
    for row in statement.query_map(params![id], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })? {
        let (task_id, key) = row?;
        deps.entry(task_id).or_default().push(key);
    }

    let mut statement = connection.prepare_cached(
        "SELECT id, stage_id, task_key, title, brief, node_function, model_role, kind, status,
                attempt, progress, output_summary, output_json, error, guidance, started_at_ms,
                finished_at_ms, ord, writes_json
         FROM agent_board_tasks WHERE board_id = ?1 ORDER BY ord, task_key",
    )?;
    let rows = statement.query_map(params![id], |row| {
        Ok(RawTask {
            id: row.get(0)?,
            stage_id: row.get(1)?,
            key: row.get(2)?,
            title: row.get(3)?,
            brief: row.get(4)?,
            function: row.get(5)?,
            model_role: row.get(6)?,
            kind: row.get(7)?,
            status: row.get(8)?,
            attempt: row.get(9)?,
            progress: row.get(10)?,
            output_summary: row.get(11)?,
            output_json: row.get(12)?,
            error: row.get(13)?,
            guidance: row.get(14)?,
            started_at_ms: row.get(15)?,
            finished_at_ms: row.get(16)?,
            ord: row.get(17)?,
            writes_json: row.get(18)?,
        })
    })?;
    for row in rows {
        let raw = row?;
        let Some(&index) = stage_index.get(&raw.stage_id) else {
            return Err(super::invalid("agent_board_tasks.stage_id", raw.stage_id));
        };
        let depends_on = deps.remove(&raw.id).unwrap_or_default();
        stages[index].tasks.push(raw.into_task(depends_on)?);
    }
    for stage in &mut stages {
        let statuses: Vec<BoardTaskStatus> = stage.tasks.iter().map(|task| task.status).collect();
        stage.status = BoardStageStatus::of(&statuses);
        stage.started_at_ms = stage
            .tasks
            .iter()
            .filter_map(|task| task.started_at_ms)
            .min();
        stage.finished_at_ms = (stage.status == BoardStageStatus::Done)
            .then(|| {
                stage
                    .tasks
                    .iter()
                    .filter_map(|task| task.finished_at_ms)
                    .max()
            })
            .flatten();
    }

    Ok(Some(Board {
        session_id: session_id.to_owned(),
        id,
        title,
        goal,
        origin: parse_enum("agent_boards.origin", &origin)?,
        status: parse_enum("agent_boards.status", &status)?,
        created_at_ms,
        updated_at_ms,
        stages,
    }))
}

/// Applies a confirmed change (D-396) to chat `session_id`'s board and returns it. Finished
/// nodes not listed for rework stay exactly as they are, ids and output included; reworked ones
/// go back to pending; unfinished ones keep their status and run links; nodes missing from
/// `patch` are dropped. Blocked marks are recomputed.
///
/// # Errors
/// [`StorageError::InvalidAgentData`] when the chat has no board, `patch` breaks a structure
/// rule, or it changes, moves or drops a finished node or changes a done stage.
pub fn apply_change_patch(
    tx: &Tx<'_>,
    session_id: &str,
    patch: &BoardChangePatch,
    caps: BoardCaps,
    now_ms: i64,
) -> Result<Board, StorageError> {
    let current = load_board(tx, session_id)?
        .ok_or_else(|| invalid_data(format!("chat {session_id} has no board")))?;
    check_board_change(&current, patch, caps).map_err(invalid_data)?;

    let rework: HashSet<&str> = patch.rework.iter().map(String::as_str).collect();
    let wanted: HashSet<&str> = patch
        .stages
        .iter()
        .flat_map(|stage| &stage.tasks)
        .map(|task| task.key.as_str())
        .collect();
    let existing: HashMap<&str, &BoardTask> = current
        .stages
        .iter()
        .flat_map(|stage| &stage.tasks)
        .map(|task| (task.key.as_str(), task))
        .collect();

    tx.prepare_cached("UPDATE agent_boards SET title = ?2, goal = ?3 WHERE id = ?1")?
        .execute(params![current.id, patch.title.trim(), patch.goal.trim()])?;
    let mut stage_ids = Vec::with_capacity(patch.stages.len());
    for (ord, stage) in patch.stages.iter().enumerate() {
        match current.stages.get(ord) {
            Some(kept) => {
                tx.prepare_cached("UPDATE agent_board_stages SET title = ?2 WHERE id = ?1")?
                    .execute(params![kept.id, stage.title.trim()])?;
                stage_ids.push(kept.id.clone());
            }
            None => stage_ids.push(insert_stage(tx, &current.id, ord, &stage.title)?),
        }
    }
    for (stage, stage_id) in patch.stages.iter().zip(&stage_ids) {
        for (ord, task) in stage.tasks.iter().enumerate() {
            match existing.get(task.key.as_str()) {
                Some(kept) => update_task(
                    tx,
                    &kept.id,
                    stage_id,
                    ord,
                    task,
                    rework.contains(task.key.as_str()),
                )?,
                None => {
                    insert_task(tx, &current.id, stage_id, ord, task)?;
                }
            }
        }
    }
    let mut drop_task = tx.prepare_cached("DELETE FROM agent_board_tasks WHERE id = ?1")?;
    for (key, task) in &existing {
        if !wanted.contains(key) {
            drop_task.execute(params![task.id])?;
        }
    }
    tx.prepare_cached("DELETE FROM agent_board_stages WHERE board_id = ?1 AND ord >= ?2")?
        .execute(params![current.id, i64_from_usize(patch.stages.len())])?;
    tx.prepare_cached(
        "DELETE FROM agent_board_task_deps
         WHERE task_id IN (SELECT id FROM agent_board_tasks WHERE board_id = ?1)",
    )?
    .execute(params![current.id])?;
    insert_deps(tx, &current.id, &patch.stages)?;
    recompute_blocked(tx, &current.id)?;
    touch_board(tx, &current.id, now_ms)?;
    stored_board(tx, session_id)
}

/// Sets chat `session_id`'s board status; returns whether the chat has a board.
pub fn set_board_status(
    tx: &Tx<'_>,
    session_id: &str,
    status: BoardStatus,
    now_ms: i64,
) -> Result<bool, StorageError> {
    Ok(tx
        .prepare_cached(
            "UPDATE agent_boards SET status = ?2, updated_at_ms = ?3 WHERE session_id = ?1",
        )?
        .execute(params![session_id, enum_text(&status)?, now_ms])?
        > 0)
}

/// Sets chat `session_id`'s board status to `to` when it is one of `from` (pause, resume,
/// attention); returns whether it changed.
pub fn switch_board_status(
    tx: &Tx<'_>,
    session_id: &str,
    from: &[BoardStatus],
    to: BoardStatus,
    now_ms: i64,
) -> Result<bool, StorageError> {
    let from = from.iter().map(enum_text).collect::<Result<Vec<_>, _>>()?;
    Ok(tx
        .prepare_cached(
            "UPDATE agent_boards SET status = ?2, updated_at_ms = ?3
             WHERE session_id = ?1 AND status IN (SELECT value FROM json_each(?4))",
        )?
        .execute(params![
            session_id,
            enum_text(&to)?,
            now_ms,
            serde_json::to_string(&from)?
        ])?
        > 0)
}

/// Sets node `task_id`'s status: entering `running` counts an attempt and stamps the start, a
/// finished or failed status stamps the end, any other clears it. Downstream blocked marks
/// follow. Returns whether the node exists.
pub fn set_board_task_status(
    tx: &Tx<'_>,
    task_id: &str,
    status: BoardTaskStatus,
    now_ms: i64,
) -> Result<bool, StorageError> {
    let board_id: Option<String> = tx
        .prepare_cached(
            "UPDATE agent_board_tasks
             SET status = ?2,
                 attempt = attempt + (?2 = 'running' AND status <> 'running'),
                 started_at_ms = CASE WHEN ?2 = 'running' AND status <> 'running' THEN ?3
                                      ELSE started_at_ms END,
                 finished_at_ms = CASE WHEN ?2 IN ('done', 'failed', 'skipped', 'cancelled')
                                       THEN ?3 END
             WHERE id = ?1 RETURNING board_id",
        )?
        .query_row(params![task_id, enum_text(&status)?, now_ms], |row| {
            row.get(0)
        })
        .optional()?;
    let Some(board_id) = board_id else {
        return Ok(false);
    };
    recompute_blocked(tx, &board_id)?;
    touch_board(tx, &board_id, now_ms)?;
    Ok(true)
}

/// Records node `task_id`'s output summary, structured output (JSON text) and error, replacing
/// earlier ones; returns whether the node exists.
///
/// # Errors
/// [`StorageError::InvalidAgentData`] when `output_json` is not JSON.
pub fn record_board_task_output(
    tx: &Tx<'_>,
    task_id: &str,
    output_summary: Option<&str>,
    output_json: Option<&str>,
    error: Option<&str>,
    now_ms: i64,
) -> Result<bool, StorageError> {
    if let Some(json) = output_json
        && serde_json::from_str::<serde::de::IgnoredAny>(json).is_err()
    {
        return Err(invalid_data(format!("node {task_id} output is not JSON")));
    }
    update_task_field(
        tx,
        "UPDATE agent_board_tasks SET output_summary = ?2, output_json = ?3, error = ?4
         WHERE id = ?1 RETURNING board_id",
        params![task_id, output_summary, output_json, error],
        now_ms,
    )
}

/// Sets node `task_id`'s progress percent (capped at 100); returns whether the node exists.
pub fn set_board_task_progress(
    tx: &Tx<'_>,
    task_id: &str,
    progress: u8,
    now_ms: i64,
) -> Result<bool, StorageError> {
    update_task_field(
        tx,
        "UPDATE agent_board_tasks SET progress = ?2 WHERE id = ?1 RETURNING board_id",
        params![task_id, progress.min(100)],
        now_ms,
    )
}

/// Sets or clears node `task_id`'s user guidance; returns whether the node exists.
pub fn set_board_task_guidance(
    tx: &Tx<'_>,
    task_id: &str,
    guidance: Option<&str>,
    now_ms: i64,
) -> Result<bool, StorageError> {
    update_task_field(
        tx,
        "UPDATE agent_board_tasks SET guidance = ?2 WHERE id = ?1 RETURNING board_id",
        params![task_id, guidance],
        now_ms,
    )
}

/// At startup: boards a previous process left `running` or `attention` become `interrupted`
/// (nothing resumes them on its own) and every `running` node goes back to `pending` with no
/// progress. Returns how many boards changed.
pub fn mark_interrupted_boards_on_startup(tx: &Tx<'_>, now_ms: i64) -> Result<usize, StorageError> {
    tx.execute(
        "UPDATE agent_board_tasks SET status = 'pending', progress = 0, started_at_ms = NULL
         WHERE status = 'running'",
        [],
    )?;
    Ok(tx.execute(
        "UPDATE agent_boards SET status = 'interrupted', updated_at_ms = ?1
         WHERE status IN ('running', 'attention')",
        params![now_ms],
    )?)
}

/// One card per chat that has a non-draft board and is not soft-deleted, most recently updated
/// first; `concurrency` is the node limit the cards show. One statement: per-stage node
/// statuses come back as a JSON array of arrays.
pub fn list_board_cards(
    connection: &Connection,
    concurrency: u32,
) -> Result<Vec<BoardSessionCard>, StorageError> {
    let mut statement = connection.prepare_cached(&format!(
        "SELECT b.session_id, s.title, b.id, b.title, b.status, b.updated_at_ms,
                (SELECT COUNT(*) FROM agent_board_tasks t WHERE t.board_id = b.id),
                (SELECT COUNT(*) FROM agent_board_tasks t
                 WHERE t.board_id = b.id AND t.status IN {FINISHED}),
                (SELECT COUNT(*) FROM agent_board_stages st WHERE st.board_id = b.id),
                cur.ord, cur.title, s.workspace_dir,
                (SELECT COUNT(*) FROM agent_board_tasks t
                 WHERE t.board_id = b.id AND t.status = 'running'),
                (SELECT COUNT(DISTINCT t.id) FROM agent_board_tasks t
                 JOIN agent_runs r ON r.board_task_id = t.id
                 WHERE t.board_id = b.id AND r.status = 'waiting_approval'),
                (SELECT json_group_array(json(
                            (SELECT json_group_array(t.status ORDER BY t.ord, t.task_key)
                             FROM agent_board_tasks t WHERE t.stage_id = st.id))
                         ORDER BY st.ord)
                 FROM agent_board_stages st WHERE st.board_id = b.id)
         FROM agent_boards b
         JOIN agent_sessions s ON s.id = b.session_id
         LEFT JOIN agent_board_stages cur ON cur.id = (
             SELECT st.id FROM agent_board_stages st
             WHERE st.board_id = b.id AND EXISTS (
                 SELECT 1 FROM agent_board_tasks t
                 WHERE t.stage_id = st.id AND t.status NOT IN {FINISHED})
             ORDER BY st.ord LIMIT 1)
         WHERE s.deleted_at_ms IS NULL
         ORDER BY b.updated_at_ms DESC, b.session_id"
    ))?;
    let rows = statement.query_map([], |row| {
        Ok(RawCard {
            session_id: row.get(0)?,
            session_title: row.get(1)?,
            board_id: row.get(2)?,
            board_title: row.get(3)?,
            status: row.get(4)?,
            updated_at_ms: row.get(5)?,
            total: row.get(6)?,
            done: row.get(7)?,
            stage_count: row.get(8)?,
            current_stage_ord: row.get(9)?,
            current_stage_title: row.get(10)?,
            workspace_dir: row.get(11)?,
            running: row.get(12)?,
            waiting: row.get(13)?,
            stages_json: row.get(14)?,
        })
    })?;
    let mut cards = Vec::new();
    for row in rows {
        let raw = row?;
        let status: BoardStatus = parse_enum("agent_boards.status", &raw.status)?;
        let group = status.card_group();
        let stages = serde_json::from_str::<Vec<Vec<String>>>(&raw.stages_json)
            .map_err(|_| invalid_data(format!("board {} stage statuses", raw.board_id)))?
            .iter()
            .map(|nodes| {
                nodes
                    .iter()
                    .map(|status| parse_enum("agent_board_tasks.status", status))
                    .collect::<Result<Vec<BoardTaskStatus>, _>>()
            })
            .collect::<Result<_, _>>()?;
        cards.push(BoardSessionCard {
            session_id: raw.session_id,
            session_title: raw.session_title,
            board_id: raw.board_id,
            board_title: raw.board_title,
            status,
            group,
            done: to_u32(raw.done),
            total: to_u32(raw.total),
            stage_count: to_u32(raw.stage_count),
            current_stage_ord: raw.current_stage_ord.map(to_u32),
            current_stage_title: raw.current_stage_title,
            updated_at_ms: raw.updated_at_ms,
            stages,
            workspace_dir: raw.workspace_dir.filter(|dir| !dir.is_empty()),
            running: to_u32(raw.running),
            concurrency,
            waiting: to_u32(raw.waiting),
        });
    }
    Ok(cards)
}

/// A card row before its enum and JSON columns are parsed.
struct RawCard {
    session_id: String,
    session_title: String,
    board_id: String,
    board_title: String,
    status: String,
    updated_at_ms: i64,
    total: i64,
    done: i64,
    stage_count: i64,
    current_stage_ord: Option<i64>,
    current_stage_title: Option<String>,
    workspace_dir: Option<String>,
    running: i64,
    waiting: i64,
    stages_json: String,
}

/// Node `task_id`'s status, or `None` when the node is gone (its board was replaced).
pub fn board_task_status(
    connection: &Connection,
    task_id: &str,
) -> Result<Option<BoardTaskStatus>, StorageError> {
    let status: Option<String> = connection
        .prepare_cached("SELECT status FROM agent_board_tasks WHERE id = ?1")?
        .query_row(params![task_id], |row| row.get(0))
        .optional()?;
    status
        .map(|status| parse_enum("agent_board_tasks.status", &status))
        .transpose()
}

/// The files node `task_id` declared it changes, or `None` when the node is gone.
///
/// # Errors
/// [`StorageError::InvalidAgentData`] when its `writes_json` is not a list of paths.
pub fn board_task_writes(
    connection: &Connection,
    task_id: &str,
) -> Result<Option<Vec<String>>, StorageError> {
    let writes: Option<String> = connection
        .prepare_cached("SELECT writes_json FROM agent_board_tasks WHERE id = ?1")?
        .query_row(params![task_id], |row| row.get(0))
        .optional()?;
    writes
        .map(|json| {
            serde_json::from_str(&json)
                .map_err(|error| invalid_data(format!("agent_board_tasks.writes_json: {error}")))
        })
        .transpose()
}

/// A node row as SQLite returns it, before its enum columns are parsed.
struct RawTask {
    id: String,
    stage_id: String,
    key: String,
    title: String,
    brief: String,
    function: String,
    model_role: Option<String>,
    kind: Option<String>,
    status: String,
    attempt: i64,
    progress: i64,
    output_summary: Option<String>,
    output_json: Option<String>,
    error: Option<String>,
    guidance: Option<String>,
    started_at_ms: Option<i64>,
    finished_at_ms: Option<i64>,
    ord: i64,
    writes_json: String,
}

impl RawTask {
    fn into_task(self, depends_on: Vec<String>) -> Result<BoardTask, StorageError> {
        Ok(BoardTask {
            function: parse_enum("agent_board_tasks.node_function", &self.function)?,
            model_role: self
                .model_role
                .map(|role| parse_enum("agent_board_tasks.model_role", &role))
                .transpose()?,
            kind: self
                .kind
                .map(|kind| parse_enum("agent_board_tasks.kind", &kind))
                .transpose()?,
            status: parse_enum("agent_board_tasks.status", &self.status)?,
            writes: serde_json::from_str(&self.writes_json)
                .map_err(|error| invalid_data(format!("agent_board_tasks.writes_json: {error}")))?,
            attempt: to_u32(self.attempt),
            progress: u8::try_from(self.progress.clamp(0, 100)).unwrap_or(100),
            id: self.id,
            stage_id: self.stage_id,
            key: self.key,
            title: self.title,
            brief: self.brief,
            output_summary: self.output_summary,
            output_json: self.output_json,
            error: self.error,
            guidance: self.guidance,
            started_at_ms: self.started_at_ms,
            finished_at_ms: self.finished_at_ms,
            ord: to_u32(self.ord),
            depends_on,
        })
    }
}

/// The structure rules plus a board title.
fn validate(title: &str, stages: &[BoardStageDraft], caps: BoardCaps) -> Result<(), StorageError> {
    if title.trim().is_empty() {
        return Err(invalid_data("a board needs a title"));
    }
    validate_board_stages(stages, caps).map_err(invalid_data)
}

/// The board just written; it exists because the caller's write created or kept it.
fn stored_board(tx: &Tx<'_>, session_id: &str) -> Result<Board, StorageError> {
    load_board(tx, session_id)?
        .ok_or_else(|| StorageError::internal(format!("board of chat {session_id} vanished")))
}

fn insert_stage(
    tx: &Tx<'_>,
    board_id: &str,
    ord: usize,
    title: &str,
) -> Result<String, StorageError> {
    let id = prefixed_uuid("bs");
    tx.prepare_cached(
        "INSERT INTO agent_board_stages (id, board_id, ord, title) VALUES (?1, ?2, ?3, ?4)",
    )?
    .execute(params![id, board_id, i64_from_usize(ord), title.trim()])?;
    Ok(id)
}

fn insert_task(
    tx: &Tx<'_>,
    board_id: &str,
    stage_id: &str,
    ord: usize,
    task: &BoardTaskDraft,
) -> Result<String, StorageError> {
    let id = prefixed_uuid("bt");
    tx.prepare_cached(
        "INSERT INTO agent_board_tasks
             (id, board_id, stage_id, task_key, ord, title, brief, node_function, model_role, kind,
              writes_json)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
    )?
    .execute(params![
        id,
        board_id,
        stage_id,
        task.key,
        i64_from_usize(ord),
        task.title.trim(),
        task.brief.trim(),
        enum_text(&task.function)?,
        task.model_role.as_ref().map(enum_text).transpose()?,
        task.kind.as_ref().map(enum_text).transpose()?,
        writes_text(&task.writes)?,
    ])?;
    Ok(id)
}

fn writes_text(writes: &[String]) -> Result<String, StorageError> {
    serde_json::to_string(writes).map_err(|error| StorageError::internal(error.to_string()))
}

/// Rewrites kept node `task_id` as `task` at `stage_id`/`ord`; a reworked node starts over.
fn update_task(
    tx: &Tx<'_>,
    task_id: &str,
    stage_id: &str,
    ord: usize,
    task: &BoardTaskDraft,
    rework: bool,
) -> Result<(), StorageError> {
    tx.prepare_cached(
        "UPDATE agent_board_tasks
         SET stage_id = ?2, ord = ?3, title = ?4, brief = ?5, node_function = ?6, model_role = ?7,
             kind = ?8, writes_json = ?9
         WHERE id = ?1",
    )?
    .execute(params![
        task_id,
        stage_id,
        i64_from_usize(ord),
        task.title.trim(),
        task.brief.trim(),
        enum_text(&task.function)?,
        task.model_role.as_ref().map(enum_text).transpose()?,
        task.kind.as_ref().map(enum_text).transpose()?,
        writes_text(&task.writes)?,
    ])?;
    if rework {
        tx.prepare_cached(
            "UPDATE agent_board_tasks
             SET status = 'pending', progress = 0, output_summary = NULL, output_json = NULL,
                 error = NULL, started_at_ms = NULL, finished_at_ms = NULL
             WHERE id = ?1",
        )?
        .execute(params![task_id])?;
    }
    Ok(())
}

/// Inserts the dependency rows of `stages`, whose nodes are already on board `board_id`.
fn insert_deps(
    tx: &Tx<'_>,
    board_id: &str,
    stages: &[BoardStageDraft],
) -> Result<(), StorageError> {
    let mut statement = tx.prepare_cached(
        "INSERT OR IGNORE INTO agent_board_task_deps (task_id, depends_on)
         SELECT t.id, up.id FROM agent_board_tasks t, agent_board_tasks up
         WHERE t.board_id = ?1 AND t.task_key = ?2 AND up.board_id = ?1 AND up.task_key = ?3",
    )?;
    for task in stages.iter().flat_map(|stage| &stage.tasks) {
        for dep in &task.depends_on {
            statement.execute(params![board_id, task.key, dep])?;
        }
    }
    Ok(())
}

/// Runs a single-node `UPDATE ... RETURNING board_id`, then bumps the board's update time.
fn update_task_field(
    tx: &Tx<'_>,
    sql: &str,
    params: impl rusqlite::Params,
    now_ms: i64,
) -> Result<bool, StorageError> {
    let board_id: Option<String> = tx
        .prepare_cached(sql)?
        .query_row(params, |row| row.get(0))
        .optional()?;
    let Some(board_id) = board_id else {
        return Ok(false);
    };
    touch_board(tx, &board_id, now_ms)?;
    Ok(true)
}

fn touch_board(tx: &Tx<'_>, board_id: &str, now_ms: i64) -> Result<(), StorageError> {
    tx.prepare_cached("UPDATE agent_boards SET updated_at_ms = ?2 WHERE id = ?1")?
        .execute(params![board_id, now_ms])?;
    Ok(())
}

/// A pending node with a failed, cancelled or blocked upstream becomes blocked; a blocked node
/// without one goes back to pending.
fn recompute_blocked(tx: &Tx<'_>, board_id: &str) -> Result<(), StorageError> {
    let mut status: HashMap<String, BoardTaskStatus> = HashMap::new();
    let mut statement =
        tx.prepare_cached("SELECT id, status FROM agent_board_tasks WHERE board_id = ?1")?;
    for row in statement.query_map(params![board_id], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })? {
        let (id, text) = row?;
        status.insert(id, parse_enum("agent_board_tasks.status", &text)?);
    }
    let mut upstream: HashMap<String, Vec<String>> = HashMap::new();
    let mut statement = tx.prepare_cached(
        "SELECT d.task_id, d.depends_on FROM agent_board_task_deps d
         JOIN agent_board_tasks t ON t.id = d.task_id WHERE t.board_id = ?1",
    )?;
    for row in statement.query_map(params![board_id], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })? {
        let (task, dep) = row?;
        upstream.entry(task).or_default().push(dep);
    }

    let initial = status.clone();
    let ids: Vec<String> = status.keys().cloned().collect();
    // One pass per node is enough for the marks to settle along any dependency chain.
    for _ in 0..=ids.len() {
        let mut changed = false;
        for task in &ids {
            let Some(&current) = status.get(task) else {
                continue;
            };
            let blocked = upstream.get(task).is_some_and(|deps| {
                deps.iter()
                    .any(|dep| status.get(dep).is_some_and(|s| s.blocks_downstream()))
            });
            let next = match current {
                BoardTaskStatus::Pending if blocked => BoardTaskStatus::Blocked,
                BoardTaskStatus::Blocked if !blocked => BoardTaskStatus::Pending,
                other => other,
            };
            if next != current {
                status.insert(task.clone(), next);
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    let mut update = tx.prepare_cached("UPDATE agent_board_tasks SET status = ?2 WHERE id = ?1")?;
    for (id, next) in &status {
        if initial.get(id) != Some(next) {
            update.execute(params![id, enum_text(next)?])?;
        }
    }
    Ok(())
}
