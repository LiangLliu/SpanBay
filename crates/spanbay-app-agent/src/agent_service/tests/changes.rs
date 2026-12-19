//! The file-change journal: rows written by real runs, keep, undo (clean, conflict, force, a
//! created file, a chain of edits), undo in the recorded folder and its confinement there, and
//! the run guard of undo and of changing the folder.

use serde_json::json;

use spanbay_base::crypto::sha256_hex;
use spanbay_model::agent::{AgentEvent, FileChange, FileChangeKind, FileChangeStatus};
use spanbay_model::settings::ToolApproval;
use spanbay_store::agent;

use super::super::{
    agent_blob_put, agent_blob_read, agent_change_keep, agent_change_revert_hunk,
    agent_change_undo, agent_changes_list, agent_run_start, agent_run_stop,
};
use super::run::{
    Seen, chat, events, input, wait_terminal, wait_until, watch, workspace_with, world,
};
use super::upstream::scripted;
use super::*;

/// A pending edit of `path` in `folder` from `before` to the bytes hashed as `after_sha256`.
fn edit_row(
    state: &AppState,
    session: &AgentSession,
    id: &str,
    folder: Option<String>,
    path: &str,
    before: &[u8],
    after_sha256: String,
) -> FileChange {
    let row = FileChange {
        id: id.to_owned(),
        session_id: session.id.clone(),
        run_id: "r".to_owned(),
        call_id: format!("c-{id}"),
        path: path.to_owned(),
        folder,
        kind: FileChangeKind::Edit,
        before_sha256: Some(agent_blob_put(state, before).unwrap()),
        after_sha256: Some(after_sha256),
        added: 1,
        removed: 1,
        status: FileChangeStatus::Pending,
        created_at_ms: i64::MAX,
    };
    state
        .db()
        .write(|tx| agent::insert_file_change(tx, &row))
        .unwrap();
    row
}

fn move_chat(
    state: &AppState,
    session: &AgentSession,
    to: &Path,
) -> Result<AgentSession, AppError> {
    agent_session_update(
        state,
        &session.id,
        AgentSessionPatch {
            workspace_dir: Some(to.display().to_string()),
            ..AgentSessionPatch::default()
        },
    )
}

fn read(path: &str) -> (&'static str, String) {
    ("read_file", json!({ "path": path }).to_string())
}

fn edit(path: &str, old: &str, new: &str) -> (&'static str, String) {
    (
        "edit_file",
        json!({"path": path, "old_string": old, "new_string": new}).to_string(),
    )
}

fn write(path: &str, content: &str) -> (&'static str, String) {
    (
        "write_file",
        json!({"path": path, "content": content}).to_string(),
    )
}

async fn play(
    steps: Vec<(&'static str, String)>,
    workspace: &TempDir,
) -> (super::run::World, AgentSession, Seen) {
    let world = world(scripted(steps));
    let session = chat(&world, ToolApproval::AutoAll, Some(workspace.path()));
    let seen = watch(&world, &session);
    agent_run_start(&world.state, input(&session, "work"))
        .await
        .unwrap();
    wait_terminal(&seen, 1).await;
    (world, session, seen)
}

#[tokio::test(flavor = "multi_thread")]
async fn run_journals_changes_and_supports_keep_conflict_and_chain_undo() {
    let workspace = workspace_with("a.txt", "one\ntwo\n");
    let (world, session, seen) = play(
        vec![
            read("a.txt"),
            edit("a.txt", "two", "three"),
            edit("a.txt", "three", "four"),
            write("new.txt", "fresh\n"),
        ],
        &workspace,
    )
    .await;

    let rows = agent_changes_list(&world.state, &session.id).unwrap();
    assert_eq!(rows.len(), 3);
    let (created, edit2, edit1) = (&rows[0], &rows[1], &rows[2]);
    assert_eq!(
        (created.path.as_str(), created.kind),
        ("new.txt", FileChangeKind::Create)
    );
    assert_eq!(
        (edit1.path.as_str(), edit1.kind),
        ("a.txt", FileChangeKind::Edit)
    );
    assert_eq!(
        agent_blob_read(&world.state, edit1.before_sha256.as_deref().unwrap()).unwrap(),
        b"one\ntwo\n"
    );
    assert!(
        events(&seen)
            .iter()
            .any(|e| matches!(e, AgentEvent::FileChanged { path, .. } if path == "a.txt"))
    );

    // Keep marks `new.txt` kept; undo on kept is a no-op.
    assert_eq!(
        agent_change_keep(&world.state, std::slice::from_ref(&created.id)).unwrap(),
        1
    );
    assert!(
        agent_change_undo(&world.state, std::slice::from_ref(&created.id), false)
            .unwrap()
            .is_empty()
    );

    // External modification causes conflict until forced; chain undo on edit1 undoes edit2 then edit1.
    fs::write(workspace.path().join("a.txt"), "external\n").unwrap();
    let blocked = agent_change_undo(&world.state, std::slice::from_ref(&edit1.id), false).unwrap();
    assert_eq!(
        (
            blocked.len(),
            blocked[0].call_id.as_str(),
            blocked[0].status
        ),
        (1, edit2.call_id.as_str(), FileChangeStatus::Conflict)
    );

    let forced = agent_change_undo(&world.state, std::slice::from_ref(&edit1.id), true).unwrap();
    assert_eq!(forced.len(), 2);
    assert!(forced.iter().all(|r| r.status == FileChangeStatus::Undone));
    assert_eq!(
        fs::read_to_string(workspace.path().join("a.txt")).unwrap(),
        "one\ntwo\n"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn undo_never_leaves_the_chats_folder() {
    let workspace = workspace_with("a.txt", "one\n");
    let (world, session, _) = play(vec![read("a.txt")], &workspace).await;
    // Beside the chat's folder, removed on drop even when an assertion fails.
    let outside = tempfile::Builder::new()
        .prefix("spanbay-escape-")
        .suffix(".txt")
        .tempfile_in(workspace.path().parent().unwrap())
        .unwrap()
        .into_temp_path();
    fs::write(&outside, "outside").unwrap();
    let hash = sha256_hex(b"outside");
    let blob = agent_blob_put(&world.state, b"planted").unwrap();
    for path in [
        format!("../{}", outside.file_name().unwrap().to_string_lossy()),
        outside.display().to_string(),
    ] {
        let row = FileChange {
            id: format!("fc-escape-{}", path.len()),
            session_id: session.id.clone(),
            run_id: "r".to_owned(),
            call_id: "c".to_owned(),
            path: path.clone(),
            folder: session.workspace_dir.clone(),
            kind: FileChangeKind::Edit,
            before_sha256: Some(blob.clone()),
            after_sha256: Some(hash.clone()),
            added: 1,
            removed: 1,
            status: FileChangeStatus::Pending,
            created_at_ms: 1,
        };
        world
            .state
            .db()
            .write(|tx| agent::insert_file_change(tx, &row))
            .unwrap();
        let error =
            agent_change_undo(&world.state, std::slice::from_ref(&row.id), true).unwrap_err();
        assert!(matches!(error, AppError::Validation { .. }));
        assert_eq!(fs::read_to_string(&outside).unwrap(), "outside");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn undo_is_refused_while_the_chat_has_an_active_run() {
    let workspace = workspace_with("a.txt", "one\n");
    let world = world(scripted(vec![write("held.txt", "x")]));
    let session = chat(&world, ToolApproval::AutoReadOnly, Some(workspace.path()));
    let seen = watch(&world, &session);
    let row = FileChange {
        id: "fc-held".to_owned(),
        session_id: session.id.clone(),
        run_id: "r".to_owned(),
        call_id: "c".to_owned(),
        path: "a.txt".to_owned(),
        folder: session.workspace_dir.clone(),
        kind: FileChangeKind::Create,
        before_sha256: None,
        after_sha256: Some(sha256_hex(b"one\n")),
        added: 1,
        removed: 0,
        status: FileChangeStatus::Pending,
        created_at_ms: 1,
    };
    world
        .state
        .db()
        .write(|tx| agent::insert_file_change(tx, &row))
        .unwrap();
    let started = agent_run_start(&world.state, input(&session, "write"))
        .await
        .unwrap();
    wait_until("the approval request", || {
        events(&seen)
            .iter()
            .any(|e| matches!(e, AgentEvent::ToolApprovalRequired { .. }))
    })
    .await;

    assert!(matches!(
        agent_change_undo(&world.state, std::slice::from_ref(&row.id), true),
        Err(AppError::Conflict { .. })
    ));
    assert!(agent_run_stop(&world.state, &started.run_id));
    wait_terminal(&seen, 1).await;
    let undone = agent_change_undo(&world.state, &[row.id], false).unwrap();
    assert_eq!(undone[0].status, FileChangeStatus::Undone);
    assert!(!workspace.path().join("a.txt").exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn undo_writes_back_in_the_folder_the_change_was_made_in_after_the_chat_moves() {
    let first = workspace_with("a.txt", "one\ntwo\n");
    let (world, session, _) =
        play(vec![read("a.txt"), edit("a.txt", "two", "three")], &first).await;
    let made = agent_changes_list(&world.state, &session.id).unwrap()[0].clone();
    assert_eq!(made.folder, session.workspace_dir);

    // The second folder holds the same bytes and a later change of the same path of its own.
    let second = workspace_with("a.txt", "one\nthree\n");
    let moved = move_chat(&world.state, &session, second.path()).unwrap();
    let theirs = edit_row(
        &world.state,
        &session,
        "fc-b",
        moved.workspace_dir.clone(),
        "a.txt",
        b"b before\n",
        sha256_hex(b"one\nthree\n"),
    );

    let touched = agent_change_undo(&world.state, std::slice::from_ref(&made.id), false).unwrap();
    assert_eq!(
        touched
            .iter()
            .map(|row| (row.id.as_str(), row.status))
            .collect::<Vec<_>>(),
        [(made.id.as_str(), FileChangeStatus::Undone)]
    );
    assert_eq!(
        fs::read_to_string(first.path().join("a.txt")).unwrap(),
        "one\ntwo\n"
    );
    assert_eq!(
        fs::read_to_string(second.path().join("a.txt")).unwrap(),
        "one\nthree\n"
    );
    let rows = agent_changes_list(&world.state, &session.id).unwrap();
    let still = rows.iter().find(|row| row.id == theirs.id).unwrap();
    assert_eq!(still.status, FileChangeStatus::Pending);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_change_without_a_recorded_folder_is_refused_before_anything_is_written() {
    let workspace = workspace_with("a.txt", "agent\n");
    let world = world(scripted(Vec::new()));
    let session = chat(&world, ToolApproval::AutoAll, Some(workspace.path()));
    let located = edit_row(
        &world.state,
        &session,
        "fc-known",
        session.workspace_dir.clone(),
        "a.txt",
        b"before\n",
        sha256_hex(b"agent\n"),
    );
    let unknown = edit_row(
        &world.state,
        &session,
        "fc-unknown",
        None,
        "b.txt",
        b"before\n",
        sha256_hex(b"agent\n"),
    );

    let error = agent_change_undo(&world.state, &[located.id, unknown.id], true).unwrap_err();
    assert!(matches!(error, AppError::Validation { .. }));
    assert_eq!(
        fs::read_to_string(workspace.path().join("a.txt")).unwrap(),
        "agent\n"
    );
    let rows = agent_changes_list(&world.state, &session.id).unwrap();
    assert!(
        rows.iter()
            .all(|row| row.status == FileChangeStatus::Pending)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_wrongly_backfilled_folder_whose_file_differs_is_left_untouched() {
    // A v52 backfill used the chat's folder at upgrade time; the file there is a different one.
    let workspace = workspace_with("a.txt", "the user's own file\n");
    let world = world(scripted(Vec::new()));
    let session = chat(&world, ToolApproval::AutoAll, Some(workspace.path()));
    let row = edit_row(
        &world.state,
        &session,
        "fc-backfilled",
        session.workspace_dir.clone(),
        "a.txt",
        b"agent before\n",
        sha256_hex(b"agent after\n"),
    );

    let touched = agent_change_undo(&world.state, &[row.id], false).unwrap();
    assert_eq!(touched[0].status, FileChangeStatus::Conflict);
    assert_eq!(
        fs::read_to_string(workspace.path().join("a.txt")).unwrap(),
        "the user's own file\n"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn changing_the_folder_is_refused_while_the_chat_has_an_active_run() {
    let first = workspace_with("a.txt", "one\n");
    let second = workspace_with("b.txt", "two\n");
    let world = world(scripted(vec![write("held.txt", "x")]));
    let session = chat(&world, ToolApproval::AutoReadOnly, Some(first.path()));
    let seen = watch(&world, &session);
    let started = agent_run_start(&world.state, input(&session, "write"))
        .await
        .unwrap();
    wait_until("the approval request", || {
        events(&seen)
            .iter()
            .any(|e| matches!(e, AgentEvent::ToolApprovalRequired { .. }))
    })
    .await;

    assert!(matches!(
        move_chat(&world.state, &session, second.path()),
        Err(AppError::Conflict { .. })
    ));
    // Naming the folder it already has changes nothing and is allowed.
    move_chat(&world.state, &session, first.path()).unwrap();
    assert!(agent_run_stop(&world.state, &started.run_id));
    wait_terminal(&seen, 1).await;
    let moved = move_chat(&world.state, &session, second.path()).unwrap();
    assert_ne!(moved.workspace_dir, session.workspace_dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn revert_hunk_reverts_one_hunk_of_multi_hunk_change_and_rejects_conflict_or_escape() {
    let before = "line1\nold_top\nline3\nline4\nline5\nline6\nline7\nline8\nline9\nline10\nold_bot\nline12\n";
    let after = "line1\nnew_top_a\nnew_top_b\nline3\nline4\nline5\nline6\nline7\nline8\nline9\nline10\nnew_bot\nline12\n";
    let workspace = workspace_with("multi.txt", after);
    let world = world(scripted(Vec::new()));
    let session = chat(&world, ToolApproval::AutoAll, Some(workspace.path()));
    let row = edit_row(
        &world.state,
        &session,
        "fc-multi",
        session.workspace_dir.clone(),
        "multi.txt",
        before.as_bytes(),
        sha256_hex(after.as_bytes()),
    );

    // Revert hunk 0 (top edit) while keeping hunk 1 (bottom edit).
    let updated = agent_change_revert_hunk(&world.state, &row.id, 0).unwrap();
    assert_eq!(updated.status, FileChangeStatus::Pending);
    assert_eq!((updated.added, updated.removed), (1, 1));
    let disk = fs::read_to_string(workspace.path().join("multi.txt")).unwrap();
    assert!(disk.contains("old_top\n") && !disk.contains("new_top_a"));
    assert!(disk.contains("new_bot\n"));

    // Revert the remaining hunk (now hunk 0) -> file matches before, status becomes Undone.
    let undone = agent_change_revert_hunk(&world.state, &row.id, 0).unwrap();
    assert_eq!(undone.status, FileChangeStatus::Undone);
    assert_eq!(
        fs::read_to_string(workspace.path().join("multi.txt")).unwrap(),
        before
    );

    // Conflict when the file on disk was modified externally since the diff was computed.
    fs::write(workspace.path().join("conflict.txt"), "external edit\n").unwrap();
    let conflict_row = edit_row(
        &world.state,
        &session,
        "fc-hunk-conflict",
        session.workspace_dir.clone(),
        "conflict.txt",
        b"before\n",
        sha256_hex(b"agent after\n"),
    );
    let err = agent_change_revert_hunk(&world.state, &conflict_row.id, 0).unwrap_err();
    assert!(matches!(err, AppError::Conflict { .. }));
    let stored = agent_changes_list(&world.state, &session.id)
        .unwrap()
        .into_iter()
        .find(|r| r.id == conflict_row.id)
        .unwrap();
    assert_eq!(stored.status, FileChangeStatus::Conflict);
    assert_eq!(
        fs::read_to_string(workspace.path().join("conflict.txt")).unwrap(),
        "external edit\n"
    );

    // Path escape is rejected before touching any file outside the workspace.
    // Beside the chat's folder, removed on drop even when an assertion fails.
    let outside = tempfile::Builder::new()
        .prefix("spanbay-hunk-escape-")
        .suffix(".txt")
        .tempfile_in(workspace.path().parent().unwrap())
        .unwrap()
        .into_temp_path();
    fs::write(&outside, "outside\n").unwrap();
    let escape_row = edit_row(
        &world.state,
        &session,
        "fc-hunk-escape",
        session.workspace_dir.clone(),
        &format!("../{}", outside.file_name().unwrap().to_string_lossy()),
        b"planted\n",
        sha256_hex(b"outside\n"),
    );
    let escape_err = agent_change_revert_hunk(&world.state, &escape_row.id, 0).unwrap_err();
    assert!(matches!(escape_err, AppError::Validation { .. }));
    assert_eq!(fs::read_to_string(&outside).unwrap(), "outside\n");

    // Deleted-file change (after_sha256 == None) is rejected with Validation, never marked Conflict.
    let deleted_row = FileChange {
        id: "fc-deleted".to_owned(),
        session_id: session.id.clone(),
        run_id: "r".to_owned(),
        call_id: "c-del".to_owned(),
        path: "gone.txt".to_owned(),
        folder: session.workspace_dir.clone(),
        kind: FileChangeKind::Edit,
        before_sha256: Some(agent_blob_put(&world.state, b"was here\n").unwrap()),
        after_sha256: None,
        added: 0,
        removed: 1,
        status: FileChangeStatus::Pending,
        created_at_ms: 2000,
    };
    world
        .state
        .db()
        .write(|tx| agent::insert_file_change(tx, &deleted_row))
        .unwrap();
    let del_err = agent_change_revert_hunk(&world.state, &deleted_row.id, 0).unwrap_err();
    assert!(matches!(del_err, AppError::Validation { .. }));
    let del_stored = agent_changes_list(&world.state, &session.id)
        .unwrap()
        .into_iter()
        .find(|r| r.id == deleted_row.id)
        .unwrap();
    assert_eq!(del_stored.status, FileChangeStatus::Pending);

    // Later active edit on the same file blocks hunk revert without corrupting status to Conflict;
    // once the later edit is undone, reverting a hunk of the earlier edit updates its diff cleanly.
    let v0 = "line1\nold_top\nline3\nline4\nline5\nline6\nline7\nline8\nline9\nline10\nold_bot\nline12\n";
    let v1 = "line1\nnew_top\nline3\nline4\nline5\nline6\nline7\nline8\nline9\nline10\nnew_bot\nline12\n";
    let v2 = "line1\nnew_top\nline3\nline4\nline5\nline6\nline7\nline8\nline9\nline10\nlater_bot\nline12\n";
    fs::write(workspace.path().join("chained.txt"), v2).unwrap();
    let e1 = edit_row(
        &world.state,
        &session,
        "fc-chain-1",
        session.workspace_dir.clone(),
        "chained.txt",
        v0.as_bytes(),
        sha256_hex(v1.as_bytes()),
    );
    let e2 = edit_row(
        &world.state,
        &session,
        "fc-chain-2",
        session.workspace_dir.clone(),
        "chained.txt",
        v1.as_bytes(),
        sha256_hex(v2.as_bytes()),
    );
    let blocked = agent_change_revert_hunk(&world.state, &e1.id, 0).unwrap_err();
    assert!(matches!(blocked, AppError::Conflict { .. }));
    let e1_stored = agent_changes_list(&world.state, &session.id)
        .unwrap()
        .into_iter()
        .find(|r| r.id == e1.id)
        .unwrap();
    assert_eq!(
        e1_stored.status,
        FileChangeStatus::Pending,
        "must not corrupt e1 to Conflict when a later edit is active"
    );

    super::super::agent_change_undo(&world.state, std::slice::from_ref(&e2.id), false).unwrap();
    let reverted = agent_change_revert_hunk(&world.state, &e1.id, 0).unwrap();
    assert_eq!(reverted.status, FileChangeStatus::Pending);
    let diff = super::super::agent_change_diff(&world.state, &e1.id).unwrap();
    assert!(
        !diff.unified_diff.contains("new_top"),
        "{}",
        diff.unified_diff
    );
    assert!(
        diff.unified_diff.contains("+new_bot\n"),
        "{}",
        diff.unified_diff
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn editing_a_message_that_opens_no_turn_keeps_the_turns_files() {
    let workspace = TempDir::new("ws");
    let (world, session, _seen) = play(vec![write("new.txt", "fresh\n")], &workspace).await;
    let answer = super::run::messages_of(&world, &session)
        .into_iter()
        .rfind(|message| message.role == AgentRole::Assistant)
        .unwrap();
    let refused = super::super::agent_message_edit(
        &world.state,
        &session.id,
        &answer.id,
        "edit".to_owned(),
        Vec::new(),
        true,
    )
    .await
    .unwrap_err();
    assert!(refused.message().contains("opens a turn"), "{refused}");
    // The undo did not run: the file the turn wrote is still there.
    assert!(workspace.path().join("new.txt").exists());
}
