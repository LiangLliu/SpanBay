//! Execution topology & waterfall timeline assembly for top-level agent runs.
//!
//! Reconstructs deterministic serial waves and parallel fan-out batches (both concurrent `task`
//! sub-agents and parallel-safe tool batches) by merging live [`spanbay_agent::agent::registry::ActiveRun`] memory snapshots with
//! persisted `agent_runs` and `agent_tool_calls` rows — with zero SQLite schema changes.

mod waves;

use std::collections::HashMap;

use spanbay_agent::agent::attention::PendingApprovalSummary;
use spanbay_agent::agent::dto::{AgentRunTopology, BoardChanges, BoardWait};
use spanbay_app_state::AppState;
use spanbay_base::error::AppError;
use spanbay_base::time;
use spanbay_llm::llm::hub::HubPart;
use spanbay_model::agent::{
    AgentMessage, AgentRunKind, AgentRunStatus, AgentRunSummary, AgentSession, AgentTodoStatus,
    AgentToolCallRecord, FileChange, LiveRunSnapshot,
};
use spanbay_store::agent;

use super::board::COST_LIMIT_STEP;
use waves::{
    SubagentTopology, assemble_subagents, build_execution_waves, collect_tool_outputs,
    extract_live_reasoning, extract_live_text, extract_run_narrative, index_changes,
};

pub(super) const LAST_ANSWER_CHARS: usize = 180;

pub(super) type ChildRunSnapshots =
    HashMap<String, (AgentRunSummary, String, u64, Option<LiveRunSnapshot>)>;

struct TopologySnapshot {
    snapshot_ms: i64,
    parent_summary: AgentRunSummary,
    parent_live_snap: Option<LiveRunSnapshot>,
    session: Option<AgentSession>,
    awake_ms: u64,
    cost_currency: Option<String>,
    pending_changes: BoardChanges,
    last_answer: Option<String>,
    queued_turns: u32,
    queue_paused: bool,
    children_map: ChildRunSnapshots,
    child_order: Vec<String>,
    calls_by_run: HashMap<String, Vec<AgentToolCallRecord>>,
    approvals_by_run: HashMap<String, PendingApprovalSummary>,
    parent_messages: Vec<AgentMessage>,
    child_messages_by_run: HashMap<String, Vec<AgentMessage>>,
    chat_file_changes: Vec<FileChange>,
}

fn load_topology(state: &AppState, run_id: &str) -> Result<TopologySnapshot, AppError> {
    let snapshot_ms = time::now_ms();
    let live_parent = state.agent.runs.get(run_id);
    let store = state.db().conn()?;
    let parent_summary = match &live_parent {
        Some(run) => run.summary(),
        None => agent::get_agent_run(&store, run_id)?
            .ok_or_else(|| AppError::not_found(format!("agent run {run_id} not found")))?,
    };
    let parent_live_snap = live_parent.as_ref().map(|r| r.live_snapshot());
    let session = agent::get_agent_session(&store, &parent_summary.session_id)?;
    let extra = agent::agent_run_extras(&store, &[run_id.to_owned()])?
        .remove(run_id)
        .unwrap_or_default();
    let changes = agent::agent_pending_changes(&store, run_id)?;
    let last_answer = agent::agent_run_last_answer(&store, run_id, LAST_ANSWER_CHARS)
        .ok()
        .flatten();
    let queued_turns = u32::try_from(
        agent::list_queue(&store, &parent_summary.session_id)
            .unwrap_or_default()
            .len(),
    )
    .unwrap_or(u32::MAX);
    let queue_paused = state.agent.runs.queue_paused(&parent_summary.session_id);

    // Load persisted child sub-agents and overlay live in-memory runs.
    let stored_children = agent::list_child_agent_runs(&store, run_id)?;
    let mut children_map: ChildRunSnapshots = HashMap::new();
    let mut child_order: Vec<String> = Vec::new();
    for (summary, title) in stored_children {
        let cid = summary.run_id.clone();
        let live_child = state.agent.runs.get(&cid);
        let merged = live_child.as_ref().map_or(summary, |r| r.summary());
        let awake = live_child.as_ref().map_or_else(
            || {
                merged
                    .finished_at_ms
                    .unwrap_or(snapshot_ms)
                    .saturating_sub(merged.started_at_ms)
                    .max(0) as u64
            },
            |r| r.awake_ms(),
        );
        let snap = live_child.as_ref().map(|r| r.live_snapshot());
        child_order.push(cid.clone());
        children_map.insert(cid, (merged, title, awake, snap));
    }
    for live_child in state.agent.runs.active_runs() {
        if live_child.kind == AgentRunKind::Subagent
            && live_child.parent_run_id.as_deref() == Some(run_id)
            && !children_map.contains_key(&live_child.run_id)
        {
            let summary = live_child.summary();
            let title = agent::get_agent_session(&store, &summary.session_id)
                .ok()
                .flatten()
                .map(|s| s.title)
                .unwrap_or_default();
            let awake = live_child.awake_ms();
            let snap = Some(live_child.live_snapshot());
            child_order.push(live_child.run_id.clone());
            children_map.insert(live_child.run_id.clone(), (summary, title, awake, snap));
        }
    }

    // Batch-read all tool audit rows for the parent run and all its child runs.
    let mut all_run_ids = Vec::with_capacity(1 + child_order.len());
    all_run_ids.push(run_id.to_owned());
    all_run_ids.extend(child_order.iter().cloned());
    let all_calls = agent::list_runs_tool_calls(&store, &all_run_ids)?;
    let mut calls_by_run: HashMap<String, Vec<AgentToolCallRecord>> = HashMap::new();
    for rec in all_calls {
        calls_by_run
            .entry(rec.run_id.clone())
            .or_default()
            .push(rec);
    }

    // Index active approvals by run_id (both parent and children).
    let mut approvals_by_run: HashMap<String, PendingApprovalSummary> = HashMap::new();
    for appr in state.agent.approvals.list() {
        approvals_by_run
            .entry(appr.run_id.clone())
            .and_modify(|existing| {
                if (appr.requested_ms, &appr.call_id) < (existing.requested_ms, &existing.call_id) {
                    *existing = appr.clone();
                }
            })
            .or_insert(appr);
    }

    let parent_messages = agent::list_run_messages_with_prompt(
        &store,
        &parent_summary.session_id,
        run_id,
        parent_summary.started_at_ms,
    )
    .unwrap_or_default();
    let child_messages_by_run = agent::list_runs_messages(&store, &child_order).unwrap_or_default();
    let chat_file_changes =
        agent::list_chat_file_changes(&store, &parent_summary.session_id).unwrap_or_default();
    let awake_ms = live_parent
        .as_ref()
        .map_or(extra.awake_ms, |r| r.awake_ms());
    let cost_currency = extra
        .cost_currency
        .or_else(|| parent_summary.cost_currency.clone());
    // The connection goes back before narrative extraction and DAG wave assembly.
    drop(store);

    Ok(TopologySnapshot {
        snapshot_ms,
        parent_summary,
        parent_live_snap,
        session,
        awake_ms,
        cost_currency,
        pending_changes: BoardChanges {
            files: changes.files,
            added: changes.added,
            removed: changes.removed,
        },
        last_answer,
        queued_turns,
        queue_paused,
        children_map,
        child_order,
        calls_by_run,
        approvals_by_run,
        parent_messages,
        child_messages_by_run,
        chat_file_changes,
    })
}

/// Returns the full execution topology (serial waves, parallel sub-agent fan-outs, tool steps,
/// and waterfall timestamps) of one top-level run.
///
/// # Errors
/// [`AppError::NotFound`] when `run_id` does not exist; [`AppError::Database`] on store error.
pub fn agent_run_topology(state: &AppState, run_id: &str) -> Result<AgentRunTopology, AppError> {
    let TopologySnapshot {
        snapshot_ms,
        parent_summary,
        parent_live_snap,
        session,
        awake_ms,
        cost_currency,
        pending_changes,
        last_answer,
        queued_turns,
        queue_paused,
        children_map,
        child_order,
        mut calls_by_run,
        approvals_by_run,
        parent_messages,
        child_messages_by_run,
        chat_file_changes,
    } = load_topology(state, run_id)?;

    let parent_outputs = collect_tool_outputs(&parent_messages);
    let (user_prompt, mut reasoning_preview, mut full_answer) =
        extract_run_narrative(&parent_messages, run_id, parent_summary.started_at_ms);
    if let Some(snap) = &parent_live_snap {
        if reasoning_preview.is_none() {
            reasoning_preview = extract_live_reasoning(snap);
        }
        if full_answer.is_none() {
            full_answer = extract_live_text(snap);
        }
    }
    let changes_by_call = index_changes(chat_file_changes);

    // Parent tool call args lookup by call_id so subagents can read `kind` / `resume` / `description`.
    let parent_records = calls_by_run.remove(run_id).unwrap_or_default();
    let mut parent_args_by_call: HashMap<String, String> = HashMap::new();
    for rec in &parent_records {
        parent_args_by_call.insert(rec.call_id.clone(), rec.args_json.clone());
    }
    if let Some(snap) = &parent_live_snap {
        for part in &snap.parts {
            if let HubPart::ToolCall { id, arguments, .. } = part {
                parent_args_by_call
                    .entry(id.clone())
                    .or_insert_with(|| arguments.clone());
            }
        }
    }

    let SubagentTopology {
        subagent_counts,
        mut subagents_by_parent_call,
        orphan_subagents,
        child_approval_fallback,
    } = assemble_subagents(
        &child_order,
        children_map,
        &mut calls_by_run,
        child_messages_by_run,
        &approvals_by_run,
        &parent_args_by_call,
        &changes_by_call,
    );

    let waves = build_execution_waves(
        &parent_records,
        parent_live_snap.as_ref(),
        &parent_outputs,
        &changes_by_call,
        &mut subagents_by_parent_call,
        orphan_subagents,
    );

    let pending_approval = approvals_by_run
        .get(run_id)
        .cloned()
        .or(child_approval_fallback);
    let wait = if pending_approval.is_some() {
        Some(BoardWait::Approval)
    } else if parent_summary.status == AgentRunStatus::WaitingApproval
        && parent_summary.last_step.as_deref() == Some(COST_LIMIT_STEP)
    {
        Some(BoardWait::CostLimit)
    } else {
        None
    };

    let (plan_done, plan_total) = session.as_ref().map_or((0, 0), |sess| {
        let counted = sess
            .todos
            .iter()
            .filter(|t| t.status != AgentTodoStatus::Cancelled);
        let done = counted
            .clone()
            .filter(|t| t.status == AgentTodoStatus::Completed)
            .count();
        (
            u32::try_from(done).unwrap_or(u32::MAX),
            u32::try_from(counted.count()).unwrap_or(u32::MAX),
        )
    });

    Ok(AgentRunTopology {
        waiting_for_slot: parent_summary.status == AgentRunStatus::Queued,
        title: session
            .as_ref()
            .map_or_else(String::new, |s| s.title.clone()),
        folder: session.as_ref().and_then(|s| s.workspace_dir.clone()),
        run: parent_summary,
        awake_ms,
        snapshot_ms,
        wait,
        pending_approval,
        pending_changes,
        plan_done,
        plan_total,
        cost_currency,
        last_answer,
        queued_turns,
        queue_paused,
        waves,
        subagent_counts,
        user_prompt,
        reasoning_preview,
        full_answer,
    })
}

#[cfg(test)]
#[expect(
    clippy::too_many_arguments,
    reason = "test fixture helper constructs full AgentRunSummary and AgentToolCallRecord rows"
)]
mod tests {
    use spanbay_agent::agent::dto::ExecutionWave;
    use spanbay_llm::llm::hub::HubUsage;
    use spanbay_model::agent::{
        AgentRunKind, AgentSessionInput, AgentTarget, LiveToolState, ToolCallStatus,
    };
    use spanbay_store::write;

    use super::waves::{normalize_audit_status, normalize_live_status};
    use super::*;
    use crate::agent_service::sessions::agent_session_create;

    fn make_run(
        run_id: &str,
        session_id: &str,
        kind: AgentRunKind,
        parent_run_id: Option<&str>,
        parent_call_id: Option<&str>,
        status: AgentRunStatus,
        started_at_ms: i64,
        finished_at_ms: Option<i64>,
    ) -> AgentRunSummary {
        AgentRunSummary {
            run_id: run_id.to_owned(),
            session_id: session_id.to_owned(),
            kind,
            parent_run_id: parent_run_id.map(str::to_owned),
            parent_call_id: parent_call_id.map(str::to_owned),
            status,
            model_label: "openai/gpt-5".to_owned(),
            target: Some(AgentTarget::Named {
                name: "openai/gpt-5".to_owned(),
            }),
            iterations: 2,
            usage: HubUsage::default(),
            cost_micro_usd: 0,
            started_at_ms,
            finished_at_ms,
            last_event_ms: finished_at_ms.or(Some(started_at_ms)),
            last_step: None,
            stop_reason: None,
            error_kind: None,
            error: (status == AgentRunStatus::Failed).then(|| "upstream 429".to_owned()),
            last_seq: 0,
            failure: None,
            role: None,
            cost_currency: Some("USD".to_owned()),
            cap_inapplicable: None,
            status_detail: None,
            resume: None,
        }
    }

    fn call_rec(
        session_id: &str,
        run_id: &str,
        message_id: &str,
        call_id: &str,
        name: &str,
        class: &str,
        args_json: &str,
        state: &str,
        started_ms: i64,
        ended_ms: Option<i64>,
    ) -> AgentToolCallRecord {
        AgentToolCallRecord {
            session_id: session_id.to_owned(),
            call_id: call_id.to_owned(),
            run_id: run_id.to_owned(),
            message_id: Some(message_id.to_owned()),
            name: name.to_owned(),
            class: class.to_owned(),
            state: state.to_owned(),
            args_json: args_json.to_owned(),
            risk: "low".to_owned(),
            decided_by: Some("mode".to_owned()),
            decision: Some("allow".to_owned()),
            decided_ms: Some(started_ms),
            started_ms: Some(started_ms),
            ended_ms,
            exit_code: None,
            truncated: false,
            output_bytes: 0,
            spill_ref: None,
            requested_ms: Some(started_ms),
        }
    }

    #[test]
    fn topology_groups_parallel_subagents_parallel_tools_and_serial_barriers() {
        let state = AppState::open_in_memory().unwrap();
        let parent_sess = agent_session_create(
            &state,
            AgentSessionInput {
                title: Some("Refactor auth".to_owned()),
                ..Default::default()
            },
        )
        .unwrap();
        let c1_sess = agent_session_create(
            &state,
            AgentSessionInput {
                title: Some("Audit route guards".to_owned()),
                ..Default::default()
            },
        )
        .unwrap();
        let c2_sess = agent_session_create(
            &state,
            AgentSessionInput {
                title: Some("Check OAuth callback".to_owned()),
                ..Default::default()
            },
        )
        .unwrap();
        let c3_sess = agent_session_create(
            &state,
            AgentSessionInput {
                title: Some("Follow-up synthesis".to_owned()),
                ..Default::default()
            },
        )
        .unwrap();

        {
            let store = state.db().conn().unwrap();
            write(&store, |tx| {
                agent::insert_agent_run(
                    tx,
                    &make_run(
                        "run_main",
                        &parent_sess.id,
                        AgentRunKind::Main,
                        None,
                        None,
                        AgentRunStatus::Completed,
                        1_000,
                        Some(20_000),
                    ),
                )
            })
            .unwrap();
            write(&store, |tx| {
                agent::insert_agent_run(
                    tx,
                    &make_run(
                        "run_sub_1",
                        &c1_sess.id,
                        AgentRunKind::Subagent,
                        Some("run_main"),
                        Some("call_t1"),
                        AgentRunStatus::Completed,
                        3_000,
                        Some(9_000),
                    ),
                )
            })
            .unwrap();
            write(&store, |tx| {
                agent::insert_agent_run(
                    tx,
                    &make_run(
                        "run_sub_2",
                        &c2_sess.id,
                        AgentRunKind::Subagent,
                        Some("run_main"),
                        Some("call_t2"),
                        AgentRunStatus::Failed,
                        3_050,
                        Some(7_000),
                    ),
                )
            })
            .unwrap();
            write(&store, |tx| {
                agent::insert_agent_run(
                    tx,
                    &make_run(
                        "run_sub_3",
                        &c3_sess.id,
                        AgentRunKind::Subagent,
                        Some("run_main"),
                        Some("call_t3"),
                        AgentRunStatus::Completed,
                        14_000,
                        Some(18_000),
                    ),
                )
            })
            .unwrap();

            // Wave 1 (msg_1): 2 parallel read tools
            write(&store, |tx| {
                agent::upsert_tool_call(
                    tx,
                    &call_rec(
                        &parent_sess.id,
                        "run_main",
                        "msg_1",
                        "call_r1",
                        "read_file",
                        "read",
                        r#"{"path":"src/auth.rs"}"#,
                        "output-available",
                        1_200,
                        Some(1_500),
                    ),
                )
            })
            .unwrap();
            write(&store, |tx| {
                agent::upsert_tool_call(
                    tx,
                    &call_rec(
                        &parent_sess.id,
                        "run_main",
                        "msg_1",
                        "call_r2",
                        "grep",
                        "read",
                        r#"{"pattern":"verify_token"}"#,
                        "output-available",
                        1_210,
                        Some(1_600),
                    ),
                )
            })
            .unwrap();
            // Wave 2 (msg_2): 2 parallel sub-agents
            write(&store, |tx| {
                agent::upsert_tool_call(
                    tx,
                    &call_rec(
                        &parent_sess.id,
                        "run_main",
                        "msg_2",
                        "call_t1",
                        "task",
                        "internal",
                        r#"{"description":"Audit route guards","kind":"explore"}"#,
                        "output-available",
                        3_000,
                        Some(9_000),
                    ),
                )
            })
            .unwrap();
            write(&store, |tx| {
                agent::upsert_tool_call(
                    tx,
                    &call_rec(
                        &parent_sess.id,
                        "run_main",
                        "msg_2",
                        "call_t2",
                        "task",
                        "internal",
                        r#"{"description":"Check OAuth callback","kind":"general"}"#,
                        "output-error",
                        3_050,
                        Some(7_000),
                    ),
                )
            })
            .unwrap();
            // Wave 3 (msg_3): serial shell command
            write(&store, |tx| {
                agent::upsert_tool_call(
                    tx,
                    &call_rec(
                        &parent_sess.id,
                        "run_main",
                        "msg_3",
                        "call_sh",
                        "shell",
                        "exec",
                        r#"{"cmd":"cargo test auth"}"#,
                        "output-available",
                        10_000,
                        Some(13_000),
                    ),
                )
            })
            .unwrap();
            // Wave 4 (msg_4): single serial subagent with resume
            write(&store, |tx| {
                agent::upsert_tool_call(
                    tx,
                    &call_rec(
                        &parent_sess.id,
                        "run_main",
                        "msg_4",
                        "call_t3",
                        "task",
                        "internal",
                        r#"{"description":"Follow-up synthesis","kind":"general","resume":"as_prev"}"#,
                        "output-available",
                        14_000,
                        Some(18_000),
                    ),
                )
            })
            .unwrap();
            // Child 1 internal tool call
            write(&store, |tx| {
                agent::upsert_tool_call(
                    tx,
                    &call_rec(
                        &c1_sess.id,
                        "run_sub_1",
                        "c1_m1",
                        "c1_read",
                        "read_file",
                        "read",
                        r#"{"path":"src/routes.rs"}"#,
                        "output-available",
                        3_200,
                        Some(3_400),
                    ),
                )
            })
            .unwrap();
        }

        let topo = agent_run_topology(&state, "run_main").unwrap();
        assert_eq!(topo.subagent_counts.total, 3);
        assert_eq!(topo.subagent_counts.completed, 2);
        assert_eq!(topo.subagent_counts.failed, 1);
        assert_eq!(topo.waves.len(), 4);

        match &topo.waves[0] {
            ExecutionWave::ParallelTools { tools, .. } => assert_eq!(tools.len(), 2),
            other => panic!("expected ParallelTools, got {other:?}"),
        }
        match &topo.waves[1] {
            ExecutionWave::ParallelSubagents { subagents, .. } => {
                assert_eq!(subagents.len(), 2);
                assert_eq!(subagents[0].description, "Audit route guards");
                assert_eq!(subagents[0].subagent_kind, "explore");
                assert_eq!(subagents[0].tool_calls.len(), 1);
                assert_eq!(subagents[1].run.status, AgentRunStatus::Failed);
                assert_eq!(subagents[1].run.error.as_deref(), Some("upstream 429"));
            }
            other => panic!("expected ParallelSubagents, got {other:?}"),
        }
        match &topo.waves[2] {
            ExecutionWave::SerialTool { tool, .. } => {
                assert_eq!(tool.name, "shell");
                assert!(
                    tool.args_preview
                        .as_deref()
                        .is_some_and(|a| a.contains("cargo test auth"))
                );
            }
            other => panic!("expected SerialTool, got {other:?}"),
        }
        match &topo.waves[3] {
            ExecutionWave::SingleSubagent { subagent, .. } => {
                assert!(subagent.resumed);
                assert_eq!(subagent.description, "Follow-up synthesis");
            }
            other => panic!("expected SingleSubagent, got {other:?}"),
        }
    }

    #[test]
    fn tool_statuses_keep_blocked_interrupted_and_expired_apart() {
        let live = |s| normalize_live_status(LiveToolState::Done, Some(s));
        assert_eq!(live(ToolCallStatus::Blocked), "blocked");
        assert_eq!(live(ToolCallStatus::Denied), "denied");
        assert_eq!(live(ToolCallStatus::Interrupted), "interrupted");
        assert_eq!(live(ToolCallStatus::Error), "error");
        assert_eq!(live(ToolCallStatus::Expired), "expired");
        assert_eq!(live(ToolCallStatus::Superseded), "superseded");
        assert_eq!(
            normalize_audit_status("approval-expired", None, false),
            "expired"
        );
        assert_eq!(
            normalize_audit_status("output-superseded", None, false),
            "superseded"
        );
        assert_eq!(
            normalize_audit_status("output-denied", Some("hard_block:sudo"), false),
            "blocked"
        );
        assert_eq!(
            normalize_audit_status("output-denied", Some("block:tool"), false),
            "blocked"
        );
        assert_eq!(
            normalize_audit_status("output-denied", Some("block:rule:r1"), false),
            "blocked"
        );
        assert_eq!(
            normalize_audit_status("output-denied", Some("plan"), false),
            "blocked"
        );
        assert_eq!(
            normalize_audit_status("output-denied", Some("user"), false),
            "denied"
        );
        assert_eq!(
            normalize_audit_status("output-error", None, true),
            "interrupted"
        );
        assert_eq!(
            normalize_audit_status("input-available", None, true),
            "interrupted"
        );
        assert_eq!(
            normalize_audit_status("approval-requested", None, true),
            "interrupted"
        );
    }
}
