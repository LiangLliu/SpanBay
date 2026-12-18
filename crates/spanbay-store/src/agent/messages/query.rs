//! Message row mapping and read queries (single, session list, paged windows and
//! compaction-aware model history).

use std::collections::HashMap;

use rusqlite::{Connection, OptionalExtension, Params, params};

use spanbay_model::agent::{AgentMessage, AgentMessageWindow, AgentRole};

use crate::StorageError;
use crate::agent::invalid;

/// Column list of [`RawMessage`]; every query aliases `agent_messages` as `m`.
macro_rules! message_columns {
    () => {
        "m.id, m.session_id, m.seq, m.role, m.parts_json, \
         m.usage_json, m.model, m.error, m.created_at_ms, m.run_id, m.cost_micro_usd, \
         m.partial, m.meta_json, m.cost_currency"
    };
}

/// `(seq, id)` of every message of a chat, oldest first.
type SeqIds = Vec<(i64, String)>;

/// A message row as SQLite returns it, before its JSON columns are parsed.
struct RawMessage {
    id: String,
    session_id: String,
    seq: i64,
    role: String,
    parts_json: String,
    usage_json: Option<String>,
    model: Option<String>,
    error: Option<String>,
    created_at_ms: i64,
    run_id: Option<String>,
    cost_micro_usd: i64,
    partial: bool,
    meta_json: String,
    cost_currency: Option<String>,
}

fn message_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<RawMessage> {
    Ok(RawMessage {
        id: row.get(0)?,
        session_id: row.get(1)?,
        seq: row.get(2)?,
        role: row.get(3)?,
        parts_json: row.get(4)?,
        usage_json: row.get(5)?,
        model: row.get(6)?,
        error: row.get(7)?,
        created_at_ms: row.get(8)?,
        run_id: row.get(9)?,
        cost_micro_usd: row.get(10)?,
        partial: row.get(11)?,
        meta_json: row.get(12)?,
        cost_currency: row.get(13)?,
    })
}

impl RawMessage {
    fn into_domain(self) -> Result<AgentMessage, StorageError> {
        let role = AgentRole::parse(&self.role).ok_or_else(|| invalid("role", self.role))?;
        Ok(AgentMessage {
            role,
            id: self.id,
            session_id: self.session_id,
            seq: self.seq,
            parts: serde_json::from_str(&self.parts_json)?,
            usage: self
                .usage_json
                .map(|json| serde_json::from_str(&json))
                .transpose()?,
            model: self.model,
            error: self.error,
            run_id: self.run_id,
            partial: self.partial,
            cost_micro_usd: self.cost_micro_usd,
            cost_currency: self.cost_currency,
            meta: serde_json::from_str(&self.meta_json)?,
            attachments: Vec::new(),
            created_at_ms: self.created_at_ms,
        })
    }
}

/// Runs a message query (`sql` selects [`MESSAGE_COLUMNS`]).
fn query_messages(
    connection: &Connection,
    sql: &str,
    params: impl Params,
) -> Result<Vec<AgentMessage>, StorageError> {
    let mut statement = connection.prepare_cached(sql)?;
    let rows = statement.query_map(params, message_from_row)?;
    rows.map(|row| row?.into_domain()).collect()
}

/// Loads one message, only if it belongs to `session_id`.
pub(in crate::agent) fn load_message(
    connection: &Connection,
    session_id: &str,
    message_id: &str,
) -> Result<Option<AgentMessage>, StorageError> {
    Ok(query_messages(
        connection,
        concat!(
            "SELECT ",
            message_columns!(),
            " FROM agent_messages m WHERE m.id = ?1 AND m.session_id = ?2"
        ),
        params![message_id, session_id],
    )?
    .pop())
}

/// The messages of the session with `from_seq <= seq < to_seq` (no upper bound when `to_seq` is
/// `None`), oldest first.
fn seq_range(
    connection: &Connection,
    session_id: &str,
    from_seq: i64,
    to_seq: Option<i64>,
) -> Result<Vec<AgentMessage>, StorageError> {
    query_messages(
        connection,
        concat!(
            "SELECT ",
            message_columns!(),
            " FROM agent_messages m
             WHERE m.session_id = ?1 AND m.seq >= ?2 AND (?3 IS NULL OR m.seq < ?3)
             ORDER BY m.seq"
        ),
        params![session_id, from_seq, to_seq],
    )
}

/// Loads one message of a session.
pub fn get_agent_message(
    connection: &Connection,
    session_id: &str,
    message_id: &str,
) -> Result<Option<AgentMessage>, StorageError> {
    load_message(connection, session_id, message_id)
}

/// Every message of a session, oldest first.
pub fn list_agent_messages(
    connection: &Connection,
    session_id: &str,
) -> Result<Vec<AgentMessage>, StorageError> {
    query_messages(
        connection,
        concat!(
            "SELECT ",
            message_columns!(),
            " FROM agent_messages m WHERE m.session_id = ?1
             ORDER BY m.seq"
        ),
        params![session_id],
    )
}

/// Loads only the messages belonging to `run_id` plus the single preceding `user` prompt
/// message of `session_id` (avoids deserializing an entire 500-message session for topology).
pub fn list_run_messages_with_prompt(
    connection: &Connection,
    session_id: &str,
    run_id: &str,
    run_started_ms: i64,
) -> Result<Vec<AgentMessage>, StorageError> {
    let mut msgs = query_messages(
        connection,
        concat!(
            "SELECT ",
            message_columns!(),
            " FROM agent_messages m
             WHERE m.run_id = ?1
             ORDER BY m.seq"
        ),
        params![run_id],
    )?;
    let first_asst_seq = msgs
        .iter()
        .find(|m| m.role == AgentRole::Assistant)
        .map(|m| m.seq);
    let prompt = if let Some(seq) = first_asst_seq {
        query_messages(
            connection,
            concat!(
                "SELECT ",
                message_columns!(),
                " FROM agent_messages m
                 WHERE m.session_id = ?1 AND m.role = 'user' AND m.seq < ?2
                 ORDER BY m.seq DESC LIMIT 1"
            ),
            params![session_id, seq],
        )?
        .pop()
    } else {
        None
    }
    .or_else(|| {
        query_messages(
            connection,
            concat!(
                "SELECT ",
                message_columns!(),
                " FROM agent_messages m
                 WHERE m.session_id = ?1 AND m.role = 'user' AND m.created_at_ms <= ?2
                 ORDER BY m.seq DESC LIMIT 1"
            ),
            params![session_id, run_started_ms.saturating_add(5_000)],
        )
        .ok()
        .and_then(|mut v| v.pop())
    });
    if let Some(prompt) = prompt
        && !msgs.iter().any(|m| m.id == prompt.id)
    {
        msgs.insert(0, prompt);
    }
    Ok(msgs)
}

/// Batch-loads messages for all `run_ids` (grouped by `run_id`, ascending `seq`).
pub fn list_runs_messages(
    connection: &Connection,
    run_ids: &[String],
) -> Result<HashMap<String, Vec<AgentMessage>>, StorageError> {
    if run_ids.is_empty() {
        return Ok(HashMap::new());
    }
    let rows = query_messages(
        connection,
        concat!(
            "SELECT ",
            message_columns!(),
            " FROM agent_messages m
             WHERE m.run_id IN (SELECT value FROM json_each(?1))
             ORDER BY m.run_id, m.seq"
        ),
        params![serde_json::to_string(run_ids)?],
    )?;
    let mut map: HashMap<String, Vec<AgentMessage>> = HashMap::new();
    for msg in rows {
        if let Some(rid) = msg.run_id.clone() {
            map.entry(rid).or_default().push(msg);
        }
    }
    Ok(map)
}

/// Batch-loads only `role = 'user'` messages for `session_ids` (for run history prompt
/// previews, skipping all assistant/tool message payloads).
pub fn list_sessions_user_messages(
    connection: &Connection,
    session_ids: &[String],
) -> Result<HashMap<String, Vec<AgentMessage>>, StorageError> {
    if session_ids.is_empty() {
        return Ok(HashMap::new());
    }
    let rows = query_messages(
        connection,
        concat!(
            "SELECT ",
            message_columns!(),
            " FROM agent_messages m
             WHERE m.session_id IN (SELECT value FROM json_each(?1))
               AND m.role = 'user'
             ORDER BY m.session_id, m.seq"
        ),
        params![serde_json::to_string(session_ids)?],
    )?;
    let mut map: HashMap<String, Vec<AgentMessage>> = HashMap::new();
    for msg in rows {
        map.entry(msg.session_id.clone()).or_default().push(msg);
    }
    Ok(map)
}

/// One page of the session's messages in ascending order: the newest `limit_turns` turns (a turn
/// opens with a boundary user message and runs to the next one) among the messages whose
/// `seq` is below `before_seq` (all of them when `None`), and whether older turns remain.
/// Messages before the first boundary (a leading summary) belong to the first turn. A page
/// ends where the previous page began: pass the first returned `seq` as `before_seq`.
pub fn list_messages_page(
    connection: &Connection,
    session_id: &str,
    before_seq: Option<i64>,
    limit_turns: u32,
) -> Result<(Vec<AgentMessage>, bool), StorageError> {
    let mut statement = connection.prepare_cached(concat!(
        "SELECT m.seq, ",
        boundary_sql!(),
        " FROM agent_messages m
         WHERE m.session_id = ?1 AND (?2 IS NULL OR m.seq < ?2)
         ORDER BY m.seq"
    ))?;
    let entries = statement
        .query_map(params![session_id, before_seq], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, bool>(1)?))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let boundaries: Vec<i64> = entries
        .iter()
        .filter(|(_, boundary)| *boundary)
        .map(|(seq, _)| *seq)
        .collect();
    let keep = limit_turns.max(1) as usize;
    let (from_seq, has_more) = if boundaries.len() > keep {
        (boundaries[boundaries.len() - keep], true)
    } else {
        (i64::MIN, false)
    };
    let messages = seq_range(connection, session_id, from_seq, before_seq)?;
    Ok((messages, has_more))
}

/// The seq of the first message of every turn of the session, oldest first (a leading summary
/// belongs to the first turn, so the first entry is the first message), with the seq of every
/// message.
fn turn_starts(
    connection: &Connection,
    session_id: &str,
) -> Result<(Vec<i64>, SeqIds), StorageError> {
    let mut statement = connection.prepare_cached(concat!(
        "SELECT m.seq, ",
        boundary_sql!(),
        ", m.id
         FROM agent_messages m WHERE m.session_id = ?1
         ORDER BY m.seq"
    ))?;
    let rows = statement
        .query_map(params![session_id], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, bool>(1)?,
                row.get::<_, String>(2)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let mut starts: Vec<i64> = Vec::new();
    for (index, (seq, boundary, _)) in rows.iter().enumerate() {
        if *boundary || index == 0 {
            starts.push(*seq);
        }
    }
    let ids = rows.into_iter().map(|(seq, _, id)| (seq, id)).collect();
    Ok((starts, ids))
}

/// The messages of the session whose turn index is in `first..end`.
fn window(
    connection: &Connection,
    session_id: &str,
    starts: &[i64],
    first: usize,
    end: usize,
) -> Result<AgentMessageWindow, StorageError> {
    let from_seq = starts.get(first).copied().unwrap_or(i64::MAX);
    let to_seq = starts.get(end).copied();
    let messages = seq_range(connection, session_id, from_seq, to_seq)?;
    Ok(AgentMessageWindow {
        messages,
        has_before: first > 0,
        has_after: end < starts.len(),
    })
}

/// The page of the session around the turn that holds `message_id`: `limit_turns` whole turns,
/// the turn of the message in the middle (as far as the session allows). One call opens a
/// search hit however far back it is. `None` when the message is not a message of the session.
pub fn list_messages_around(
    connection: &Connection,
    session_id: &str,
    message_id: &str,
    limit_turns: u32,
) -> Result<Option<AgentMessageWindow>, StorageError> {
    let (starts, ids) = turn_starts(connection, session_id)?;
    let Some(seq) = ids
        .iter()
        .find(|(_, id)| id == message_id)
        .map(|(seq, _)| *seq)
    else {
        return Ok(None);
    };
    let limit = limit_turns.max(1) as usize;
    let turn = starts
        .partition_point(|start| *start <= seq)
        .saturating_sub(1);
    let end = (turn.saturating_sub(limit / 2) + limit).min(starts.len());
    let first = end.saturating_sub(limit);
    window(connection, session_id, &starts, first, end).map(Some)
}

/// The next `limit_turns` turns of the session after the message with `after_seq` (the
/// last `seq` the caller holds): scrolling forward from a page opened around a turn.
pub fn list_messages_after(
    connection: &Connection,
    session_id: &str,
    after_seq: i64,
    limit_turns: u32,
) -> Result<AgentMessageWindow, StorageError> {
    let (starts, _) = turn_starts(connection, session_id)?;
    let first = starts.partition_point(|start| *start <= after_seq);
    let end = (first + limit_turns.max(1) as usize).min(starts.len());
    window(connection, session_id, &starts, first, end)
}

/// The messages the model sees: the latest compaction summary of the session followed by every
/// message after the range it covers (a summary that records none covers everything before
/// itself); every message when the session holds no summary. Replaced rows and
/// older summaries are left out.
pub fn list_model_history(
    connection: &Connection,
    session_id: &str,
) -> Result<Vec<AgentMessage>, StorageError> {
    let summary = connection
        .prepare_cached(concat!(
            "SELECT m.compacted_through_seq, ",
            message_columns!(),
            " FROM agent_messages m
             WHERE m.session_id = ?1 AND m.role = 'summary'
             ORDER BY m.seq DESC
             LIMIT 1"
        ))?
        .query_row(params![session_id], |row| {
            Ok((
                row.get::<_, Option<i64>>(0)?,
                RawMessage {
                    id: row.get(1)?,
                    session_id: row.get(2)?,
                    seq: row.get(3)?,
                    role: row.get(4)?,
                    parts_json: row.get(5)?,
                    usage_json: row.get(6)?,
                    model: row.get(7)?,
                    error: row.get(8)?,
                    created_at_ms: row.get(9)?,
                    run_id: row.get(10)?,
                    cost_micro_usd: row.get(11)?,
                    partial: row.get(12)?,
                    meta_json: row.get(13)?,
                    cost_currency: row.get(14)?,
                },
            ))
        })
        .optional()?;
    let Some((compacted_through_seq, raw_summary)) = summary else {
        return list_agent_messages(connection, session_id);
    };
    let summary = raw_summary.into_domain()?;
    let covered = compacted_through_seq.unwrap_or(summary.seq);
    let tail = query_messages(
        connection,
        concat!(
            "SELECT ",
            message_columns!(),
            " FROM agent_messages m
             WHERE m.session_id = ?1 AND m.seq > ?2 AND m.role <> 'summary'
             ORDER BY m.seq ASC"
        ),
        params![session_id, covered],
    )?;
    let mut history = Vec::with_capacity(1 + tail.len());
    history.push(summary);
    history.extend(tail);
    Ok(history)
}
