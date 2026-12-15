//! What a resume after a restart reads (D-407..D-410): the steers a run had not taken yet
//! (`agent_steers`), the human gates it waited on (`agent_pending_gates`) and the mark that a
//! tool call started (`agent_tool_calls.started_ms` with its replay class).

#[cfg(test)]
mod tests;

use rusqlite::{Connection, OptionalExtension, params};

use spanbay_base::id::uuid_v4;
use spanbay_base::time::now_ms;
use spanbay_model::agent::QueuedContent;
use spanbay_model::agent::resume::{PendingGate, PendingGateKind, PendingGateStatus, ReplayClass};

use super::invalid;
use crate::{StorageError, Tx};

/// A steer of a run, as stored.
#[derive(Debug, Clone, PartialEq)]
pub struct StoredSteer {
    pub id: String,
    pub content: QueuedContent,
}

/// Stores a steer the user sent into run `run_id` of chat `session_id`, after its earlier ones;
/// returns its id.
pub fn push_steer(
    tx: &Tx<'_>,
    run_id: &str,
    session_id: &str,
    content: &QueuedContent,
) -> Result<String, StorageError> {
    let id = format!("as_{}", uuid_v4());
    tx.prepare_cached(
        "INSERT INTO agent_steers (id, run_id, session_id, ord, content_json, created_ms)
         VALUES (?1, ?2, ?3,
                 (SELECT COALESCE(MAX(ord), -1) + 1 FROM agent_steers WHERE run_id = ?2),
                 ?4, ?5)",
    )?
    .execute(params![
        id,
        run_id,
        session_id,
        serde_json::to_string(content)?,
        now_ms()
    ])?;
    Ok(id)
}

/// Removes steer `id` (the run took it, or it was refused); returns whether it existed.
pub fn delete_steer(tx: &Tx<'_>, id: &str) -> Result<bool, StorageError> {
    Ok(tx
        .prepare_cached("DELETE FROM agent_steers WHERE id = ?1")?
        .execute(params![id])?
        > 0)
}

/// The steers run `run_id` has not taken, oldest first.
pub fn list_steers(
    connection: &Connection,
    run_id: &str,
) -> Result<Vec<StoredSteer>, StorageError> {
    let mut statement = connection.prepare_cached(
        "SELECT id, content_json FROM agent_steers WHERE run_id = ?1 ORDER BY ord, id",
    )?;
    let rows = statement.query_map(params![run_id], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })?;
    let mut steers = Vec::new();
    for row in rows {
        let (id, json) = row?;
        steers.push(StoredSteer {
            id,
            content: serde_json::from_str(&json)?,
        });
    }
    Ok(steers)
}

/// Hands the steers of run `from` to run `to` (a resume takes them up); returns how many.
pub fn move_steers(tx: &Tx<'_>, from: &str, to: &str) -> Result<usize, StorageError> {
    Ok(tx
        .prepare_cached("UPDATE agent_steers SET run_id = ?2 WHERE run_id = ?1")?
        .execute(params![from, to])?)
}

/// Puts the steers run `run_id` did not take at the front of its chat's queue, in the order they
/// were sent, and removes them; returns how many. Never refused for a full queue: nothing the user
/// wrote is lost.
pub fn release_steers(tx: &Tx<'_>, run_id: &str) -> Result<usize, StorageError> {
    let steers = list_steers(tx, run_id)?;
    let Some(session_id) = tx
        .prepare_cached("SELECT session_id FROM agent_steers WHERE run_id = ?1 LIMIT 1")?
        .query_row(params![run_id], |row| row.get::<_, String>(0))
        .optional()?
    else {
        return Ok(0);
    };
    for steer in steers.iter().rev() {
        super::queue::requeue_front(tx, &session_id, &steer.content)?;
    }
    tx.prepare_cached("DELETE FROM agent_steers WHERE run_id = ?1")?
        .execute(params![run_id])?;
    Ok(steers.len())
}

/// Drops the steers of run `run_id` (a child run's, which no queue takes).
pub fn drop_steers(tx: &Tx<'_>, run_id: &str) -> Result<usize, StorageError> {
    Ok(tx
        .prepare_cached("DELETE FROM agent_steers WHERE run_id = ?1")?
        .execute(params![run_id])?)
}

/// Removes the half-streamed answers (`partial`) of run `run_id` that come after its chat's last
/// complete message: an interrupted answer a resume asks the model for again. Returns how many.
pub fn drop_trailing_partials(
    tx: &Tx<'_>,
    session_id: &str,
    run_id: &str,
) -> Result<usize, StorageError> {
    Ok(tx
        .prepare_cached(
            "DELETE FROM agent_messages
             WHERE session_id = ?1 AND run_id = ?2 AND partial = 1
               AND seq > (SELECT COALESCE(MAX(seq), -1) FROM agent_messages
                          WHERE session_id = ?1 AND partial = 0)",
        )?
        .execute(params![session_id, run_id])?)
}

/// Marks tool call `call_id` of chat `session_id` as started (`output-pending`) with the replay
/// class it ran under, before the tool runs. Returns whether its audit row exists.
pub fn mark_tool_call_started(
    tx: &Tx<'_>,
    session_id: &str,
    call_id: &str,
    replay: ReplayClass,
    started_ms: i64,
) -> Result<bool, StorageError> {
    Ok(tx
        .prepare_cached(
            "UPDATE agent_tool_calls
             SET state = 'output-pending', started_ms = ?3, replay_class = ?4
             WHERE session_id = ?1 AND call_id = ?2",
        )?
        .execute(params![session_id, call_id, started_ms, replay.as_str()])?
        > 0)
}

/// How a call stood when its run was interrupted: started (with the class it ran under) or not.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CallStart {
    pub started: bool,
    pub replay: Option<ReplayClass>,
}

/// Whether each of `call_ids` of chat `session_id` started, by call id; a call without an audit
/// row never started.
pub fn call_starts(
    connection: &Connection,
    session_id: &str,
    call_ids: &[&str],
) -> Result<Vec<(String, CallStart)>, StorageError> {
    let mut statement = connection.prepare_cached(
        "SELECT call_id, started_ms, replay_class, state FROM agent_tool_calls
         WHERE session_id = ?1 AND call_id IN (SELECT value FROM json_each(?2))",
    )?;
    let rows = statement.query_map(
        params![session_id, serde_json::to_string(call_ids)?],
        |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, Option<i64>>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, String>(3)?,
            ))
        },
    )?;
    let mut starts = Vec::new();
    for row in rows {
        let (call_id, started_ms, replay, state) = row?;
        let replay = replay
            .map(|text| ReplayClass::parse(&text).ok_or_else(|| invalid("replay_class", text)))
            .transpose()?;
        starts.push((
            call_id,
            CallStart {
                started: started_ms.is_some() || state == "output-pending",
                replay,
            },
        ));
    }
    Ok(starts)
}

const GATE_COLUMNS: &str = "run_id, gate_id, session_id, call_id, kind, payload_json, \
    card_digest, status, answer_json, opened_ms, answered_ms";

fn gate_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<RawGate> {
    Ok(RawGate {
        run_id: row.get(0)?,
        gate_id: row.get(1)?,
        session_id: row.get(2)?,
        call_id: row.get(3)?,
        kind: row.get(4)?,
        payload_json: row.get(5)?,
        card_digest: row.get(6)?,
        status: row.get(7)?,
        answer_json: row.get(8)?,
        opened_ms: row.get(9)?,
        answered_ms: row.get(10)?,
    })
}

struct RawGate {
    run_id: String,
    gate_id: String,
    session_id: String,
    call_id: Option<String>,
    kind: String,
    payload_json: String,
    card_digest: String,
    status: String,
    answer_json: Option<String>,
    opened_ms: i64,
    answered_ms: Option<i64>,
}

impl RawGate {
    fn into_domain(self) -> Result<PendingGate, StorageError> {
        Ok(PendingGate {
            kind: PendingGateKind::parse(&self.kind).ok_or_else(|| invalid("kind", self.kind))?,
            status: PendingGateStatus::parse(&self.status)
                .ok_or_else(|| invalid("status", self.status))?,
            payload: serde_json::from_str(&self.payload_json)?,
            answer: self
                .answer_json
                .map(|json| serde_json::from_str(&json))
                .transpose()?,
            run_id: self.run_id,
            gate_id: self.gate_id,
            session_id: self.session_id,
            call_id: self.call_id,
            card_digest: self.card_digest,
            opened_ms: self.opened_ms,
            answered_ms: self.answered_ms,
        })
    }
}

/// Stores `gate` as open. A gate of the same run and id is opened again (a call asked anew).
/// For a `board_node` gate, any older root's live gate for the same node is removed in the same
/// transaction so resuming a board never leaves duplicate checkpoint rows.
pub fn open_pending_gate(tx: &Tx<'_>, gate: &PendingGate) -> Result<(), StorageError> {
    if gate.kind == PendingGateKind::BoardNode {
        tx.prepare_cached(
            "DELETE FROM agent_pending_gates
             WHERE kind = 'board_node' AND gate_id = ?1 AND run_id <> ?2",
        )?
        .execute(params![gate.gate_id, gate.run_id])?;
    }
    tx.prepare_cached(
        "INSERT INTO agent_pending_gates (run_id, gate_id, session_id, call_id, kind,
             payload_json, card_digest, status, answer_json, opened_ms, answered_ms)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'open', NULL, ?8, NULL)
         ON CONFLICT(run_id, gate_id) DO UPDATE SET
             payload_json = excluded.payload_json, card_digest = excluded.card_digest,
             status = 'open', answer_json = NULL, opened_ms = excluded.opened_ms,
             answered_ms = NULL",
    )?
    .execute(params![
        gate.run_id,
        gate.gate_id,
        gate.session_id,
        gate.call_id,
        gate.kind.as_str(),
        serde_json::to_string(&gate.payload)?,
        gate.card_digest,
        gate.opened_ms,
    ])?;
    Ok(())
}

/// Records `answer` on gate `gate_id` of run `run_id` when it is open and of `kind`; `false`
/// otherwise (answered already, closed, unknown or another kind): an answer only ever reaches the
/// gate it was given for.
pub fn answer_pending_gate(
    tx: &Tx<'_>,
    run_id: &str,
    gate_id: &str,
    kind: PendingGateKind,
    answer: &serde_json::Value,
) -> Result<bool, StorageError> {
    Ok(tx
        .prepare_cached(
            "UPDATE agent_pending_gates
             SET status = 'answered', answer_json = ?4, answered_ms = ?5
             WHERE run_id = ?1 AND gate_id = ?2 AND kind = ?3 AND status = 'open'",
        )?
        .execute(params![
            run_id,
            gate_id,
            kind.as_str(),
            serde_json::to_string(answer)?,
            now_ms()
        ])?
        > 0)
}

/// Removes live gate `gate_id` of run `run_id`; returns whether it existed.
pub fn close_pending_gate(tx: &Tx<'_>, run_id: &str, gate_id: &str) -> Result<bool, StorageError> {
    Ok(tx
        .prepare_cached("DELETE FROM agent_pending_gates WHERE run_id = ?1 AND gate_id = ?2")?
        .execute(params![run_id, gate_id])?
        > 0)
}

/// Removes every live gate of run `run_id`; returns how many.
pub fn close_run_gates(tx: &Tx<'_>, run_id: &str) -> Result<usize, StorageError> {
    Ok(tx
        .prepare_cached("DELETE FROM agent_pending_gates WHERE run_id = ?1")?
        .execute(params![run_id])?)
}

/// Atomically reads every live (`open` and `answered`) gate of run `run_id`, oldest first, and
/// removes them in the same transaction so a resume claim never loses a concurrent answer.
pub fn take_run_gates(tx: &Tx<'_>, run_id: &str) -> Result<Vec<PendingGate>, StorageError> {
    let gates = run_gates(tx, run_id)?;
    if !gates.is_empty() {
        close_run_gates(tx, run_id)?;
    }
    Ok(gates)
}

/// Removes every live gate of chat `session_id` and of the chats under it whose run is no longer
/// active (the user wrote, edited or retried in the chat instead); returns how many.
pub fn supersede_session_gates(tx: &Tx<'_>, session_id: &str) -> Result<usize, StorageError> {
    Ok(tx
        .prepare_cached(&format!(
            "DELETE FROM agent_pending_gates
             WHERE session_id IN (SELECT id FROM agent_sessions
                                  WHERE id = ?1 OR parent_session_id = ?1)
               AND run_id NOT IN (SELECT id FROM agent_runs
                                  WHERE status IN {})",
            super::runs::ACTIVE_RUN_STATUSES
        ))?
        .execute(params![session_id])?)
}

/// Gate `gate_id` of run `run_id`.
pub fn get_pending_gate(
    connection: &Connection,
    run_id: &str,
    gate_id: &str,
) -> Result<Option<PendingGate>, StorageError> {
    connection
        .prepare_cached(&format!(
            "SELECT {GATE_COLUMNS} FROM agent_pending_gates WHERE run_id = ?1 AND gate_id = ?2"
        ))?
        .query_row(params![run_id, gate_id], gate_from_row)
        .optional()?
        .map(RawGate::into_domain)
        .transpose()
}

/// The gates of run `run_id`, oldest first.
pub fn run_gates(connection: &Connection, run_id: &str) -> Result<Vec<PendingGate>, StorageError> {
    let mut statement = connection.prepare_cached(&format!(
        "SELECT {GATE_COLUMNS} FROM agent_pending_gates WHERE run_id = ?1
         ORDER BY opened_ms, gate_id"
    ))?;
    let rows = statement.query_map(params![run_id], gate_from_row)?;
    rows.map(|row| row?.into_domain()).collect()
}

/// The open gates whose run is no longer active (they outlived a restart), oldest first; only
/// non-deleted chats, and only chat `session_id` and the chats under it when given.
pub fn restored_gates(
    connection: &Connection,
    session_id: Option<&str>,
) -> Result<Vec<PendingGate>, StorageError> {
    let mut statement = connection.prepare_cached(&format!(
        "SELECT {GATE_COLUMNS} FROM agent_pending_gates
         WHERE status = 'open'
           AND run_id NOT IN (SELECT id FROM agent_runs WHERE status IN {})
           AND session_id IN (SELECT id FROM agent_sessions
                              WHERE deleted_at_ms IS NULL
                                AND (?1 IS NULL OR id = ?1 OR parent_session_id = ?1))
           AND (kind <> 'board_node'
                OR gate_id IN (SELECT id FROM agent_board_tasks
                               WHERE status IN ('pending', 'running', 'paused')))
         ORDER BY opened_ms, gate_id",
        super::runs::ACTIVE_RUN_STATUSES
    ))?;
    let rows = statement.query_map(params![session_id], gate_from_row)?;
    rows.map(|row| row?.into_domain()).collect()
}
