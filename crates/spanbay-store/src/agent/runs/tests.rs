//! Run rows: insert, the columns an update never changes, the active filter and restart
//! recovery.

use super::*;
use crate::agent::test_support::*;
use crate::{agent, write};

#[test]
fn runs_lifecycle_filtering_and_restart_recovery() {
    let store = Db::open_in_memory().unwrap().conn().unwrap();
    write(&store, |tx| agent::save_agent_session(tx, &session("a", 1))).unwrap();
    write(&store, |tx| agent::save_agent_session(tx, &session("b", 1))).unwrap();
    assert!(
        write(&store, |tx| agent::insert_agent_run(
            tx,
            &run("r", "ghost", AgentRunStatus::Queued, 1)
        ))
        .is_err()
    );

    let mut parent = run("parent", "a", AgentRunStatus::Running, 100);
    write(&store, |tx| agent::insert_agent_run(tx, &parent)).unwrap();
    assert!(agent::has_active_agent_run(&store, "a").unwrap());
    assert!(!agent::has_active_agent_run(&store, "b").unwrap());

    let mut child = run("child", "a", AgentRunStatus::WaitingApproval, 200);
    child.kind = AgentRunKind::Subagent;
    child.parent_run_id = Some("parent".to_owned());
    child.parent_call_id = Some("call-9".to_owned());
    child.target = Some(AgentTarget::Named {
        name: "fast".to_owned(),
    });
    child.role = Some(spanbay_model::agent::SubagentRole::Fast);
    child.cost_currency = Some("USD".to_owned());
    write(&store, |tx| agent::insert_agent_run(tx, &child)).unwrap();
    assert_eq!(
        agent::get_agent_run(&store, "child").unwrap(),
        Some(child.clone())
    );

    // Identity columns are immutable on update
    parent.status = AgentRunStatus::Completed;
    parent.finished_at_ms = Some(150);
    let mut moved = parent.clone();
    moved.session_id = "b".to_owned();
    moved.kind = AgentRunKind::Background;
    assert!(write(&store, |tx| agent::update_agent_run(tx, &moved)).unwrap());
    let loaded = agent::get_agent_run(&store, "parent").unwrap().unwrap();
    assert_eq!(
        (loaded.session_id.as_str(), loaded.kind, loaded.status),
        ("a", AgentRunKind::Main, AgentRunStatus::Completed)
    );

    assert_eq!(
        agent::list_agent_runs(&store, Some("a"), true, 10)
            .unwrap()
            .into_iter()
            .map(|r| r.run_id)
            .collect::<Vec<_>>(),
        ["child"]
    );
    assert_eq!(
        write(&store, |tx| agent::interrupt_unfinished_agent_runs(tx, 500)).unwrap(),
        1
    );
    let interrupted = agent::get_agent_run(&store, "child").unwrap().unwrap();
    assert_eq!(
        (interrupted.status, interrupted.stop_reason.as_deref()),
        (AgentRunStatus::Interrupted, Some("interrupted"))
    );
}

#[test]
fn restart_recovery_and_activity_queries_agree_for_all_run_statuses() {
    let store = Db::open_in_memory().unwrap().conn().unwrap();
    write(&store, |tx| agent::save_agent_session(tx, &session("s", 1))).unwrap();
    let statuses = [
        AgentRunStatus::Queued,
        AgentRunStatus::Running,
        AgentRunStatus::WaitingApproval,
        AgentRunStatus::Completed,
        AgentRunStatus::Failed,
        AgentRunStatus::Cancelled,
        AgentRunStatus::Interrupted,
    ];
    for status in statuses {
        write(&store, |tx| {
            agent::insert_agent_run(tx, &run(status.as_str(), "s", status, 1))
        })
        .unwrap();
    }
    let mut active: Vec<_> = agent::list_agent_runs(&store, None, true, 100)
        .unwrap()
        .into_iter()
        .map(|r| r.run_id)
        .collect();
    let mut expected: Vec<_> = statuses
        .iter()
        .filter(|s| s.is_active())
        .map(|s| s.as_str().to_owned())
        .collect();
    active.sort();
    expected.sort();
    assert_eq!(active, expected);
    assert_eq!(
        write(&store, |tx| agent::interrupt_unfinished_agent_runs(tx, 500)).unwrap(),
        3
    );
    let interrupted = agent::get_agent_run(&store, "running").unwrap().unwrap();
    assert_eq!(
        (
            interrupted.status,
            interrupted.finished_at_ms,
            interrupted.error.as_deref()
        ),
        (
            AgentRunStatus::Interrupted,
            Some(500),
            Some("application restarted")
        )
    );
    assert_eq!(
        agent::get_agent_run(&store, "completed")
            .unwrap()
            .unwrap()
            .finished_at_ms,
        None
    );
    assert_eq!(
        write(&store, |tx| agent::interrupt_unfinished_agent_runs(tx, 600)).unwrap(),
        0
    );
}

#[test]
fn a_background_run_alone_does_not_make_the_chat_busy() {
    let store = store_with(&["a"]);
    let mut root = run("root", "a", AgentRunStatus::Running, 1);
    root.kind = AgentRunKind::Background;
    write(&store, |tx| agent::insert_agent_run(tx, &root)).unwrap();
    assert!(!agent::has_active_agent_run(&store, "a").unwrap());
    write(&store, |tx| {
        agent::insert_agent_run(tx, &run("main", "a", AgentRunStatus::Running, 2))
    })
    .unwrap();
    assert!(agent::has_active_agent_run(&store, "a").unwrap());
}
