//! Queries for the run board, the attention feed, pending file changes and per-currency costs.
//!
//! Run summaries live in `runs.rs`; this module holds the views derived from them and the run
//! columns a summary does not carry ([`RunExtras`]).

use std::collections::HashMap;

use rusqlite::params;

use spanbay_model::agent::{AgentTodoItem, AgentTodoStatus, CurrencyCost};
use spanbay_model::hub::HubPart;

use super::super::{StorageError, WorkspaceStore};
use super::runs::ACTIVE_RUN_STATUSES;
use crate::sqlite::{to_i64, to_u32, to_u64};

/// What the run lifecycle keeps about a run besides its summary row.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RunExtras {
    /// When the user opened the finished run; `None` while unseen (and while it is active).
    pub seen_at_ms: Option<i64>,
    /// A tool approval of the run timed out.
    pub approval_timed_out: bool,
    /// Currency of the run's cost (`USD`, `CNY`); `None` while no priced call was made.
    pub cost_currency: Option<String>,
    /// Elapsed run time without machine sleep, in milliseconds.
    pub awake_ms: u64,
}

/// The runs a board shows, in the order of its lanes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BoardRunIds {
    /// Queued and running runs, newest first.
    pub running: Vec<String>,
    /// Runs waiting for the user (approval or cost pause), oldest first.
    pub waiting: Vec<String>,
    /// Runs that ended in any status and that the user has not opened, newest first.
    pub unseen: Vec<String>,
    /// The most recent opened runs that ended after `since_ms`, newest first.
    pub done: Vec<String>,
}

/// An ended top-level run nobody has opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnseenRun {
    pub run_id: String,
    pub session_id: String,
}

/// Pending file changes of one run and its sub-agents.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PendingChanges {
    /// Distinct files.
    pub files: u32,
    pub added: u32,
    pub removed: u32,
}

/// Lifecycle breakdown of sub-agent runs spawned by one parent run.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SubagentStatusCounts {
    pub total: u32,
    pub active: u32,
    pub waiting: u32,
    pub completed: u32,
    pub failed: u32,
    pub cancelled: u32,
}

/// Lightweight session metadata needed to render a run board card or history item.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SessionBoardMeta {
    pub title: String,
    pub workspace_dir: Option<String>,
    pub plan_done: u32,
    pub plan_total: u32,
    pub has_task_graph: bool,
}

/// First non-empty line of the text parts in `parts_json`, cut to `max_chars`.
fn first_line_of(parts_json: &str, max_chars: usize) -> Option<String> {
    let parts: Vec<HubPart> = serde_json::from_str(parts_json).ok()?;
    parts.iter().find_map(|part| match part {
        HubPart::Text { text, .. } => text
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .map(|line| line.chars().take(max_chars).collect()),
        _ => None,
    })
}

impl WorkspaceStore {
    /// The extra columns of `run_ids`; unknown ids are absent.
    pub fn agent_run_extras(
        &self,
        run_ids: &[String],
    ) -> Result<HashMap<String, RunExtras>, StorageError> {
        if run_ids.is_empty() {
            return Ok(HashMap::new());
        }
        let mut statement = self.connection.prepare_cached(
            "SELECT id, seen_at_ms, approval_timed_out, cost_currency, awake_ms
             FROM agent_runs WHERE id IN (SELECT value FROM json_each(?1))",
        )?;
        let rows = statement.query_map(params![serde_json::to_string(run_ids)?], |row| {
            Ok((
                row.get::<_, String>(0)?,
                RunExtras {
                    seen_at_ms: row.get(1)?,
                    approval_timed_out: row.get(2)?,
                    cost_currency: row.get(3)?,
                    awake_ms: to_u64(row.get(4)?),
                },
            ))
        })?;
        rows.collect::<Result<_, _>>().map_err(Into::into)
    }

    /// Writes the currency, the awake time and the timed-out flag of a run (progress or end).
    pub fn set_agent_run_extras(
        &self,
        run_id: &str,
        cost_currency: Option<&str>,
        awake_ms: u64,
        approval_timed_out: bool,
    ) -> Result<(), StorageError> {
        self.connection
            .prepare_cached(
                "UPDATE agent_runs
                 SET cost_currency = COALESCE(?2, cost_currency), awake_ms = ?3,
                     approval_timed_out = approval_timed_out OR ?4
                 WHERE id = ?1",
            )?
            .execute(params![
                run_id,
                cost_currency,
                to_i64(awake_ms),
                approval_timed_out
            ])?;
        Ok(())
    }

    /// Marks the ended, unseen runs of `session_id` (its sub-agents' included) as seen at
    /// `now_ms`; returns how many changed.
    pub fn mark_agent_runs_seen(
        &self,
        session_id: &str,
        now_ms: i64,
    ) -> Result<usize, StorageError> {
        Ok(self
            .connection
            .prepare_cached(&format!(
                "UPDATE agent_runs SET seen_at_ms = ?2
                 WHERE seen_at_ms IS NULL
                   AND status NOT IN {ACTIVE_RUN_STATUSES}
                   AND (session_id = ?1
                        OR session_id IN (SELECT id FROM agent_sessions
                                          WHERE parent_session_id = ?1))"
            ))?
            .execute(params![session_id, now_ms])?)
    }

    /// Marks one ended run as seen; returns whether it changed.
    pub fn mark_agent_run_seen(&self, run_id: &str, now_ms: i64) -> Result<bool, StorageError> {
        Ok(self
            .connection
            .prepare_cached(&format!(
                "UPDATE agent_runs SET seen_at_ms = ?2
                 WHERE id = ?1 AND seen_at_ms IS NULL
                   AND status NOT IN {ACTIVE_RUN_STATUSES}"
            ))?
            .execute(params![run_id, now_ms])?
            > 0)
    }

    /// The ended top-level runs (a sub-agent's end is never news) the user has not opened.
    pub fn list_unseen_agent_runs(&self) -> Result<Vec<UnseenRun>, StorageError> {
        let mut statement = self.connection.prepare_cached(&format!(
            "SELECT id, session_id FROM agent_runs
             WHERE seen_at_ms IS NULL AND kind = 'main'
               AND status NOT IN {ACTIVE_RUN_STATUSES}
             ORDER BY started_at_ms"
        ))?;
        let rows = statement.query_map([], |row| {
            Ok(UnseenRun {
                run_id: row.get(0)?,
                session_id: row.get(1)?,
            })
        })?;
        rows.collect::<Result<_, _>>().map_err(Into::into)
    }

    /// The runs of the board: top-level runs only (sub-agents are reached through their parent).
    /// `done_limit` opened runs that ended at or after `since_ms` make the Done lane.
    pub fn list_board_run_ids(
        &self,
        since_ms: i64,
        done_limit: u32,
    ) -> Result<BoardRunIds, StorageError> {
        let ids = |sql: &str, bind: &[&dyn rusqlite::ToSql]| -> Result<Vec<String>, StorageError> {
            let mut statement = self.connection.prepare_cached(sql)?;
            let rows = statement.query_map(bind, |row| row.get::<_, String>(0))?;
            rows.collect::<Result<_, _>>().map_err(Into::into)
        };
        Ok(BoardRunIds {
            running: ids(
                "SELECT id FROM agent_runs
                 WHERE kind = 'main' AND status IN ('queued', 'running')
                 ORDER BY started_at_ms DESC, id",
                &[],
            )?,
            waiting: ids(
                "SELECT id FROM agent_runs
                 WHERE kind = 'main' AND status = 'waiting_approval'
                 ORDER BY started_at_ms, id",
                &[],
            )?,
            unseen: ids(
                &format!(
                    "SELECT id FROM agent_runs
                     WHERE kind = 'main' AND seen_at_ms IS NULL
                       AND status NOT IN {ACTIVE_RUN_STATUSES}
                     ORDER BY COALESCE(finished_at_ms, started_at_ms) DESC, id"
                ),
                &[],
            )?,
            done: ids(
                &format!(
                    "SELECT id FROM agent_runs
                     WHERE kind = 'main' AND seen_at_ms IS NOT NULL
                       AND status NOT IN {ACTIVE_RUN_STATUSES}
                       AND COALESCE(finished_at_ms, started_at_ms) >= ?1
                     ORDER BY COALESCE(finished_at_ms, started_at_ms) DESC, id
                     LIMIT ?2"
                ),
                &[&since_ms, &done_limit],
            )?,
        })
    }

    /// How many sub-agent runs each of `run_ids` started.
    #[cfg(test)]
    pub fn agent_subagent_counts(
        &self,
        run_ids: &[String],
    ) -> Result<HashMap<String, u32>, StorageError> {
        let mut statement = self.connection.prepare_cached(
            "SELECT parent_run_id, COUNT(*) FROM agent_runs
             WHERE parent_run_id IN (SELECT value FROM json_each(?1)) GROUP BY parent_run_id",
        )?;
        let rows = statement.query_map(params![serde_json::to_string(run_ids)?], |row| {
            Ok((row.get::<_, String>(0)?, to_u32(row.get(1)?)))
        })?;
        rows.collect::<Result<_, _>>().map_err(Into::into)
    }

    /// Lifecycle status breakdown of sub-agent runs per parent run id.
    pub fn agent_subagent_status_counts(
        &self,
        run_ids: &[String],
    ) -> Result<HashMap<String, SubagentStatusCounts>, StorageError> {
        if run_ids.is_empty() {
            return Ok(HashMap::new());
        }
        let mut statement = self.connection.prepare_cached(
            "SELECT parent_run_id, status, COUNT(*) FROM agent_runs
             WHERE parent_run_id IN (SELECT value FROM json_each(?1))
             GROUP BY parent_run_id, status",
        )?;
        let rows = statement.query_map(params![serde_json::to_string(run_ids)?], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                to_u32(row.get(2)?),
            ))
        })?;
        let mut map: HashMap<String, SubagentStatusCounts> = HashMap::new();
        for row in rows {
            let (parent_id, status, n) = row?;
            let entry = map.entry(parent_id).or_default();
            entry.total = entry.total.saturating_add(n);
            match status.as_str() {
                "queued" | "running" => entry.active = entry.active.saturating_add(n),
                "waiting_approval" => entry.waiting = entry.waiting.saturating_add(n),
                "completed" => entry.completed = entry.completed.saturating_add(n),
                "failed" | "interrupted" => entry.failed = entry.failed.saturating_add(n),
                "cancelled" => entry.cancelled = entry.cancelled.saturating_add(n),
                _ => {}
            }
        }
        Ok(map)
    }

    /// Batch-loads lightweight title/folder/plan counts for `session_ids`.
    pub fn agent_session_board_meta(
        &self,
        session_ids: &[String],
    ) -> Result<HashMap<String, SessionBoardMeta>, StorageError> {
        if session_ids.is_empty() {
            return Ok(HashMap::new());
        }
        let mut statement = self.connection.prepare_cached(
            "SELECT id, title, workspace_dir, todos_json FROM agent_sessions
             WHERE id IN (SELECT value FROM json_each(?1))",
        )?;
        let rows = statement.query_map(params![serde_json::to_string(session_ids)?], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, String>(3)?,
            ))
        })?;
        let mut map = HashMap::with_capacity(session_ids.len());
        for row in rows {
            let (id, title, workspace_dir, todos_json) = row?;
            let (plan_done, plan_total, has_task_graph) = if todos_json == "[]" {
                (0, 0, false)
            } else if let Ok(todos) = serde_json::from_str::<Vec<AgentTodoItem>>(&todos_json) {
                let mut done: u32 = 0;
                let mut total: u32 = 0;
                let mut graph = false;
                for todo in &todos {
                    graph |= todo.has_graph_metadata();
                    if todo.status != AgentTodoStatus::Cancelled {
                        total = total.saturating_add(1);
                        if todo.status == AgentTodoStatus::Completed {
                            done = done.saturating_add(1);
                        }
                    }
                }
                (done, total, graph)
            } else {
                (0, 0, false)
            };
            map.insert(
                id,
                SessionBoardMeta {
                    title,
                    workspace_dir,
                    plan_done,
                    plan_total,
                    has_task_graph,
                },
            );
        }
        Ok(map)
    }

    /// The pending (or conflicting) file changes of `run_id` and of its sub-agents.
    pub fn agent_pending_changes(&self, run_id: &str) -> Result<PendingChanges, StorageError> {
        let mut statement = self.connection.prepare_cached(
            "SELECT COUNT(DISTINCT path), COALESCE(SUM(added), 0), COALESCE(SUM(removed), 0)
             FROM agent_file_changes
             WHERE status IN ('pending', 'conflict')
               AND (run_id = ?1 OR run_id IN (SELECT id FROM agent_runs WHERE parent_run_id = ?1))",
        )?;
        Ok(statement.query_row(params![run_id], |row| {
            Ok(PendingChanges {
                files: to_u32(row.get(0)?),
                added: to_u32(row.get(1)?),
                removed: to_u32(row.get(2)?),
            })
        })?)
    }

    /// Batched pending/conflict file changes for each top-level run in `run_ids` (including its
    /// sub-agents); runs with no pending changes are omitted.
    pub fn agent_pending_changes_batch(
        &self,
        run_ids: &[String],
    ) -> Result<HashMap<String, PendingChanges>, StorageError> {
        if run_ids.is_empty() {
            return Ok(HashMap::new());
        }
        let mut statement = self.connection.prepare_cached(
            "WITH scope AS (
                 SELECT value AS run_id, value AS top_id FROM json_each(?1)
                 UNION
                 SELECT id AS run_id, parent_run_id AS top_id
                 FROM agent_runs
                 WHERE parent_run_id IN (SELECT value FROM json_each(?1))
             )
             SELECT scope.top_id,
                    COUNT(DISTINCT fc.path),
                    COALESCE(SUM(fc.added), 0),
                    COALESCE(SUM(fc.removed), 0)
             FROM scope
             JOIN agent_file_changes fc ON fc.run_id = scope.run_id
             WHERE fc.status IN ('pending', 'conflict')
             GROUP BY scope.top_id",
        )?;
        let rows = statement.query_map(params![serde_json::to_string(run_ids)?], |row| {
            Ok((
                row.get::<_, String>(0)?,
                PendingChanges {
                    files: to_u32(row.get(1)?),
                    added: to_u32(row.get(2)?),
                    removed: to_u32(row.get(3)?),
                },
            ))
        })?;
        rows.collect::<Result<_, _>>().map_err(Into::into)
    }

    /// The first line of the run's latest assistant answer that has text, cut to `max_chars`.
    pub fn agent_run_last_answer(
        &self,
        run_id: &str,
        max_chars: usize,
    ) -> Result<Option<String>, StorageError> {
        let mut statement = self.connection.prepare_cached(
            "SELECT parts_json FROM agent_messages
             WHERE run_id = ?1 AND role = 'assistant' AND partial = 0
             ORDER BY seq DESC LIMIT 5",
        )?;
        let rows = statement.query_map(params![run_id], |row| row.get::<_, String>(0))?;
        for parts in rows {
            if let Some(line) = first_line_of(&parts?, max_chars) {
                return Ok(Some(line));
            }
        }
        Ok(None)
    }

    /// Batched latest assistant answer preview for each run in `run_ids`. Uses a single cached
    /// prepared statement with reverse-index seek on `idx_agent_messages_run(run_id, seq)` so
    /// long runs read O(1) rows instead of sorting all assistant messages in a window function.
    pub fn agent_run_last_answers(
        &self,
        run_ids: &[String],
        max_chars: usize,
    ) -> Result<HashMap<String, String>, StorageError> {
        if run_ids.is_empty() {
            return Ok(HashMap::new());
        }
        let mut statement = self.connection.prepare_cached(
            "SELECT parts_json FROM agent_messages
             WHERE run_id = ?1 AND role = 'assistant' AND partial = 0
             ORDER BY seq DESC LIMIT 5",
        )?;
        let mut out = HashMap::with_capacity(run_ids.len());
        for run_id in run_ids {
            let rows = statement.query_map(params![run_id], |row| row.get::<_, String>(0))?;
            for parts in rows {
                if let Some(line) = first_line_of(&parts?, max_chars) {
                    out.insert(run_id.clone(), line);
                    break;
                }
            }
        }
        Ok(out)
    }

    /// Cost of the runs started at or after `since_ms`, per currency (a run without a recorded
    /// currency predates the column and was priced in USD).
    pub fn agent_cost_since(&self, since_ms: i64) -> Result<Vec<CurrencyCost>, StorageError> {
        let mut statement = self.connection.prepare_cached(
            "SELECT COALESCE(cost_currency, 'USD'), SUM(cost_micro_usd) FROM agent_runs
             WHERE started_at_ms >= ?1 AND cost_micro_usd > 0
             GROUP BY COALESCE(cost_currency, 'USD') ORDER BY 1",
        )?;
        let rows = statement.query_map(params![since_ms], |row| {
            Ok(CurrencyCost {
                currency: row.get(0)?,
                cost_micro: row.get(1)?,
            })
        })?;
        rows.collect::<Result<_, _>>().map_err(Into::into)
    }

    /// What the runs of chat `session_id` and their sub-agents cost, per currency (a run without
    /// a recorded currency predates the column and was priced in USD).
    pub fn agent_session_cost_by_currency(
        &self,
        session_id: &str,
    ) -> Result<Vec<CurrencyCost>, StorageError> {
        let mut statement = self.connection.prepare_cached(
            "SELECT COALESCE(cost_currency, 'USD'), SUM(cost_micro_usd) FROM agent_runs
             WHERE cost_micro_usd > 0 AND (session_id = ?1 OR parent_run_id IN
                 (SELECT id FROM agent_runs WHERE session_id = ?1))
             GROUP BY COALESCE(cost_currency, 'USD') ORDER BY 1",
        )?;
        let rows = statement.query_map(params![session_id], |row| {
            Ok(CurrencyCost {
                currency: row.get(0)?,
                cost_micro: row.get(1)?,
            })
        })?;
        rows.collect::<Result<_, _>>().map_err(Into::into)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_line_is_the_first_non_empty_line_of_the_text() {
        let parts = serde_json::to_string(&vec![HubPart::text(
            "\n  \nDone: wrote the file.\nSecond line",
        )])
        .unwrap_or_default();
        assert_eq!(
            first_line_of(&parts, 100).as_deref(),
            Some("Done: wrote the file.")
        );
        assert_eq!(first_line_of(&parts, 4).as_deref(), Some("Done"));
        assert_eq!(first_line_of("[]", 10), None);
    }

    #[test]
    #[allow(clippy::unwrap_used)]
    fn batched_board_and_message_queries_match_single_row_queries() {
        use spanbay_model::agent::{
            AgentMessage, AgentMessageMeta, AgentRole, AgentRunKind, AgentRunStatus,
            AgentRunSummary,
        };
        use spanbay_model::hub::HubUsage;

        let store = WorkspaceStore::open_in_memory().unwrap();
        store
            .connection()
            .execute_batch(
                "INSERT INTO agent_sessions (id, title, workspace_dir, permission_mode, updated_at_ms, created_at_ms)
                 VALUES ('s-1', 'Board test', '/tmp/ws', 'ask', 1000, 1000);",
            )
            .unwrap();
        let run = AgentRunSummary {
            run_id: "r-1".into(),
            session_id: "s-1".into(),
            parent_run_id: None,
            parent_call_id: None,
            kind: AgentRunKind::Main,
            role: None,
            status: AgentRunStatus::Completed,
            model_label: "m".into(),
            target: None,
            iterations: 1,
            usage: HubUsage::default(),
            cost_micro_usd: 0,
            cost_currency: None,
            started_at_ms: 1_000,
            finished_at_ms: Some(2_000),
            last_event_ms: Some(2_000),
            last_step: None,
            stop_reason: None,
            error_kind: None,
            error: None,
            failure: None,
            last_seq: 0,
            cap_inapplicable: None,
            status_detail: None,
        };
        store.insert_agent_run(&run).unwrap();
        let child = AgentRunSummary {
            run_id: "r-child".into(),
            parent_run_id: Some("r-1".into()),
            kind: AgentRunKind::Subagent,
            ..run.clone()
        };
        store.insert_agent_run(&child).unwrap();
        store
            .connection()
            .execute_batch(
                "INSERT INTO agent_file_changes (id, session_id, run_id, call_id, folder, path, kind, status, added, removed, created_ms)
                 VALUES ('fc-1', 's-1', 'r-child', 'c-1', '/tmp/ws', 'src/lib.rs', 'edit', 'pending', 7, 2, 1500);",
            )
            .unwrap();
        let _ = store
            .append_agent_message(&AgentMessage {
                id: "m-u".into(),
                session_id: "s-1".into(),
                seq: 0,
                role: AgentRole::User,
                parts: vec![HubPart::text("Fix bug")],
                usage: None,
                model: None,
                error: None,
                run_id: None,
                parent_id: None,
                branch_index: 0,
                partial: false,
                cost_micro_usd: 0,
                cost_currency: None,
                meta: AgentMessageMeta::default(),
                branch_siblings: Vec::new(),
                attachments: Vec::new(),
                created_at_ms: 1_000,
            })
            .unwrap();
        let (_, tool_msg) = store
            .append_assistant_with_pending_results(
                &AgentMessage {
                    id: "m-a".into(),
                    session_id: "s-1".into(),
                    seq: 0,
                    role: AgentRole::Assistant,
                    parts: vec![
                        HubPart::text("Working on it"),
                        HubPart::ToolCall {
                            id: "tc-1".into(),
                            name: "read_file".into(),
                            arguments: "{}".into(),
                            signature: None,
                            origin: None,
                        },
                        HubPart::ToolCall {
                            id: "tc-2".into(),
                            name: "grep".into(),
                            arguments: "{}".into(),
                            signature: None,
                            origin: None,
                        },
                    ],
                    usage: None,
                    model: Some("m".into()),
                    error: None,
                    run_id: Some("r-1".into()),
                    parent_id: None,
                    branch_index: 0,
                    partial: false,
                    cost_micro_usd: 0,
                    cost_currency: None,
                    meta: AgentMessageMeta::default(),
                    branch_siblings: Vec::new(),
                    attachments: Vec::new(),
                    created_at_ms: 1_100,
                },
                &AgentMessage {
                    id: "m-t".into(),
                    session_id: "s-1".into(),
                    seq: 0,
                    role: AgentRole::Tool,
                    parts: Vec::new(),
                    usage: None,
                    model: None,
                    error: None,
                    run_id: Some("r-1".into()),
                    parent_id: None,
                    branch_index: 0,
                    partial: false,
                    cost_micro_usd: 0,
                    cost_currency: None,
                    meta: AgentMessageMeta::default(),
                    branch_siblings: Vec::new(),
                    attachments: Vec::new(),
                    created_at_ms: 1_101,
                },
            )
            .unwrap();
        let r1 = HubPart::ToolResult {
            call_id: "tc-1".into(),
            name: Some("read_file".into()),
            content: vec![HubPart::text("ok-1")],
            is_error: false,
        };
        let r2 = HubPart::ToolResult {
            call_id: "tc-2".into(),
            name: Some("grep".into()),
            content: vec![HubPart::text("ok-2")],
            is_error: false,
        };
        assert_eq!(
            store
                .update_tool_result_parts(&tool_msg.id, &[("tc-1", &r1), ("tc-2", &r2)])
                .unwrap(),
            2
        );

        let ids = vec!["r-1".to_owned()];
        assert_eq!(
            store
                .agent_pending_changes_batch(&ids)
                .unwrap()
                .get("r-1")
                .copied(),
            Some(store.agent_pending_changes("r-1").unwrap())
        );
        assert_eq!(
            store
                .agent_run_last_answers(&ids, 100)
                .unwrap()
                .get("r-1")
                .cloned(),
            store.agent_run_last_answer("r-1", 100).unwrap()
        );
        let meta = store.agent_session_board_meta(&["s-1".to_owned()]).unwrap();
        assert_eq!(meta["s-1"].title, "Board test");
        assert_eq!(meta["s-1"].workspace_dir.as_deref(), Some("/tmp/ws"));
        let scoped = store
            .list_run_messages_with_prompt("s-1", "r-1", 1_000)
            .unwrap();
        assert_eq!(scoped.len(), 3);
        assert_eq!(scoped[0].id, "m-u");
    }
}
