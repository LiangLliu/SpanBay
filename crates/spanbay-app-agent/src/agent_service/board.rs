//! The Agent board and the "opened" acknowledgement of finished runs.
//!
//! Single responsibility: answer "what is every run doing and what needs me" in one call
//! ([`agent_board_impl`]) and keep the count of finished runs nobody has opened ([`session_seen`]).
//! Lanes: Running = queued ("Waiting for a
//! free slot") and running; Needs you = runs waiting for an approval (their own or a sub-agent's) or
//! at the cost cap, runs whose approval timed out, and every run that ended in any status and
//! has not been opened ("Review"); Done = the 20 most recent opened runs that ended in the last 24
//! hours. Sub-agent runs have no card of their own. A run counts as opened when its chat is
//! subscribed to, when the user sends into it, or on an explicit acknowledgement.

use std::collections::{HashMap, HashSet};

use spanbay_agent::agent::attention::PendingApprovalSummary;
use spanbay_agent::agent::dto::{
    AgentBoard, AgentBoardRow, AgentSubscribeTarget, BoardChanges, BoardLimits,
    BoardSubagentCounts, BoardWait, TokensToday,
};
use spanbay_agent::agent::model::{AgentRunKind, AgentRunStatus, AgentRunSummary};
use spanbay_app::app::{AppState, current_time_ms};
use spanbay_base::error::AppError;
use spanbay_llm::llm::store as llm_store;
use spanbay_llm::llm::usage::{UsageQuery, UsageSource};
use spanbay_store::agent;

use super::host::blocking;

/// Opened runs that ended within this long stay in the Done lane.
const DONE_WINDOW_MS: i64 = 24 * 60 * 60 * 1000;
/// Runs the Done lane shows.
const DONE_LANE: u32 = 20;
/// Characters of the last-answer line on a card.
const LAST_ANSWER_CHARS: usize = 160;
/// `last_step` of a run paused at the cost cap.
pub(super) const COST_LIMIT_STEP: &str = "cost limit";

/// Reads the finished runs nobody has opened (from earlier sessions of the app) into the
/// registry, once, so the first attention snapshot already counts them.
pub(super) fn ensure_seeded(state: &AppState) {
    if !state.agent.claim_unseen_seed() {
        return;
    }
    match state.db().conn() {
        Ok(conn) => {
            if let Ok(runs) = agent::list_unseen_agent_runs(&conn) {
                state
                    .agent
                    .runs
                    .seed_unseen(runs.into_iter().map(|run| (run.run_id, run.session_id)));
                state.agent.publish_attention();
            }
        }
        Err(error) => spanbay_base::logging::log_line(
            spanbay_base::logging::LogLevel::Warn,
            "agent.board",
            &format!("could not borrow database to seed unseen runs: {error}"),
        ),
    }
}

/// Marks the ended runs of `session_id` as opened; returns how many were unopened. Blocking.
fn mark_seen(state: &AppState, session_id: &str) -> u32 {
    let remembered = state.agent.runs.see_session(session_id);
    let stored = match state
        .db()
        .write(|tx| agent::mark_agent_runs_seen(tx, session_id, current_time_ms()))
    {
        Ok(count) => count,
        Err(error) => {
            spanbay_base::logging::log_line(
                spanbay_base::logging::LogLevel::Warn,
                "agent.board",
                &format!("could not mark agent runs seen for {session_id}: {error}"),
            );
            0
        }
    };
    let changed = u32::try_from(remembered.max(stored)).unwrap_or(u32::MAX);
    if changed > 0 {
        state.agent.publish_attention();
    }
    changed
}

/// The user opened the chat a subscription follows (or the chat of the run it follows).
pub(super) fn target_seen(state: &AppState, target: &AgentSubscribeTarget) {
    let session_id = match target {
        AgentSubscribeTarget::Session { session_id } => Some(session_id.clone()),
        AgentSubscribeTarget::Run { run_id } => state
            .agent
            .runs
            .get(run_id)
            .map(|run| run.session_id.clone()),
    };
    if let Some(session_id) = session_id {
        mark_seen(state, &session_id);
    }
}

/// The user is in `session_id` (sending into it): its finished runs are no longer news.
pub(super) async fn session_seen(state: &AppState, session_id: &str) {
    let id = session_id.to_owned();
    let _ = blocking(state, move |state| mark_seen(state, &id)).await;
}

/// The top-level run `run_id` belongs to: itself, or the parent of a sub-agent run.
fn top_level_run(state: &AppState, run_id: &str) -> String {
    state
        .agent
        .runs
        .get(run_id)
        .and_then(|run| run.parent_run_id.clone())
        .unwrap_or_else(|| run_id.to_owned())
}

/// Start of the local day containing `now_ms`, for a zone `offset_minutes` east of UTC.
fn local_midnight_ms(now_ms: i64, offset_minutes: i16) -> i64 {
    const DAY_MS: i64 = 24 * 60 * 60 * 1000;
    let local = now_ms + i64::from(offset_minutes) * 60_000;
    now_ms - local.rem_euclid(DAY_MS)
}

/// Pre-fetched batch maps for constructing all board cards without per-row DB queries.
struct BoardBatch {
    live_runs: HashMap<String, (AgentRunSummary, u64, bool)>,
    stored_runs: HashMap<String, AgentRunSummary>,
    sessions: HashMap<String, agent::SessionBoardMeta>,
    approvals: HashMap<String, Vec<PendingApprovalSummary>>,
    extras: HashMap<String, agent::RunExtras>,
    subagents: HashMap<String, BoardSubagentCounts>,
    pending_changes: HashMap<String, agent::PendingChanges>,
    last_answers: HashMap<String, String>,
}

/// One card (pure in-memory assembly over [`BoardBatch`]).
fn row(run_id: &str, batch: &BoardBatch) -> Option<AgentBoardRow> {
    let (summary, live_awake, live_timed_out) = match batch.live_runs.get(run_id) {
        Some((s, awake, timed_out)) => (s.clone(), Some(*awake), *timed_out),
        None => (batch.stored_runs.get(run_id)?.clone(), None, false),
    };
    let session = batch.sessions.get(&summary.session_id);
    let extra = batch.extras.get(run_id);
    let pending_approval = batch
        .approvals
        .get(run_id)
        .and_then(|list| {
            list.iter()
                .min_by_key(|a| (a.requested_ms, a.call_id.as_str()))
        })
        .cloned();
    let active = summary.status.is_active();
    let wait = if pending_approval.is_some() {
        Some(BoardWait::Approval)
    } else if summary.status == AgentRunStatus::WaitingApproval
        && summary.last_step.as_deref() == Some(COST_LIMIT_STEP)
    {
        Some(BoardWait::CostLimit)
    } else {
        None
    };
    let changes = batch
        .pending_changes
        .get(run_id)
        .copied()
        .unwrap_or_default();
    let seen = active || extra.is_some_and(|e| e.seen_at_ms.is_some());
    let subagent_counts = batch.subagents.get(run_id).copied().unwrap_or_default();
    Some(AgentBoardRow {
        waiting_for_slot: summary.status == AgentRunStatus::Queued,
        wait,
        pending_approval,
        title: session.map_or_else(String::new, |s| s.title.clone()),
        folder: session.and_then(|s| s.workspace_dir.clone()),
        awake_ms: live_awake.unwrap_or_else(|| extra.map_or(0, |e| e.awake_ms)),
        plan_done: session.map_or(0, |s| s.plan_done),
        plan_total: session.map_or(0, |s| s.plan_total),
        cost_currency: extra.and_then(|e| e.cost_currency.clone()),
        subagents: subagent_counts.total,
        subagent_counts,
        pending_changes: BoardChanges {
            files: changes.files,
            added: changes.added,
            removed: changes.removed,
        },
        last_answer: batch.last_answers.get(run_id).cloned(),
        approval_timed_out: extra.is_some_and(|e| e.approval_timed_out) || live_timed_out,
        review: !active && !seen,
        seen,
        run: summary,
    })
}

/// Tokens of the `agent` source in the usage rollup for the local day of `now_ms`.
fn agent_tokens_since_midnight(
    connection: &spanbay_store::DbConnection,
    now_ms: i64,
    tz_offset_minutes: i16,
) -> Result<TokensToday, AppError> {
    let query = UsageQuery {
        provider_id: None,
        key_id: None,
        client_id: None,
        from_ms: local_midnight_ms(now_ms, tz_offset_minutes),
        to_ms: now_ms.saturating_add(1),
        group_by: Vec::new(),
        sources: vec![UsageSource::Agent],
        tz_offset_minutes,
        bucket_minutes: None,
    };
    Ok(llm_store::usage_rows(connection, &query)?.iter().fold(
        TokensToday::default(),
        |total, row| TokensToday {
            input: total.input.saturating_add(row.input_tokens),
            output: total.output.saturating_add(row.output_tokens),
        },
    ))
}

/// The board: three lanes, the limits and today's cost per currency.
///
/// # Errors
/// [`AppError::Database`] when the store cannot be read.
pub fn agent_board_impl(state: &AppState) -> Result<AgentBoard, AppError> {
    let now = current_time_ms();
    let settings = state.settings();
    let tz = state.llm().tz_offset_minutes();
    let (ids, cost_today, tokens_today) = {
        let store = state.db().conn()?;
        (
            agent::list_board_run_ids(&store, now - DONE_WINDOW_MS, DONE_LANE)?,
            agent::agent_cost_since(&store, local_midnight_ms(now, tz))?,
            agent_tokens_since_midnight(&store, now, tz)?,
        )
    };
    // Approvals by the top-level run that answers for them (a sub-agent's belongs to its parent).
    let mut approvals: HashMap<String, Vec<PendingApprovalSummary>> = HashMap::new();
    for approval in state.agent.approvals.list() {
        approvals
            .entry(top_level_run(state, &approval.run_id))
            .or_default()
            .push(approval);
    }
    let mut waiting = ids.waiting.clone();
    for run_id in approvals.keys() {
        if !waiting.contains(run_id) && !ids.running.contains(run_id) {
            waiting.push(run_id.clone());
        }
    }
    let every: Vec<String> = [&ids.running, &waiting, &ids.unseen, &ids.done]
        .into_iter()
        .flatten()
        .cloned()
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    let mut live_runs: HashMap<String, (AgentRunSummary, u64, bool)> = HashMap::new();
    let mut missing_run_ids: Vec<String> = Vec::new();
    for run_id in &every {
        if let Some(run) = state.agent.runs.get(run_id) {
            live_runs.insert(
                run_id.clone(),
                (run.summary(), run.awake_ms(), run.approval_timed_out()),
            );
        } else {
            missing_run_ids.push(run_id.clone());
        }
    }
    let (extras, stored_subagents, stored_runs, sessions, pending_changes, last_answers) = {
        let store = state.db().conn()?;
        let extras = agent::agent_run_extras(&store, &every)?;
        let stored_subagents = agent::agent_subagent_status_counts(&store, &every)?;
        let stored_runs = agent::agent_runs_by_ids(&store, &missing_run_ids)?;
        let session_ids: Vec<String> = live_runs
            .values()
            .map(|(s, _, _)| s.session_id.clone())
            .chain(stored_runs.values().map(|s| s.session_id.clone()))
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        let sessions = agent::agent_session_board_meta(&store, &session_ids)?;
        let pending_changes = agent::agent_pending_changes_batch(&store, &every)?;
        let last_answers = agent::agent_run_last_answers(&store, &every, LAST_ANSWER_CHARS)?;
        (
            extras,
            stored_subagents,
            stored_runs,
            sessions,
            pending_changes,
            last_answers,
        )
    };
    let subagents: HashMap<String, BoardSubagentCounts> = stored_subagents
        .into_iter()
        .map(|(k, v)| {
            (
                k,
                BoardSubagentCounts {
                    total: v.total,
                    active: v.active,
                    waiting: v.waiting,
                    completed: v.completed,
                    failed: v.failed,
                    cancelled: v.cancelled,
                },
            )
        })
        .collect();
    let active_subagents = u32::try_from(
        state
            .agent
            .runs
            .active_runs()
            .into_iter()
            .filter(|run| run.kind == AgentRunKind::Subagent && run.status().is_active())
            .count(),
    )
    .unwrap_or(u32::MAX);
    let batch = BoardBatch {
        live_runs,
        stored_runs,
        sessions,
        approvals,
        extras,
        subagents,
        pending_changes,
        last_answers,
    };
    let cards = |run_ids: &[String]| -> Vec<AgentBoardRow> {
        run_ids.iter().filter_map(|id| row(id, &batch)).collect()
    };
    let mut needs_you = cards(&waiting);
    let mut running = Vec::new();
    for card in cards(&ids.running) {
        // An unattended run whose approval timed out waits for the user to come back.
        if card.approval_timed_out && card.wait.is_none() {
            needs_you.push(card);
        } else if card.wait.is_some() {
            if !needs_you
                .iter()
                .any(|known| known.run.run_id == card.run.run_id)
            {
                needs_you.push(card);
            }
        } else {
            running.push(card);
        }
    }
    needs_you.extend(cards(&ids.unseen));
    let agent = &settings.ai.agent;
    Ok(AgentBoard {
        running,
        needs_you,
        done: cards(&ids.done),
        limits: BoardLimits {
            max_concurrent_runs: agent.max_concurrent_runs,
            max_subagents: agent.max_subagents,
            max_steps: agent.max_tool_iterations,
            approval_timeout_s: agent.approval_timeout_s,
        },
        cost_today,
        tokens_today,
        running_processes: super::work::running_process_count(state),
        active_subagents,
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use spanbay_llm::llm::store::upsert_rollup_batch;
    use spanbay_llm::llm::usage::{RollupDelta, add_days, local_day};

    fn rollup(day: &str, source: &str, input: u64, output: u64) -> RollupDelta {
        RollupDelta {
            day: day.to_owned(),
            source: source.to_owned(),
            provider_id: "p1".to_owned(),
            key_id: String::new(),
            model: "m".to_owned(),
            client_id: String::new(),
            alias: String::new(),
            currency: "USD".to_owned(),
            requests: 1,
            ok_requests: 1,
            input_tokens: input,
            output_tokens: output,
            cached_tokens: 0,
            cache_write_tokens: 0,
            reasoning_tokens: 0,
            cost_micro: 0,
            failure_kind: None,
        }
    }

    #[test]
    fn tokens_today_count_only_the_agent_source_of_the_local_day() {
        let state = AppState::open_in_memory().unwrap();
        let now = current_time_ms();
        let today = local_day(now, 0);
        let yesterday = add_days(&today, -1).unwrap();
        let deltas = [
            rollup(&today, "agent", 500, 20),
            rollup(&today, "gateway", 9_000, 900),
            rollup(&yesterday, "agent", 70, 7),
        ];
        state
            .db()
            .write(|tx| upsert_rollup_batch(tx, &deltas))
            .unwrap();
        let tokens = agent_tokens_since_midnight(&state.db().conn().unwrap(), now, 0).unwrap();
        assert_eq!(
            tokens,
            TokensToday {
                input: 500,
                output: 20
            }
        );
    }

    #[test]
    fn the_day_starts_at_local_midnight() {
        const HOUR: i64 = 3_600_000;
        const DAY: i64 = 24 * HOUR;
        let now = 20_000 * DAY + 23 * HOUR + HOUR / 2;
        // 23:30 UTC is 07:30 of the next day in UTC+8 and 18:30 of the same day in UTC-5.
        assert_eq!(local_midnight_ms(now, 480), 20_000 * DAY + 16 * HOUR);
        assert_eq!(local_midnight_ms(now, 0), 20_000 * DAY);
        assert_eq!(local_midnight_ms(now, -300), 20_000 * DAY + 5 * HOUR);
    }
}
