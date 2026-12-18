//! Pure wave clustering, tool-step merging, and narrative extraction for run topology.

use std::collections::HashMap;

use spanbay_agent::agent::attention::PendingApprovalSummary;
use spanbay_agent::agent::dto::{
    BoardSubagentCounts, ExecutionWave, TopologySubagent, TopologyToolStep,
};
use spanbay_llm::llm::hub::HubPart;
use spanbay_model::agent::{
    AgentMessage, AgentRole, AgentRunStatus, AgentToolCallRecord, AuditOutcome, FileChange,
    LiveRunSnapshot, LiveToolState, ToolCallStatus, audit_outcome,
};

use super::{ChildRunSnapshots, LAST_ANSWER_CHARS};
use crate::agent_tools::subagent::TASK;

const SUMMARY_MAX_CHARS: usize = 96;
const ARGS_PREVIEW_MAX_CHARS: usize = 3_000;
const OUTPUT_PREVIEW_MAX_CHARS: usize = 4_800;
const PROMPT_PREVIEW_MAX_CHARS: usize = 1_600;
const REASONING_PREVIEW_MAX_CHARS: usize = 3_200;
const REPORT_PREVIEW_MAX_CHARS: usize = 12_000;

pub(super) struct SubagentTopology {
    pub(super) subagent_counts: BoardSubagentCounts,
    pub(super) subagents_by_parent_call: HashMap<String, TopologySubagent>,
    pub(super) orphan_subagents: Vec<TopologySubagent>,
    pub(super) child_approval_fallback: Option<PendingApprovalSummary>,
}

pub(super) fn assemble_subagents(
    child_order: &[String],
    mut children_map: ChildRunSnapshots,
    calls_by_run: &mut HashMap<String, Vec<AgentToolCallRecord>>,
    mut child_messages_by_run: HashMap<String, Vec<AgentMessage>>,
    approvals_by_run: &HashMap<String, PendingApprovalSummary>,
    parent_args_by_call: &HashMap<String, String>,
    changes_by_call: &HashMap<String, FileChange>,
) -> SubagentTopology {
    let mut subagent_counts = BoardSubagentCounts::default();
    let mut subagents_by_parent_call: HashMap<String, TopologySubagent> = HashMap::new();
    let mut orphan_subagents: Vec<TopologySubagent> = Vec::new();
    let mut child_approval_fallback: Option<PendingApprovalSummary> = None;

    for cid in child_order {
        let Some((summary, title, awake_ms, snap)) = children_map.remove(cid) else {
            continue;
        };
        subagent_counts.total = subagent_counts.total.saturating_add(1);
        match summary.status {
            AgentRunStatus::Queued | AgentRunStatus::Running => {
                subagent_counts.active = subagent_counts.active.saturating_add(1);
            }
            AgentRunStatus::WaitingApproval => {
                subagent_counts.waiting = subagent_counts.waiting.saturating_add(1);
            }
            AgentRunStatus::Completed => {
                subagent_counts.completed = subagent_counts.completed.saturating_add(1);
            }
            AgentRunStatus::Failed => {
                subagent_counts.failed = subagent_counts.failed.saturating_add(1);
            }
            AgentRunStatus::Interrupted => {}
            AgentRunStatus::Cancelled => {
                subagent_counts.cancelled = subagent_counts.cancelled.saturating_add(1);
            }
        }
        let child_approval = approvals_by_run.get(&summary.run_id).cloned();
        if let Some(ca) = &child_approval {
            match &child_approval_fallback {
                Some(prev) if prev.requested_ms <= ca.requested_ms => {}
                _ => child_approval_fallback = Some(ca.clone()),
            }
        }
        let child_records = calls_by_run.remove(&summary.run_id).unwrap_or_default();
        let child_messages = child_messages_by_run
            .remove(&summary.run_id)
            .unwrap_or_default();
        let child_outputs = collect_tool_outputs(&child_messages);
        let (_, _, mut child_full_report) =
            extract_run_narrative(&child_messages, &summary.run_id, summary.started_at_ms);
        if child_full_report.is_none()
            && let Some(live_s) = snap.as_ref()
        {
            child_full_report = extract_live_text(live_s);
        }
        let child_steps = merge_tool_steps(
            &child_records,
            snap.as_ref(),
            &child_outputs,
            changes_by_call,
        )
        .into_iter()
        .map(|item| item.step)
        .collect();
        let parent_call_id = summary.parent_call_id.clone().unwrap_or_default();
        let parsed = parent_args_by_call
            .get(&parent_call_id)
            .map(|a| parse_task_args(a))
            .unwrap_or_default();
        let description = if !title.trim().is_empty() {
            title
        } else if !parsed.description.is_empty() {
            parsed.description
        } else {
            summary.model_label.clone()
        };
        let child_answer = if !summary.status.is_active() {
            child_messages
                .iter()
                .rev()
                .filter(|m| {
                    m.run_id.as_deref() == Some(summary.run_id.as_str())
                        && m.role == AgentRole::Assistant
                        && !m.partial
                })
                .take(5)
                .find_map(|m| {
                    m.parts.iter().find_map(|part| match part {
                        HubPart::Text { text, .. } => text
                            .lines()
                            .map(str::trim)
                            .find(|line| !line.is_empty())
                            .map(|line| line.chars().take(LAST_ANSWER_CHARS).collect()),
                        _ => None,
                    })
                })
        } else {
            None
        };
        let node = TopologySubagent {
            child_session_id: summary.session_id.clone(),
            parent_call_id: parent_call_id.clone(),
            description,
            subagent_kind: parsed.kind,
            resumed: parsed.resumed,
            awake_ms,
            pending_approval: child_approval,
            last_answer: child_answer,
            tool_calls: child_steps,
            brief: parsed.brief,
            full_report: child_full_report,
            run: summary,
        };
        if !parent_call_id.is_empty() {
            subagents_by_parent_call.insert(parent_call_id, node);
        } else {
            orphan_subagents.push(node);
        }
    }
    SubagentTopology {
        subagent_counts,
        subagents_by_parent_call,
        orphan_subagents,
        child_approval_fallback,
    }
}

#[derive(Default)]
struct ParsedTaskArgs {
    description: String,
    kind: String,
    resumed: bool,
    brief: Option<String>,
}

fn parse_task_args(raw: &str) -> ParsedTaskArgs {
    let Ok(val) = serde_json::from_str::<serde_json::Value>(raw) else {
        return ParsedTaskArgs {
            description: String::new(),
            kind: "general".to_owned(),
            resumed: false,
            brief: None,
        };
    };
    let description = val
        .get("description")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_owned();
    let kind = val
        .get("kind")
        .and_then(|v| v.as_str())
        .unwrap_or("general")
        .to_owned();
    let resumed = val
        .get("resume")
        .and_then(|v| v.as_str())
        .is_some_and(|s| !s.trim().is_empty());
    let brief = ["prompt", "brief", "instructions", "task"]
        .iter()
        .find_map(|k| val.get(*k).and_then(|v| v.as_str()))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| truncate_chars(s, PROMPT_PREVIEW_MAX_CHARS));
    ParsedTaskArgs {
        description,
        kind,
        resumed,
        brief,
    }
}

pub(super) fn collect_tool_outputs(messages: &[AgentMessage]) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for msg in messages {
        for part in &msg.parts {
            if let HubPart::ToolResult {
                call_id, content, ..
            } = part
            {
                let mut buf = String::new();
                for sub in content {
                    if let HubPart::Text { text, .. } = sub {
                        if !buf.is_empty() {
                            buf.push('\n');
                        }
                        buf.push_str(text);
                    }
                }
                let trimmed = buf.trim();
                if !trimmed.is_empty() {
                    map.insert(call_id.clone(), trimmed.to_owned());
                }
            }
        }
    }
    map
}

pub(super) fn index_changes(rows: Vec<FileChange>) -> HashMap<String, FileChange> {
    use std::collections::hash_map::Entry;
    let mut indexed: HashMap<String, FileChange> = HashMap::new();
    for change in rows {
        match indexed.entry(change.call_id.clone()) {
            Entry::Vacant(entry) => {
                entry.insert(change);
            }
            Entry::Occupied(mut entry) => {
                let added = entry.get().added.saturating_add(change.added);
                let removed = entry.get().removed.saturating_add(change.removed);
                if change.kind == spanbay_model::agent::FileChangeKind::Create {
                    *entry.get_mut() = change;
                }
                entry.get_mut().added = added;
                entry.get_mut().removed = removed;
            }
        }
    }
    indexed
}

pub(super) fn extract_run_narrative(
    messages: &[AgentMessage],
    run_id: &str,
    run_started_ms: i64,
) -> (Option<String>, Option<String>, Option<String>) {
    let mut reasoning_chunks: Vec<&str> = Vec::new();
    let mut answer_chunks: Vec<&str> = Vec::new();
    let mut first_run_msg_idx: Option<usize> = None;

    for (idx, msg) in messages.iter().enumerate() {
        if msg.run_id.as_deref() == Some(run_id) && msg.role == AgentRole::Assistant {
            if first_run_msg_idx.is_none() {
                first_run_msg_idx = Some(idx);
            }
            for part in &msg.parts {
                match part {
                    HubPart::Reasoning { text, .. } if !text.trim().is_empty() => {
                        reasoning_chunks.push(text.trim());
                    }
                    HubPart::Text { text, .. } if !text.trim().is_empty() => {
                        answer_chunks.push(text.trim());
                    }
                    _ => {}
                }
            }
        }
    }

    let user_prompt = first_run_msg_idx
        .and_then(|idx| {
            messages[..idx]
                .iter()
                .rev()
                .find(|m| m.role == AgentRole::User)
        })
        .or_else(|| {
            messages
                .iter()
                .rev()
                .find(|m| m.role == AgentRole::User && m.created_at_ms <= run_started_ms + 5_000)
        })
        .and_then(extract_message_text)
        .map(|s| truncate_chars(&s, PROMPT_PREVIEW_MAX_CHARS));

    let reasoning_preview = (!reasoning_chunks.is_empty())
        .then(|| truncate_chars(&reasoning_chunks.join("\n\n"), REASONING_PREVIEW_MAX_CHARS));
    let full_answer = answer_chunks
        .last()
        .map(|s| truncate_chars(s, REPORT_PREVIEW_MAX_CHARS));

    (user_prompt, reasoning_preview, full_answer)
}

fn extract_message_text(msg: &AgentMessage) -> Option<String> {
    let mut out = String::new();
    for part in &msg.parts {
        if let HubPart::Text { text, .. } = part
            && !text.trim().is_empty()
        {
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(text.trim());
        }
    }
    (!out.is_empty()).then_some(out)
}

pub(super) fn extract_live_reasoning(snap: &LiveRunSnapshot) -> Option<String> {
    let mut out = String::new();
    for part in &snap.parts {
        if let HubPart::Reasoning { text, .. } = part
            && !text.trim().is_empty()
        {
            if !out.is_empty() {
                out.push_str("\n\n");
            }
            out.push_str(text.trim());
        }
    }
    (!out.is_empty()).then(|| truncate_chars(&out, REASONING_PREVIEW_MAX_CHARS))
}

pub(super) fn extract_live_text(snap: &LiveRunSnapshot) -> Option<String> {
    let mut out = String::new();
    for part in &snap.parts {
        if let HubPart::Text { text, .. } = part
            && !text.trim().is_empty()
        {
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(text.trim());
        }
    }
    (!out.is_empty()).then(|| truncate_chars(&out, REPORT_PREVIEW_MAX_CHARS))
}

fn format_args_preview(args: &str) -> Option<String> {
    let trimmed = args.trim();
    if trimmed.is_empty() || trimmed == "{}" {
        return None;
    }
    if let Ok(val) = serde_json::from_str::<serde_json::Value>(trimmed)
        && let Ok(pretty) = serde_json::to_string_pretty(&val)
    {
        return Some(truncate_chars(&pretty, ARGS_PREVIEW_MAX_CHARS));
    }
    Some(truncate_chars(trimmed, ARGS_PREVIEW_MAX_CHARS))
}

fn format_output_preview(raw: &str, class: &str) -> Option<String> {
    let (unwrapped, _) = spanbay_agent_policy::untrusted::strip_external_envelope(raw);
    let (_, body) = spanbay_agent_policy::untrusted::strip_coded_error_prefix(unwrapped.as_ref());
    let trimmed = body.trim();
    if trimmed.is_empty() {
        return None;
    }
    if class == "exec" && trimmed.chars().count() > OUTPUT_PREVIEW_MAX_CHARS {
        let total = trimmed.chars().count();
        let skip = total.saturating_sub(OUTPUT_PREVIEW_MAX_CHARS);
        let tail: String = trimmed.chars().skip(skip).collect();
        return Some(format!("…\n{tail}"));
    }
    Some(truncate_chars(trimmed, OUTPUT_PREVIEW_MAX_CHARS))
}

fn is_parallel_safe_tool(name: &str, class: &str) -> bool {
    if name == TASK {
        return true;
    }
    match class {
        "read" | "spanbay_read" | "network" => true,
        "internal" => matches!(name, "read_output" | "read_attachment" | "read_skill"),
        _ => false,
    }
}

const PENDING_TOOL_RESULT_MARKER: &str = "[interrupted before tool finished]";

pub(super) fn normalize_audit_status(
    state: &str,
    decided_by: Option<&str>,
    placeholder: bool,
) -> &'static str {
    match audit_outcome(state, decided_by, placeholder) {
        AuditOutcome::Ok => "ok",
        AuditOutcome::Interrupted => "interrupted",
        AuditOutcome::Error => "error",
        AuditOutcome::Blocked => "blocked",
        AuditOutcome::Denied => "denied",
        AuditOutcome::Cancelled => "cancelled",
        AuditOutcome::TimedOut => "timed_out",
        AuditOutcome::Expired => "expired",
        AuditOutcome::Superseded => "superseded",
        AuditOutcome::WaitingApproval => "waiting_approval",
        AuditOutcome::Running => "running",
    }
}

pub(super) fn normalize_live_status(
    state: LiveToolState,
    result: Option<ToolCallStatus>,
) -> &'static str {
    if let Some(res) = result {
        return match res {
            ToolCallStatus::Ok => "ok",
            ToolCallStatus::Error => "error",
            ToolCallStatus::Interrupted => "interrupted",
            ToolCallStatus::Denied => "denied",
            ToolCallStatus::Blocked => "blocked",
            ToolCallStatus::Cancelled => "cancelled",
            ToolCallStatus::ApprovalTimedOut => "timed_out",
            ToolCallStatus::Expired => "expired",
            ToolCallStatus::Superseded => "superseded",
        };
    }
    match state {
        LiveToolState::WaitingApproval => "waiting_approval",
        LiveToolState::Done => "ok",
        LiveToolState::StreamingArgs | LiveToolState::Running => "running",
    }
}

fn summarize_args(args: &str) -> String {
    if let Ok(val) = serde_json::from_str::<serde_json::Value>(args)
        && let Some(obj) = val.as_object()
    {
        if let Some(draft) = obj.get("draft").and_then(|v| v.as_object())
            && let Some(url) = draft
                .get("url")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
        {
            let method = draft
                .get("method")
                .and_then(|v| v.as_str())
                .unwrap_or("GET")
                .to_ascii_uppercase();
            return truncate_chars(&format!("{method} {}", url.trim()), SUMMARY_MAX_CHARS);
        }
        for key in [
            "description",
            "cmd",
            "command",
            "path",
            "file_path",
            "request_path",
            "request_id",
            "provider",
            "url",
            "query",
            "pattern",
            "name",
        ] {
            if let Some(s) = obj.get(key).and_then(|v| v.as_str()) {
                return truncate_chars(s.trim(), SUMMARY_MAX_CHARS);
            }
        }
    }
    truncate_chars(args.trim(), SUMMARY_MAX_CHARS)
}

fn truncate_chars(s: &str, max: usize) -> String {
    let mut chars = s.chars();
    let head: String = chars.by_ref().take(max).collect();
    if chars.next().is_some() {
        format!("{head}…")
    } else {
        head
    }
}

fn record_to_step(
    rec: &AgentToolCallRecord,
    outputs: &HashMap<String, String>,
    changes: &HashMap<String, FileChange>,
    is_live: bool,
) -> TopologyToolStep {
    let duration_ms = match (rec.started_ms, rec.ended_ms) {
        (Some(s), Some(e)) if e >= s => Some((e - s) as u64),
        _ => None,
    };
    let fc = changes.get(&rec.call_id);
    let raw_out = outputs.get(&rec.call_id);
    let has_placeholder = raw_out.is_some_and(|s| s.trim() == PENDING_TOOL_RESULT_MARKER);
    let placeholder = if is_live {
        has_placeholder && rec.state == "output-error"
    } else {
        has_placeholder
            || !matches!(
                rec.state.as_str(),
                "output-available"
                    | "output-error"
                    | "output-denied"
                    | "output-cancelled"
                    | "approval-timed-out"
                    | "approval-expired"
                    | "output-superseded"
            )
    };
    TopologyToolStep {
        call_id: rec.call_id.clone(),
        name: rec.name.clone(),
        class: rec.class.clone(),
        summary: summarize_args(&rec.args_json),
        status: normalize_audit_status(&rec.state, rec.decided_by.as_deref(), placeholder)
            .to_owned(),
        started_ms: rec.started_ms.or(rec.requested_ms),
        ended_ms: rec.ended_ms,
        duration_ms,
        exit_code: rec.exit_code,
        parallel_safe: is_parallel_safe_tool(&rec.name, &rec.class),
        args_preview: format_args_preview(&rec.args_json),
        output_preview: raw_out
            .filter(|_| !has_placeholder)
            .and_then(|s| format_output_preview(s, &rec.class)),
        risk: (!rec.risk.trim().is_empty()).then(|| rec.risk.clone()),
        decision: rec.decision.clone(),
        decided_by: rec.decided_by.clone(),
        output_bytes: rec.output_bytes,
        truncated: rec.truncated || rec.spill_ref.is_some(),
        file_change_id: fc.map(|c| c.id.clone()),
        file_path: fc.map(|c| c.path.clone()),
        file_added: fc.map_or(0, |c| c.added),
        file_removed: fc.map_or(0, |c| c.removed),
    }
}

fn merge_tool_steps(
    stored: &[AgentToolCallRecord],
    live: Option<&LiveRunSnapshot>,
    outputs: &HashMap<String, String>,
    changes: &HashMap<String, FileChange>,
) -> Vec<ParentCallItem> {
    let is_live = live.is_some();
    let mut steps: Vec<ParentCallItem> = stored
        .iter()
        .map(|rec| ParentCallItem {
            message_id: rec.message_id.clone(),
            step: record_to_step(rec, outputs, changes, is_live),
        })
        .collect();
    let mut seen: HashMap<String, usize> = steps
        .iter()
        .enumerate()
        .map(|(i, item)| (item.step.call_id.clone(), i))
        .collect();
    if let Some(snap) = live {
        let mut live_args: HashMap<&str, &str> = HashMap::new();
        for part in &snap.parts {
            if let HubPart::ToolCall { id, arguments, .. } = part {
                live_args.insert(id.as_str(), arguments.as_str());
            }
        }
        for tc in &snap.tools {
            // Skip synthetic child approval mirror rows attached to parent snapshot.
            if tc.child_run_id.is_some() && tc.approval.is_some() && tc.name != TASK {
                continue;
            }
            if let Some(&idx) = seen.get(&tc.call_id) {
                let step = &mut steps[idx].step;
                if matches!(step.status.as_str(), "running" | "waiting_approval") {
                    step.status =
                        normalize_live_status(tc.state, tc.result.as_ref().map(|r| r.status))
                            .to_owned();
                    if step.duration_ms.is_none() {
                        step.duration_ms = tc.result.as_ref().map(|r| r.duration_ms);
                    }
                }
                continue;
            }
            seen.insert(tc.call_id.clone(), steps.len());
            let args = live_args.get(tc.call_id.as_str()).copied().unwrap_or("");
            let class = if tc.name == TASK { "internal" } else { "tool" };
            let out_prev = outputs
                .get(&tc.call_id)
                .and_then(|s| format_output_preview(s, class))
                .or_else(|| {
                    tc.result
                        .as_ref()
                        .and_then(|r| format_output_preview(&r.summary, class))
                });
            let fc = changes.get(&tc.call_id);
            steps.push(ParentCallItem {
                message_id: None,
                step: TopologyToolStep {
                    call_id: tc.call_id.clone(),
                    name: tc.name.clone(),
                    class: class.to_owned(),
                    summary: summarize_args(args),
                    status: normalize_live_status(tc.state, tc.result.as_ref().map(|r| r.status))
                        .to_owned(),
                    started_ms: None,
                    ended_ms: None,
                    duration_ms: tc.result.as_ref().map(|r| r.duration_ms),
                    exit_code: None,
                    parallel_safe: is_parallel_safe_tool(&tc.name, class),
                    args_preview: format_args_preview(args),
                    output_preview: out_prev,
                    file_change_id: fc.map(|c| c.id.clone()),
                    file_path: fc.map(|c| c.path.clone()),
                    file_added: fc.map_or(0, |c| c.added),
                    file_removed: fc.map_or(0, |c| c.removed),
                    ..TopologyToolStep::default()
                },
            });
        }
    }
    steps
}

struct ParentCallItem {
    message_id: Option<String>,
    step: TopologyToolStep,
}

/// Groups parent tool calls into deterministic serial waves and parallel fan-out batches.
pub(super) fn build_execution_waves(
    stored: &[AgentToolCallRecord],
    live: Option<&LiveRunSnapshot>,
    outputs: &HashMap<String, String>,
    changes: &HashMap<String, FileChange>,
    subagents_by_call: &mut HashMap<String, TopologySubagent>,
    mut orphan_subagents: Vec<TopologySubagent>,
) -> Vec<ExecutionWave> {
    let items = merge_tool_steps(stored, live, outputs, changes);

    let mut waves = Vec::new();
    let mut wave_index = 0u32;
    let mut idx = 0usize;

    while idx < items.len() {
        let msg_id = items[idx].message_id.clone();

        // 1. Consecutive `task` calls in the same assistant turn -> Parallel or Single subagent wave.
        if items[idx].step.name == TASK && subagents_by_call.contains_key(&items[idx].step.call_id)
        {
            let mut batch: Vec<TopologySubagent> = Vec::new();
            while idx < items.len()
                && items[idx].message_id == msg_id
                && items[idx].step.name == TASK
                && let Some(sub) = subagents_by_call.remove(&items[idx].step.call_id)
            {
                batch.push(sub);
                idx += 1;
            }
            if !batch.is_empty() {
                wave_index += 1;
                let (started_ms, ended_ms) = subagent_wave_span(&batch);
                if batch.len() >= 2 {
                    waves.push(ExecutionWave::ParallelSubagents {
                        wave_index,
                        started_ms,
                        ended_ms,
                        subagents: batch,
                    });
                } else if let Some(sub) = batch.into_iter().next() {
                    waves.push(ExecutionWave::SingleSubagent {
                        wave_index,
                        started_ms,
                        ended_ms,
                        subagent: Box::new(sub),
                    });
                }
                continue;
            }
        }

        // 2. Consecutive parallel-safe non-task calls in the same turn -> Parallel or Serial tool wave.
        if items[idx].step.parallel_safe && items[idx].step.name != TASK {
            let mut tools = Vec::new();
            while idx < items.len()
                && items[idx].message_id == msg_id
                && items[idx].step.parallel_safe
                && items[idx].step.name != TASK
            {
                tools.push(items[idx].step.clone());
                idx += 1;
            }
            wave_index += 1;
            let (started_ms, ended_ms) = tool_wave_span(&tools);
            if tools.len() >= 2 {
                waves.push(ExecutionWave::ParallelTools {
                    wave_index,
                    started_ms,
                    ended_ms,
                    tools,
                });
            } else if let Some(tool) = tools.into_iter().next() {
                waves.push(ExecutionWave::SerialTool {
                    wave_index,
                    started_ms,
                    ended_ms,
                    tool: Box::new(tool),
                });
            }
            continue;
        }

        // 3. Single serial barrier step (or a `task` call that failed validation before spawning a child).
        let tool = items[idx].step.clone();
        idx += 1;
        wave_index += 1;
        let started_ms = tool.started_ms;
        let ended_ms = tool.ended_ms;
        waves.push(ExecutionWave::SerialTool {
            wave_index,
            started_ms,
            ended_ms,
            tool: Box::new(tool),
        });
    }

    // Any remaining unmatched sub-agents (e.g. brand-new live child before parent call audit flush).
    orphan_subagents.extend(subagents_by_call.drain().map(|(_, s)| s));
    orphan_subagents.sort_by_key(|s| (s.run.started_at_ms, s.run.run_id.clone()));
    if !orphan_subagents.is_empty() {
        wave_index += 1;
        let (started_ms, ended_ms) = subagent_wave_span(&orphan_subagents);
        if orphan_subagents.len() >= 2 {
            waves.push(ExecutionWave::ParallelSubagents {
                wave_index,
                started_ms,
                ended_ms,
                subagents: orphan_subagents,
            });
        } else if let Some(sub) = orphan_subagents.into_iter().next() {
            waves.push(ExecutionWave::SingleSubagent {
                wave_index,
                started_ms,
                ended_ms,
                subagent: Box::new(sub),
            });
        }
    }

    waves
}

fn subagent_wave_span(subs: &[TopologySubagent]) -> (Option<i64>, Option<i64>) {
    let start = subs.iter().map(|s| s.run.started_at_ms).min();
    let any_active = subs.iter().any(|s| s.run.status.is_active());
    let end = if any_active {
        None
    } else {
        subs.iter().filter_map(|s| s.run.finished_at_ms).max()
    };
    (start, end)
}

fn tool_wave_span(tools: &[TopologyToolStep]) -> (Option<i64>, Option<i64>) {
    let start = tools.iter().filter_map(|t| t.started_ms).min();
    let any_active = tools
        .iter()
        .any(|t| matches!(t.status.as_str(), "running" | "waiting_approval"));
    let end = if any_active {
        None
    } else {
        tools.iter().filter_map(|t| t.ended_ms).max()
    };
    (start, end)
}
