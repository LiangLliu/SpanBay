//! Session rows: round trip, what a settings save leaves alone, Plan mode, the tombstone and
//! purge, Full access at start-up and the one-time notice, the filtered, paged list, the stop
//! reason of a message and the SpanBay binding.

use super::*;
use crate::StorageError;
use crate::agent::SpanBayBinding;
use crate::agent::test_support::*;
use crate::{agent, workspace, write};
use spanbay_model::agent::{AgentStopReason, AgentTodoItem, AgentTodoStatus, ReasoningEffort};

#[test]
fn sessions_round_trip_preserve_runtime_columns_and_validate_modes() {
    let store = Db::open_in_memory().unwrap().conn().unwrap();
    write(&store, |tx| {
        agent::save_agent_session(tx, &session("parent", 1))
    })
    .unwrap();
    let mut saved = session("s1", 10);
    saved.workspace_dir = Some("/work/dir".to_owned());
    saved.permission_mode = ToolApproval::AutoAll;
    saved.reasoning_effort = Some(ReasoningEffort::High);
    saved.disabled_tools = vec!["shell".to_owned()];
    saved.disabled_skills = vec!["pdf".to_owned()];
    saved.web_enabled = true;
    saved.title_locked = true;
    saved.pinned_at_ms = Some(11);
    saved.archived_at_ms = Some(12);
    saved.forked_from = Some("origin".to_owned());
    saved.forked_from_message_id = Some("m7".to_owned());
    saved.parent_session_id = Some("parent".to_owned());
    saved.parent_run_id = Some("r1".to_owned());
    saved.todos = vec![AgentTodoItem {
        id: "t1".to_owned(),
        content: "write".to_owned(),
        status: AgentTodoStatus::InProgress,
        ..AgentTodoItem::default()
    }];
    saved.total_usage = HubUsage {
        input_tokens: Some(5),
        ..HubUsage::default()
    };
    saved.total_cost_micro_usd = 99;
    saved.last_context_tokens = 1234;
    saved.instructions = Some("Answer in French.".to_owned());
    write(&store, |tx| agent::save_agent_session(tx, &saved)).unwrap();
    assert_eq!(
        agent::get_agent_session(&store, "s1").unwrap(),
        Some(saved.clone())
    );
    assert_eq!(agent::get_agent_session(&store, "nope").unwrap(), None);

    // Todos and usage rollup update without overwriting conversation timestamp or wrapping
    let todos = [AgentTodoItem {
        id: "t2".to_owned(),
        content: "done".to_owned(),
        status: AgentTodoStatus::Completed,
        ..AgentTodoItem::default()
    }];
    assert!(write(&store, |tx| agent::save_session_todos(tx, "s1", &todos)).unwrap());
    assert!(!write(&store, |tx| agent::save_session_todos(tx, "ghost", &todos)).unwrap());
    assert!(
        write(&store, |tx| agent::add_session_usage(
            tx,
            "s1",
            &HubUsage {
                input_tokens: Some(u64::MAX),
                output_tokens: Some(3),
                ..HubUsage::default()
            },
            i64::MAX,
            50,
        ))
        .unwrap()
    );
    assert!(
        !write(&store, |tx| agent::add_session_usage(
            tx,
            "ghost",
            &HubUsage::default(),
            1,
            1
        ))
        .unwrap()
    );
    write(&store, |tx| {
        agent::append_agent_message(tx, &message("s1", "m1", "hello", 5))
    })
    .unwrap();
    assert!(write(&store, |tx| agent::soft_delete_session(tx, "s1", 77)).unwrap());

    // Settings save preserves todos, usage, head, lineage, creation time, and tombstone
    let mut renamed = saved;
    renamed.title = "Renamed".to_owned();
    renamed.target = None;
    renamed.workspace_dir = None;
    renamed.permission_mode = ToolApproval::Ask;
    renamed.reasoning_effort = None;
    renamed.disabled_tools.clear();
    renamed.web_enabled = false;
    renamed.pinned_at_ms = None;
    renamed.archived_at_ms = None;
    renamed.instructions = None;
    renamed.forked_from = Some("elsewhere".to_owned());
    renamed.head_message_id = Some("ghost".to_owned());
    renamed.deleted_at_ms = None;
    renamed.created_at_ms = 999;
    renamed.updated_at_ms = 20;
    write(&store, |tx| agent::save_agent_session(tx, &renamed)).unwrap();

    let loaded = agent::get_agent_session(&store, "s1").unwrap().unwrap();
    assert_eq!(
        (
            loaded.title.as_str(),
            loaded.created_at_ms,
            loaded.instructions
        ),
        ("Renamed", 1, None)
    );
    assert_eq!(loaded.todos, todos);
    assert_eq!(
        (
            loaded.total_usage.input_tokens,
            loaded.total_usage.output_tokens
        ),
        (Some(u64::MAX), Some(3))
    );
    assert_eq!(
        (loaded.total_cost_micro_usd, loaded.last_context_tokens),
        (i64::MAX, 50)
    );
    assert_eq!(loaded.forked_from.as_deref(), Some("origin"));
    assert_eq!(loaded.head_message_id.as_deref(), Some("m1"));
    assert_eq!(loaded.deleted_at_ms, Some(77));

    store
        .execute(
            "UPDATE agent_sessions SET permission_mode = 'yolo' WHERE id = 's1'",
            [],
        )
        .unwrap();
    assert!(matches!(
        agent::get_agent_session(&store, "s1"),
        Err(StorageError::InvalidStoredValue {
            column: "permission_mode",
            ..
        })
    ));
}

#[test]
fn plan_mode_survives_a_session_save_and_a_fork_starts_outside_it() {
    let store = Db::open_in_memory().unwrap().conn().unwrap();
    write(&store, |tx| {
        agent::save_agent_session(tx, &session("s1", 1))
    })
    .unwrap();
    assert!(write(&store, |tx| agent::set_session_plan_mode(tx, "s1", true)).unwrap());
    assert!(
        !write(&store, |tx| agent::set_session_plan_mode(
            tx, "missing", true
        ))
        .unwrap()
    );
    // Saving the row again (a title or mode change) keeps the switch.
    write(&store, |tx| {
        agent::save_agent_session(tx, &session("s1", 2))
    })
    .unwrap();
    let mut fork = session("s2", 3);
    fork.forked_from = Some("s1".to_owned());
    write(&store, |tx| agent::save_agent_session(tx, &fork)).unwrap();
    assert_eq!(agent::plan_mode_sessions(&store).unwrap(), ["s1"]);
    write(&store, |tx| agent::soft_delete_session(tx, "s1", 4)).unwrap();
    assert!(agent::plan_mode_sessions(&store).unwrap().is_empty());
    write(&store, |tx| agent::restore_session(tx, "s1")).unwrap();
    write(&store, |tx| agent::set_session_plan_mode(tx, "s1", false)).unwrap();
    assert!(agent::plan_mode_sessions(&store).unwrap().is_empty());
}

#[test]
fn session_tombstone_restore_and_purge_cascades() {
    let store = Db::open_in_memory().unwrap().conn().unwrap();
    write(&store, |tx| {
        agent::save_agent_session(tx, &session("parent", 3))
    })
    .unwrap();
    let mut child = session("child", 2);
    child.parent_session_id = Some("parent".to_owned());
    write(&store, |tx| agent::save_agent_session(tx, &child)).unwrap();
    let mut earlier = session("earlier", 1);
    earlier.parent_session_id = Some("parent".to_owned());
    write(&store, |tx| agent::save_agent_session(tx, &earlier)).unwrap();
    assert!(write(&store, |tx| agent::soft_delete_session(tx, "earlier", 50)).unwrap());
    write(&store, |tx| {
        agent::save_agent_session(tx, &session("other", 1))
    })
    .unwrap();

    assert!(write(&store, |tx| agent::soft_delete_session(tx, "parent", 100)).unwrap());
    assert!(!write(&store, |tx| agent::soft_delete_session(tx, "parent", 200)).unwrap());
    assert!(!write(&store, |tx| agent::soft_delete_session(tx, "ghost", 200)).unwrap());
    let get_del = |id: &str| {
        agent::get_agent_session(&store, id)
            .unwrap()
            .unwrap()
            .deleted_at_ms
    };
    assert_eq!(
        (get_del("parent"), get_del("child"), get_del("earlier")),
        (Some(100), Some(100), Some(50))
    );

    assert!(write(&store, |tx| agent::restore_session(tx, "parent")).unwrap());
    assert!(!write(&store, |tx| agent::restore_session(tx, "parent")).unwrap());
    assert_eq!(
        (get_del("parent"), get_del("child"), get_del("earlier")),
        (None, None, Some(50))
    );

    // Populate child tables on "other" and verify cascade on purge
    add_attachment(&store, "att", "pic.png");
    write(&store, |tx| {
        agent::append_agent_message(
            tx,
            &with_attachment(message("other", "m-img", "words other", 2), "att"),
        )
    })
    .unwrap();
    write(&store, |tx| {
        agent::insert_agent_run(tx, &run("r-o", "other", AgentRunStatus::Completed, 1))
    })
    .unwrap();
    write(&store, |tx| {
        agent::save_permission_rule(
            tx,
            &PermissionRule {
                session_id: Some("other".to_owned()),
                arg_pattern: Some("rust*".to_owned()),
                ..rule("p-o", "web_search", PermissionAction::Allow)
            },
        )
    })
    .unwrap();
    write(&store, |tx| {
        agent::add_queued_turn(tx, "other", &vec![HubPart::text("later")].into())
    })
    .unwrap()
    .unwrap();
    write(&store, |tx| {
        agent::upsert_tool_call(tx, &tool_call("other", "c1", "r-o"))
    })
    .unwrap();
    write(&store, |tx| {
        agent::insert_file_change(
            tx,
            &change("other", "fc-o", "r-o", FileChangeStatus::Pending),
        )
    })
    .unwrap();

    assert!(write(&store, |tx| agent::soft_delete_session(tx, "other", 300)).unwrap());
    assert!(
        write(&store, |tx| agent::purge_deleted_sessions(tx, 50))
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        write(&store, |tx| agent::purge_deleted_sessions(tx, 51)).unwrap(),
        ["earlier"]
    );
    assert_eq!(
        write(&store, |tx| agent::purge_deleted_sessions(tx, 301)).unwrap(),
        ["other"]
    );
    for table in [
        "agent_messages",
        "agent_runs",
        "agent_permission_rules",
        "agent_queue",
        "agent_tool_calls",
        "agent_file_changes",
        "agent_message_attachments",
        "agent_messages_fts",
    ] {
        assert_eq!(count(&store, table), 0, "{table}");
    }
    assert_eq!(count(&store, "agent_attachments"), 1);
}

#[test]
fn session_list_filters_queries_previews_and_cursor_paging() {
    let store = Db::open_in_memory().unwrap().conn().unwrap();
    let mut plain = session("plain", 100);
    plain.workspace_dir = Some("/w/a".to_owned());
    plain.title = "Quarterly report".to_owned();
    plain.spanbay_workspace_id = Some("ws-1".to_owned());
    let mut pinned_old = session("pinned_old", 10);
    pinned_old.pinned_at_ms = Some(5);
    pinned_old.title = "100% done_ok".to_owned();
    let mut pinned_new = session("pinned_new", 50);
    pinned_new.pinned_at_ms = Some(6);
    let mut archived = session("archived", 200);
    archived.archived_at_ms = Some(7);
    let mut sub = session("sub", 300);
    sub.parent_session_id = Some("plain".to_owned());
    let mut gone = session("gone", 400);
    gone.deleted_at_ms = Some(8);
    for s in [&plain, &pinned_old, &pinned_new, &archived, &sub, &gone] {
        write(&store, |tx| agent::save_agent_session(tx, s)).unwrap();
    }
    write(&store, |tx| {
        agent::insert_agent_run(
            tx,
            &run("live", "pinned_old", AgentRunStatus::WaitingApproval, 1),
        )
    })
    .unwrap();
    write(&store, |tx| {
        agent::append_agent_message(tx, &message("plain", "m1", "the NEEDLE is here", 1))
    })
    .unwrap();
    let long = "é".repeat(300);
    write(&store, |tx| {
        agent::append_agent_message(tx, &assistant("pinned_new", "m2", &long, 2))
    })
    .unwrap();

    let with = |f: AgentSessionFilter| page(&store, &f);
    let def = AgentSessionFilter::default;
    assert_eq!(with(def()), ["pinned_new", "pinned_old", "plain"]);
    assert_eq!(
        with(AgentSessionFilter {
            include_archived: true,
            ..def()
        }),
        ["pinned_new", "pinned_old", "archived", "plain"]
    );
    assert_eq!(
        with(AgentSessionFilter {
            pinned_only: true,
            ..def()
        }),
        ["pinned_new", "pinned_old"]
    );
    assert_eq!(
        with(AgentSessionFilter {
            workspace_dir: Some("/w/a".to_owned()),
            ..def()
        }),
        ["plain"]
    );
    assert_eq!(
        with(AgentSessionFilter {
            only_running: true,
            ..def()
        }),
        ["pinned_old"]
    );
    assert_eq!(
        with(AgentSessionFilter {
            spanbay_workspace_id: Some("ws-1".to_owned()),
            ..def()
        }),
        ["plain"]
    );
    assert_eq!(
        with(AgentSessionFilter {
            no_folder: true,
            ..def()
        }),
        ["pinned_new", "pinned_old"]
    );
    assert_eq!(
        with(AgentSessionFilter {
            deleted_only: true,
            ..def()
        }),
        ["gone"]
    );
    assert_eq!(
        with(AgentSessionFilter {
            parent_session_id: Some("plain".to_owned()),
            ..def()
        }),
        ["sub"]
    );
    assert_eq!(
        with(AgentSessionFilter {
            query: Some("needle".to_owned()),
            ..def()
        }),
        ["plain"]
    );
    assert_eq!(
        with(AgentSessionFilter {
            query: Some("ee".to_owned()),
            ..def()
        }),
        ["plain"]
    );
    assert_eq!(
        with(AgentSessionFilter {
            query: Some("%".to_owned()),
            ..def()
        }),
        ["pinned_old"]
    );

    let summaries = agent::list_agent_sessions(&store, &def(), None, None)
        .unwrap()
        .sessions;
    assert_eq!(summaries[0].preview.chars().count(), 160);

    // Cursor paging and bad cursor rejection
    let p1 = agent::list_agent_sessions(&store, &def(), Some(2), None).unwrap();
    let p2 =
        agent::list_agent_sessions(&store, &def(), Some(2), p1.next_cursor.as_deref()).unwrap();
    assert_eq!(
        (p1.sessions.len(), p2.sessions.len(), p2.next_cursor),
        (2, 1, None)
    );
    assert!(matches!(
        agent::list_agent_sessions(&store, &def(), None, Some("bad")),
        Err(StorageError::InvalidAgentData { .. })
    ));
}

#[test]
fn full_access_ends_at_start_with_a_note_and_other_modes_stay() {
    let store = Db::open_in_memory().unwrap().conn().unwrap();
    let mut full = session("full", 1);
    full.permission_mode = ToolApproval::AutoAll;
    write(&store, |tx| agent::save_agent_session(tx, &full)).unwrap();
    write(&store, |tx| {
        agent::save_agent_session(tx, &session("reads", 1))
    })
    .unwrap();
    assert_eq!(write(&store, agent::end_full_access).unwrap(), 1);
    let ended = agent::get_agent_session(&store, "full").unwrap().unwrap();
    assert_eq!(ended.permission_mode, ToolApproval::AutoReadOnly);
    assert_eq!(ended.notice.as_deref(), Some("full_access_off"));
    let other = agent::get_agent_session(&store, "reads").unwrap().unwrap();
    assert_eq!(other.notice, None);
    assert_eq!(write(&store, agent::end_full_access).unwrap(), 0);
}

#[test]
fn the_list_cursor_round_trips_an_id_that_contains_a_colon() {
    let store = Db::open_in_memory().unwrap().conn().unwrap();
    for (id, updated_at_ms) in [("a:b", 30), ("a:c", 20), ("z", 10)] {
        write(&store, |tx| {
            agent::save_agent_session(tx, &session(id, updated_at_ms))
        })
        .unwrap();
    }
    let filter = AgentSessionFilter::default();

    let mut cursor: Option<String> = None;
    let mut seen = Vec::new();
    loop {
        let page = agent::list_agent_sessions(&store, &filter, Some(1), cursor.as_deref()).unwrap();
        seen.extend(page.sessions.into_iter().map(|s| s.id));
        cursor = page.next_cursor;
        if cursor.is_none() {
            break;
        }
    }
    assert_eq!(seen, ["a:b", "a:c", "z"]);
}

#[test]
fn clearing_a_notice_reports_whether_there_was_one() {
    let store = Db::open_in_memory().unwrap().conn().unwrap();
    let mut full = session("full", 1);
    full.permission_mode = ToolApproval::AutoAll;
    write(&store, |tx| agent::save_agent_session(tx, &full)).unwrap();
    write(&store, agent::end_full_access).unwrap();

    assert!(write(&store, |tx| agent::clear_session_notice(tx, "full")).unwrap());
    assert_eq!(
        agent::get_agent_session(&store, "full")
            .unwrap()
            .unwrap()
            .notice,
        None
    );
    assert!(!write(&store, |tx| agent::clear_session_notice(tx, "full")).unwrap());
    assert!(!write(&store, |tx| agent::clear_session_notice(tx, "ghost")).unwrap());
}

#[test]
fn the_stop_reason_is_recorded_in_the_message_meta() {
    let store = store_with(&["s"]);
    write(&store, |tx| {
        agent::append_agent_message(tx, &assistant("s", "a1", "done", 1))
    })
    .unwrap();

    write(&store, |tx| {
        agent::set_message_stop_reason(tx, "a1", AgentStopReason::MaxIterations)
    })
    .unwrap();
    assert_eq!(
        agent::get_agent_message(&store, "s", "a1")
            .unwrap()
            .unwrap()
            .meta
            .stop_reason,
        Some(AgentStopReason::MaxIterations)
    );
}

#[test]
fn the_spanbay_binding_is_set_cleared_and_absent_for_an_unknown_chat() {
    let store = store_with(&["s"]);
    let binding = SpanBayBinding {
        workspace_id: "ws-1".to_owned(),
        environment_id: Some("env-1".to_owned()),
    };

    assert!(
        write(&store, |tx| agent::set_session_spanbay_binding(
            tx,
            "s",
            Some(&binding)
        ))
        .unwrap()
    );
    assert_eq!(
        agent::session_spanbay_binding(&store, "s").unwrap(),
        Some(binding)
    );
    assert!(
        write(&store, |tx| agent::set_session_spanbay_binding(
            tx, "s", None
        ))
        .unwrap()
    );
    assert_eq!(agent::session_spanbay_binding(&store, "s").unwrap(), None);
    assert!(
        !write(&store, |tx| agent::set_session_spanbay_binding(
            tx, "ghost", None
        ))
        .unwrap()
    );
    assert_eq!(
        agent::session_spanbay_binding(&store, "ghost").unwrap(),
        None
    );
}

#[test]
fn deleting_a_workspace_keeps_its_chats_with_a_dangling_binding() {
    let store = Db::open_in_memory().unwrap().conn().unwrap();
    let pay = spanbay_model::Workspace::new("ws_pay", "Payments platform").unwrap();
    write(&store, |tx| workspace::save_workspace(tx, &pay)).unwrap();
    for (id, deleted_at_ms) in [("s1", None), ("s2", None), ("s_gone", Some(5))] {
        let mut chat = session(id, 1);
        chat.spanbay_workspace_id = Some("ws_pay".to_owned());
        chat.spanbay_environment_id = Some("env_stg".to_owned());
        chat.deleted_at_ms = deleted_at_ms;
        write(&store, |tx| agent::save_agent_session(tx, &chat)).unwrap();
    }
    assert!(write(&store, |tx| workspace::delete_workspace(tx, &pay.id)).unwrap());
    // The id stays so the UI can tell "workspace deleted" from "never bound".
    let kept = agent::get_agent_session(&store, "s1")
        .unwrap()
        .expect("chat stays");
    assert_eq!(kept.spanbay_workspace_id.as_deref(), Some("ws_pay"));
    assert_eq!(kept.spanbay_workspace_name, None);
}

#[test]
fn session_list_ordering_and_pagination_preserve_pins_and_counts() {
    let store = Db::open_in_memory().unwrap().conn().unwrap();
    let conn = &store;
    conn.execute_batch(
        "INSERT INTO agent_sessions (id, title, permission_mode, pinned_at_ms, updated_at_ms, created_at_ms) VALUES
            ('p-old', 'Pinned Old', 'ask', 100, 1000, 1000),
            ('p-new', 'Pinned New', 'ask', 200, 500, 500),
            ('u-3', 'Unpinned 3', 'ask', NULL, 3000, 3000),
            ('u-2b', 'Unpinned 2b', 'ask', NULL, 2000, 2000),
            ('u-2a', 'Unpinned 2a', 'ask', NULL, 2000, 2000),
            ('u-1', 'Unpinned 1', 'ask', NULL, 1000, 1000);
         INSERT INTO agent_messages (id, session_id, seq, role, parts_json, search_text, parent_id, created_at_ms) VALUES
            ('m1', 'p-new', 1, 'user', '[{\"type\":\"text\",\"text\":\"hi\"}]', 'hi', NULL, 500),
            ('m2', 'p-new', 2, 'assistant', '[{\"type\":\"text\",\"text\":\"hello\"}]', 'hello', 'm1', 501),
            ('m3', 'p-new', 3, 'tool', '[]', '', 'm2', 502);",
    )
    .unwrap();
    let filter = AgentSessionFilter::default();
    let mut seen = Vec::new();
    let mut cursor: Option<String> = None;
    loop {
        let page = agent::list_agent_sessions(&store, &filter, Some(2), cursor.as_deref()).unwrap();
        for s in &page.sessions {
            seen.push(s.id.clone());
            if s.id == "p-new" {
                assert_eq!(s.message_count, 3, "counts all rows of the session");
                assert_eq!(s.preview, "hello");
            }
        }
        match page.next_cursor {
            Some(next) => cursor = Some(next),
            None => break,
        }
    }
    assert_eq!(seen, vec!["p-old", "p-new", "u-3", "u-2a", "u-2b", "u-1"]);
}
