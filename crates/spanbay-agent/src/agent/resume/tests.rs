use super::*;

fn pending(name: &str, started: bool, replay: Option<ReplayClass>) -> PendingCall {
    PendingCall {
        call: ToolCall {
            id: "c1".to_owned(),
            name: name.to_owned(),
            arguments: r#"{"x":1}"#.to_owned(),
        },
        started,
        replay,
        gate: None,
        journal: Vec::new(),
        child: None,
    }
}

fn runs(action: &ResumeAction) -> bool {
    matches!(action, ResumeAction::Run { .. })
}

#[test]
fn a_call_that_started_and_may_have_taken_effect_is_never_run_again() {
    for name in [
        "shell",
        "send_request",
        "create_request",
        "board_create",
        "board_propose_change",
        "run_probe",
        "mcp__s__deploy",
    ] {
        let action = decide(&pending(name, true, Some(ReplayClass::SideEffect)));
        assert_eq!(action, ResumeAction::Unknown, "{name}");
    }
    // A started call whose class was not recorded is treated the same way.
    assert_eq!(decide(&pending("shell", true, None)), ResumeAction::Unknown);
}

#[test]
fn a_call_that_never_started_or_only_reads_runs_through_the_pipeline_again() {
    assert!(runs(&decide(&pending("shell", false, None))));
    assert!(runs(&decide(&pending(
        "read_file",
        true,
        Some(ReplayClass::Pure)
    ))));
    // A gate the user answered after the restart, or one still open, decides through the run.
    for gate in [PendingGateStatus::Answered, PendingGateStatus::Open] {
        for name in ["shell", "board_create", "board_propose_change"] {
            let mut call = pending(name, true, Some(ReplayClass::SideEffect));
            call.gate = Some(gate);
            assert!(runs(&decide(&call)), "{name} {gate:?}");
        }
    }
    // Once the gate row is gone, a started side-effecting call settles as unknown.
    let call = pending("board_create", true, Some(ReplayClass::SideEffect));
    assert_eq!(decide(&call), ResumeAction::Unknown);
}

#[test]
fn a_file_change_reads_back_from_the_journal_without_running() {
    let unwritten = decide(&pending("edit_file", true, Some(ReplayClass::Journaled)));
    assert!(
        matches!(&unwritten, ResumeAction::Settle { status: ToolCallStatus::Interrupted, text, .. } if text.starts_with("Not applied"))
    );
    let mut written = pending("move_file", true, Some(ReplayClass::Journaled));
    written.call.arguments = r#"{"from":"a.txt","to":"b.txt"}"#.to_owned();
    written.journal = vec![
        JournalEntry {
            path: "b.txt".to_owned(),
            kind: ChangedFileKind::Create,
            added: 2,
            removed: 0,
        },
        JournalEntry {
            path: "a.txt".to_owned(),
            kind: ChangedFileKind::Delete,
            added: 0,
            removed: 2,
        },
    ];
    let ResumeAction::Settle { status, text, .. } = decide(&written) else {
        panic!("a journaled call never runs again");
    };
    assert_eq!(status, ToolCallStatus::Ok);
    assert!(text.contains("created b.txt (+2)") && text.contains("deleted a.txt (-2)"));
}

#[test]
fn a_split_move_or_delete_reports_exact_journal_facts() {
    let mut dest_only = pending("move_file", true, Some(ReplayClass::Journaled));
    dest_only.call.arguments = r#"{"from":"old.rs","to":"new.rs"}"#.to_owned();
    dest_only.journal = vec![JournalEntry {
        path: "new.rs".to_owned(),
        kind: ChangedFileKind::Create,
        added: 5,
        removed: 0,
    }];
    let ResumeAction::Settle { status, text, .. } = decide(&dest_only) else {
        panic!("partial move must settle");
    };
    assert_eq!(status, ToolCallStatus::Interrupted);
    assert!(text.starts_with("Partially applied"), "{text}");
    assert!(text.contains("created new.rs (+5)"), "{text}");
    assert!(text.contains("source (old.rs) was not removed"), "{text}");

    let mut src_only = pending("move_file", true, Some(ReplayClass::Journaled));
    src_only.call.arguments = r#"{"from":"old.rs","to":"new.rs"}"#.to_owned();
    src_only.journal = vec![JournalEntry {
        path: "old.rs".to_owned(),
        kind: ChangedFileKind::Delete,
        added: 0,
        removed: 5,
    }];
    let ResumeAction::Settle { status, text, .. } = decide(&src_only) else {
        panic!("partial move must settle");
    };
    assert_eq!(status, ToolCallStatus::Interrupted);
    assert!(text.contains("deleted old.rs (-5)"), "{text}");
    assert!(
        text.contains("destination (new.rs) was not created"),
        "{text}"
    );

    let mut deleted = pending("delete_file", true, Some(ReplayClass::Journaled));
    deleted.journal = vec![JournalEntry {
        path: "gone.rs".to_owned(),
        kind: ChangedFileKind::Delete,
        added: 0,
        removed: 9,
    }];
    let ResumeAction::Settle { status, text, .. } = decide(&deleted) else {
        panic!("delete must settle");
    };
    assert_eq!(status, ToolCallStatus::Ok);
    assert!(text.contains("deleted gone.rs (-9)"), "{text}");
}

#[test]
fn a_started_sub_agent_is_carried_on_in_its_own_chat() {
    let mut call = pending("task", true, Some(ReplayClass::Delegated));
    call.child = Some(PendingChild::Resumable {
        session_id: "child-chat".to_owned(),
    });
    let ResumeAction::Run { arguments } = decide(&call) else {
        panic!("a sub-agent call runs again");
    };
    let value: serde_json::Value = serde_json::from_str(&arguments).unwrap();
    assert_eq!(value["resume"], "child-chat");
    assert_eq!(value["x"], 1);

    // A child that already finished reuses its stored report instead of running again.
    let mut done = pending("task", true, Some(ReplayClass::Delegated));
    done.child = Some(PendingChild::Finished {
        status: ToolCallStatus::Ok,
        text: "child report".to_owned(),
        external: true,
        cap: Some(16_384),
    });
    assert_eq!(
        decide(&done),
        ResumeAction::Settle {
            status: ToolCallStatus::Ok,
            text: "child report".to_owned(),
            external: true,
            cap: Some(16_384),
        }
    );
}

#[test]
fn the_digest_tells_a_repeat_from_another_call() {
    assert_eq!(call_digest("shell", "{}"), call_digest("shell", "{}"));
    assert_ne!(call_digest("shell", "{}"), call_digest("shell", "{ }"));
    assert_ne!(
        call_digest("shell", "{}"),
        call_digest("send_request", "{}")
    );
}
