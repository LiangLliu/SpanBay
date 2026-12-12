//! OS notifications while the main window is away from focus, decoupled from any GUI framework.
//!
//! Preserves the privacy invariant: titles name only category + chat name, and bodies name only
//! tool category + risk level — never commands, paths, or arguments.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use spanbay_core::{
    agent::attention::{AgentAttention, GateSignal, PendingApprovalSummary},
    app::{
        AppState, agent_attention_subscribe_impl, agent_session_title_impl, set_window_focused,
        window_focused,
    },
    logging::{LogLevel, log_line},
    model::{
        agent::AgentRunStatus,
        events::Sequenced,
        settings::{Language, NotifyWhenAway},
    },
};

use crate::i18n::tr;
use crate::runtime::DesktopRuntime;
use crate::services::ports::HostWindow;

const COALESCE_MS: u128 = 30_000;
const MAX_AWAITED: usize = 8;

static AWAITED: AtomicUsize = AtomicUsize::new(0);

struct NotificationSlot(&'static AtomicUsize);

impl NotificationSlot {
    fn acquire(counter: &'static AtomicUsize, limit: usize) -> Option<Self> {
        counter
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |n| {
                (n < limit).then_some(n + 1)
            })
            .ok()
            .map(|_| Self(counter))
    }
}

impl Drop for NotificationSlot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AlertKind {
    Approval { tool: ToolKind, risk: Risk },
    Plan,
    Question,
    Cost,
    Finished { failed: bool },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolKind {
    Command,
    Files,
    Network,
    Mcp,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Risk {
    Low,
    Medium,
    High,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Alert {
    pub session_id: String,
    pub kind: AlertKind,
}

fn tool_kind(tool: &str) -> ToolKind {
    match tool {
        t if t.starts_with("shell") => ToolKind::Command,
        "write_file" | "edit_file" | "delete_file" | "move_file" => ToolKind::Files,
        t if t.starts_with("mcp__") => ToolKind::Mcp,
        "fetch_url" | "web_search" | "send_request" => ToolKind::Network,
        _ => ToolKind::Other,
    }
}

fn risk(approval: &PendingApprovalSummary) -> Risk {
    match approval.risk.as_str() {
        "low" => Risk::Low,
        "high" => Risk::High,
        _ => Risk::Medium,
    }
}

/// Computes the notifications to raise for one snapshot (at most one per chat).
#[must_use]
pub fn plan(
    next: &AgentAttention,
    previous: Option<&AgentAttention>,
    focused: bool,
    mode: NotifyWhenAway,
) -> Vec<Alert> {
    let Some(previous) = previous else {
        return Vec::new();
    };
    if focused || mode == NotifyWhenAway::Off {
        return Vec::new();
    }
    let mut alerts: Vec<Alert> = Vec::new();
    let mut push = |session_id: &str, kind: AlertKind| {
        if !alerts.iter().any(|a| a.session_id == session_id) {
            alerts.push(Alert {
                session_id: session_id.to_owned(),
                kind,
            });
        }
    };
    for approval in next.approvals_since(previous) {
        let kind = AlertKind::Approval {
            tool: tool_kind(&approval.tool),
            risk: risk(approval),
        };
        push(&approval.session_id, kind);
    }
    for (session_id, signal) in next.gates_since(previous) {
        let kind = match signal {
            GateSignal::Plan => AlertKind::Plan,
            GateSignal::Question => AlertKind::Question,
            GateSignal::Cost => AlertKind::Cost,
        };
        push(session_id, kind);
    }
    if mode == NotifyWhenAway::GatesAndFinished {
        for run in next.long_runs_ended_since(previous) {
            let failed = run.status == AgentRunStatus::Failed;
            push(&run.session_id, AlertKind::Finished { failed });
        }
    }
    alerts
}

/// Reserves notification slots and records a chat's cooldown only after a successful spawn.
fn spawn_alerts(
    alerts: Vec<Alert>,
    sent: &mut HashMap<String, Instant>,
    now: Instant,
    counter: &'static AtomicUsize,
    mut spawn: impl FnMut(Alert, NotificationSlot) -> std::io::Result<()>,
) {
    sent.retain(|_, at| now.duration_since(*at).as_millis() < COALESCE_MS);
    for alert in alerts {
        if sent.contains_key(&alert.session_id) {
            continue;
        }
        let Some(slot) = NotificationSlot::acquire(counter, MAX_AWAITED) else {
            continue;
        };
        let session_id = alert.session_id.clone();
        match spawn(alert, slot) {
            Ok(()) => {
                sent.insert(session_id, now);
            }
            Err(error) => log_line(
                LogLevel::Warn,
                "notify",
                &format!("notification not shown: {error}"),
            ),
        }
    }
}

/// Formats `(title, body)` carrying only categories and chat name (never commands or paths).
#[must_use]
pub fn format_text(kind: &AlertKind, chat: &str, language: Language) -> (String, String) {
    let sh = tr(language).shell();
    match kind {
        AlertKind::Approval { tool, risk } => {
            let tool = match tool {
                ToolKind::Command => sh.notify_tool_command(),
                ToolKind::Files => sh.notify_tool_files(),
                ToolKind::Network => sh.notify_tool_network(),
                ToolKind::Mcp => sh.notify_tool_mcp(),
                ToolKind::Other => sh.notify_tool_other(),
            };
            let risk = match risk {
                Risk::Low => sh.notify_risk_low(),
                Risk::Medium => sh.notify_risk_medium(),
                Risk::High => sh.notify_risk_high(),
            };
            (
                sh.notify_approval_title(chat),
                sh.notify_approval_body(tool, risk),
            )
        }
        AlertKind::Plan => (sh.notify_plan_title(chat), sh.notify_plan_body().to_owned()),
        AlertKind::Question => (
            sh.notify_question_title(chat),
            sh.notify_question_body().to_owned(),
        ),
        AlertKind::Cost => (sh.notify_cost_title(chat), sh.notify_cost_body().to_owned()),
        AlertKind::Finished { failed } => (
            sh.notify_finished_title(chat),
            if *failed {
                sh.notify_finished_failed()
            } else {
                sh.notify_finished_completed()
            }
            .to_owned(),
        ),
    }
}

struct NotifySink {
    state: AppState,
    window: Arc<dyn HostWindow>,
    previous: Option<AgentAttention>,
    sent: HashMap<String, Instant>,
}

impl NotifySink {
    fn handle(&mut self, event: Sequenced<AgentAttention>) {
        let next = event.event;
        let focused = window_focused(&self.state);
        let mode = self.state.settings().general.notify_when_away;
        let alerts = plan(&next, self.previous.as_ref(), focused, mode);
        self.previous = Some(next);
        spawn_alerts(
            alerts,
            &mut self.sent,
            Instant::now(),
            &AWAITED,
            |alert, slot| {
                let app_state = self.state.clone();
                let window = Arc::clone(&self.window);
                std::thread::Builder::new()
                    .name("spanbay-notify".to_owned())
                    .spawn(move || {
                        let _slot = slot;
                        deliver(&app_state, &window, &alert);
                    })
                    .map(drop)
            },
        );
    }
}

fn deliver(state: &AppState, window: &Arc<dyn HostWindow>, alert: &Alert) {
    let language = crate::i18n::resolve_language(state.settings().general.language);
    let chat = agent_session_title_impl(state, &alert.session_id)
        .filter(|title| !title.trim().is_empty())
        .unwrap_or_else(|| "SpanBay".to_owned());
    let (title, body) = format_text(&alert.kind, &chat, language);
    let mut notification = notify_rust::Notification::new();
    notification.summary(&title).body(&body);
    #[cfg(not(target_os = "macos"))]
    notification.action("default", "");
    let handle = match notification.show() {
        Ok(handle) => handle,
        Err(error) => {
            log_line(
                LogLevel::Warn,
                "notify",
                &format!("notification not shown: {error}"),
            );
            return;
        }
    };
    handle.wait_for_action(|action| {
        if action == "default" {
            window.show_and_focus();
            window.request_open_chat(&alert.session_id);
        }
    });
}

/// Subscribes OS away-from-window notifications to the core attention feed. Never fatal.
pub fn start_notifications(
    runtime: &DesktopRuntime,
    window: Arc<dyn HostWindow>,
    bundle_identifier: &str,
) {
    #[cfg(target_os = "macos")]
    {
        let id = if cfg!(debug_assertions) {
            "com.apple.Terminal"
        } else {
            bundle_identifier
        };
        let _ = notify_rust::set_application(id);
    }
    #[cfg(not(target_os = "macos"))]
    let _ = bundle_identifier;

    set_window_focused(runtime.state(), window.is_focused());
    let state = runtime.state_cloned();
    runtime.spawn_async(async move {
        let (channel, mut events) =
            crate::streams::ChannelSink::<Sequenced<AgentAttention>>::unbounded_pair();
        if let Err(error) = agent_attention_subscribe_impl(&state, None, Arc::new(channel)) {
            log_line(
                LogLevel::Error,
                "notify",
                &format!("notifications did not start: {}", error.message()),
            );
            return;
        }
        let mut sink = NotifySink {
            state,
            window,
            previous: None,
            sent: HashMap::new(),
        };
        while let Some(event) = events.recv().await {
            sink.handle(event);
        }
    });
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn notification_slots_are_bounded_and_released_on_unwind() {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let slot = NotificationSlot::acquire(&COUNTER, 1).unwrap();
        assert!(NotificationSlot::acquire(&COUNTER, 1).is_none());
        let _ = std::panic::catch_unwind(|| {
            let _slot = slot;
            panic!("simulated notification failure");
        });
        assert_eq!(COUNTER.load(Ordering::SeqCst), 0);
        assert!(NotificationSlot::acquire(&COUNTER, 1).is_some());
    }

    fn approval(session: &str, call: &str) -> PendingApprovalSummary {
        PendingApprovalSummary {
            run_id: format!("run_{session}"),
            session_id: session.into(),
            call_id: call.into(),
            tool: "shell".into(),
            reason: String::new(),
            preview: None,
            requested_ms: 1,
            risk: "medium".into(),
            summary: "Run: rm -rf ./build".into(),
            full_text: Some("rm -rf ./build".into()),
            card: None,
        }
    }

    #[test]
    fn notification_text_never_leaks_command_or_paths() {
        let after =
            AgentAttention::assemble(vec![approval("chat_a", "c1")], Vec::new(), 1, 0, Vec::new());
        let alerts = plan(
            &after,
            Some(&AgentAttention::default()),
            false,
            NotifyWhenAway::Gates,
        );
        assert_eq!(alerts.len(), 1);
        for lang in [Language::ZhCn, Language::En] {
            let (title, body) = format_text(&alerts[0].kind, "排查 402", lang);
            assert!(!title.contains("rm -rf") && !body.contains("rm -rf"));
            assert!(!title.contains("./build") && !body.contains("./build"));
        }
    }

    #[test]
    fn notifications_only_coalesce_after_successful_spawns() {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let mut sent = HashMap::new();
        let start = Instant::now();
        let alert = |s: &str| Alert {
            session_id: s.into(),
            kind: AlertKind::Finished { failed: false },
        };
        let slots: Vec<_> = (0..MAX_AWAITED)
            .map(|_| NotificationSlot::acquire(&COUNTER, MAX_AWAITED).unwrap())
            .collect();
        let mut shown = Vec::new();
        spawn_alerts(vec![alert("a")], &mut sent, start, &COUNTER, |alert, _| {
            shown.push(alert.session_id);
            Ok(())
        });
        assert!(shown.is_empty() && sent.is_empty());
        drop(slots);

        spawn_alerts(vec![alert("a")], &mut sent, start, &COUNTER, |_, _| {
            Err(std::io::Error::other("thread spawn failed"))
        });
        assert!(sent.is_empty());
        let mut spawn = |alert: Alert, _slot| {
            shown.push(alert.session_id);
            Ok(())
        };
        spawn_alerts(vec![alert("a")], &mut sent, start, &COUNTER, &mut spawn);
        spawn_alerts(
            vec![alert("a"), alert("b")],
            &mut sent,
            start + Duration::from_secs(29),
            &COUNTER,
            &mut spawn,
        );
        spawn_alerts(
            vec![alert("a")],
            &mut sent,
            start + Duration::from_secs(30),
            &COUNTER,
            &mut spawn,
        );
        assert_eq!(shown, ["a", "b", "a"]);
        assert_eq!(COUNTER.load(Ordering::SeqCst), 0);
    }
}
