//! Requests pane: deletes with a 60 s undo (secrets of a deleted collection included).

use std::time::{Duration, Instant};

use spanbay_app_state::AppState;
use spanbay_base::error::AppError;
use spanbay_model::{
    Collection, EnvironmentVariable, Folder, FolderId, Request, RequestId, WorkspaceId,
};
use spanbay_store::{workspace, write};

use crate::app::tree_service::{DeletedKind, delete_at, restore_at};
use crate::app::{
    collection_delete_impl, folder_delete_impl, request_delete_impl, restore_deleted_impl,
    workspace_create_impl,
};

const SECRET: &str = "col-s3cr3t-value";

fn state() -> AppState {
    let state = AppState::open_in_memory().unwrap();
    workspace_create_impl(&state, "ws1".into(), "One".into()).unwrap();
    workspace_create_impl(&state, "ws2".into(), "Two".into()).unwrap();
    state
}

fn request(id: &str, folder: Option<&str>, url: &str) -> Request {
    let mut request = Request::new(id, "ws1", format!("Name {id}"), url)
        .unwrap()
        .with_collection("col_a")
        .unwrap();
    if let Some(folder) = folder {
        request = request.with_folder(folder).unwrap();
    }
    request
}

/// `col_a` (plain + secret variable) with `fld_root > fld_child` and `fld_other`, and requests in
/// each folder, one at the collection root and one loose.
fn seed(state: &AppState) {
    let store = state.db().conn().unwrap();
    let mut collection = Collection::new("col_a", "ws1", "A").unwrap();
    collection.variables = vec![
        EnvironmentVariable::plain("host", "example.test").unwrap(),
        EnvironmentVariable::masked("token", SECRET).unwrap(),
    ];
    write(&store, |tx| workspace::save_collection(tx, &collection)).unwrap();
    write(&store, |tx| {
        workspace::save_folder(tx, &Folder::new("fld_root", "col_a", "Root").unwrap())
    })
    .unwrap();
    write(&store, |tx| {
        workspace::save_folder(
            tx,
            &Folder::new("fld_child", "col_a", "Child")
                .unwrap()
                .with_parent("fld_root")
                .unwrap(),
        )
    })
    .unwrap();
    write(&store, |tx| {
        workspace::save_folder(tx, &Folder::new("fld_other", "col_a", "Other").unwrap())
    })
    .unwrap();
    for (id, folder) in [
        ("req_in_root", Some("fld_root")),
        ("req_in_child", Some("fld_child")),
        ("req_in_other", Some("fld_other")),
        ("req_at_root", None),
    ] {
        write(&store, |tx| {
            workspace::save_request(tx, &request(id, folder, "https://x.test/a"))
        })
        .unwrap();
    }
    let loose = Request::new("req_loose", "ws1", "Loose", "https://x.test/l").unwrap();
    write(&store, |tx| workspace::save_request(tx, &loose)).unwrap();
}

fn secret_rows(state: &AppState) -> i64 {
    state
        .db()
        .conn()
        .unwrap()
        .query_row(
            "SELECT COUNT(*) FROM secrets WHERE secret_ref LIKE 'collection.%'",
            [],
            |row| row.get(0),
        )
        .unwrap()
}

fn folder_of(state: &AppState, id: &str) -> Option<String> {
    workspace::get_request(
        &state.db().conn().unwrap(),
        &ws1(),
        &RequestId::new(id).unwrap(),
    )
    .unwrap()
    .unwrap()
    .folder_id
    .map(|folder| folder.as_str().to_owned())
}

fn has_request(state: &AppState, id: &str) -> bool {
    workspace::get_request(
        &state.db().conn().unwrap(),
        &ws1(),
        &RequestId::new(id).unwrap(),
    )
    .unwrap()
    .is_some()
}

fn has_folder(state: &AppState, id: &str) -> bool {
    workspace::get_folder(
        &state.db().conn().unwrap(),
        &ws1(),
        &FolderId::new(id).unwrap(),
    )
    .unwrap()
    .is_some()
}
fn ws1() -> WorkspaceId {
    WorkspaceId::new("ws1").unwrap()
}

#[test]
fn a_deleted_request_comes_back_and_the_token_is_spent() {
    let state = state();
    seed(&state);
    let token = request_delete_impl(&state, "ws1".into(), "req_at_root".into()).unwrap();
    assert!(!has_request(&state, "req_at_root"));

    // A foreign workspace cannot use the token.
    let foreign = restore_deleted_impl(&state, "ws2".into(), token.clone()).unwrap_err();
    assert!(matches!(foreign, AppError::NotFound { .. }), "{foreign}");

    let report = restore_deleted_impl(&state, "ws1".into(), token.clone()).unwrap();
    assert_eq!(report.restored, vec!["req_at_root".to_owned()]);
    assert!(report.failed.is_empty());
    assert!(has_request(&state, "req_at_root"));
    let again = restore_deleted_impl(&state, "ws1".into(), token).unwrap_err();
    assert!(matches!(again, AppError::NotFound { .. }), "{again}");

    // Foreign and unknown ids are NotFound and delete nothing.
    for (workspace, id) in [("ws2", "req_at_root"), ("ws1", "req_none")] {
        let error = request_delete_impl(&state, workspace.into(), id.into()).unwrap_err();
        assert!(matches!(error, AppError::NotFound { .. }), "{error}");
    }
    assert!(has_request(&state, "req_at_root"));
}

#[test]
fn a_deleted_folder_unlinks_its_requests_and_restores_subfolders_and_links() {
    let state = state();
    seed(&state);
    let token = folder_delete_impl(&state, "ws1".into(), "fld_root".into()).unwrap();

    // The subfolder went with it; the requests stayed, unlinked, at the collection root.
    assert!(!has_folder(&state, "fld_root"));
    assert!(!has_folder(&state, "fld_child"));
    assert!(has_folder(&state, "fld_other"));
    assert_eq!(folder_of(&state, "req_in_root"), None);
    assert_eq!(folder_of(&state, "req_in_child"), None);
    assert_eq!(
        folder_of(&state, "req_in_other").as_deref(),
        Some("fld_other")
    );

    // `req_in_child` was moved into another folder meanwhile: the restore leaves it there.
    let mut moved = workspace::get_request(
        &state.db().conn().unwrap(),
        &ws1(),
        &RequestId::new("req_in_child").unwrap(),
    )
    .unwrap()
    .unwrap();
    moved.folder_id = Some(FolderId::new("fld_other").unwrap());
    state
        .db()
        .write(|tx| workspace::save_request(tx, &moved))
        .unwrap();

    let report = restore_deleted_impl(&state, "ws1".into(), token).unwrap();
    assert!(report.failed.is_empty(), "{:?}", report.failed);
    assert_eq!(
        report.restored,
        ["fld_root", "fld_child", "req_in_root"].map(str::to_owned)
    );
    let child = workspace::get_folder(
        &state.db().conn().unwrap(),
        &ws1(),
        &FolderId::new("fld_child").unwrap(),
    )
    .unwrap()
    .unwrap();
    assert_eq!(child.parent_folder_id.unwrap().as_str(), "fld_root");
    assert_eq!(
        folder_of(&state, "req_in_root").as_deref(),
        Some("fld_root")
    );
    assert_eq!(
        folder_of(&state, "req_in_child").as_deref(),
        Some("fld_other")
    );
}

#[test]
fn a_deleted_collection_restores_with_folders_requests_and_secret_values() {
    let state = state();
    seed(&state);
    assert_eq!(secret_rows(&state), 1);
    let token = collection_delete_impl(&state, "ws1".into(), "col_a".into()).unwrap();

    // Everything below went, the secret left the store, only the loose request is left.
    let tree = workspace::workspace_tree(&state.db().conn().unwrap(), &ws1()).unwrap();
    assert!(tree.collections.is_empty() && tree.folders.is_empty());
    assert_eq!(tree.requests.len(), 1);
    assert_eq!(
        secret_rows(&state),
        0,
        "no secret outlives the delete in the store"
    );

    let report = restore_deleted_impl(&state, "ws1".into(), token).unwrap();
    assert!(report.failed.is_empty(), "{:?}", report.failed);
    assert_eq!(report.restored[0], "col_a");
    assert_eq!(report.restored.len(), 1 + 3 + 4);
    let tree = workspace::workspace_tree(&state.db().conn().unwrap(), &ws1()).unwrap();
    assert_eq!(
        (
            tree.collections.len(),
            tree.folders.len(),
            tree.requests.len()
        ),
        (1, 3, 5)
    );
    assert_eq!(
        folder_of(&state, "req_in_child").as_deref(),
        Some("fld_child")
    );
    assert_eq!(secret_rows(&state), 1);
    let stored = workspace::get_collection(
        &state.db().conn().unwrap(),
        &ws1(),
        &spanbay_model::CollectionId::new("col_a").unwrap(),
    )
    .unwrap()
    .unwrap();
    let secret = stored.variables.iter().find(|v| v.key == "token").unwrap();
    assert_eq!(secret.value.as_deref(), Some(SECRET));
}

#[test]
fn a_restore_that_restores_nothing_reports_why_and_keeps_the_token() {
    let state = state();
    seed(&state);
    let token = request_delete_impl(&state, "ws1".into(), "req_at_root".into()).unwrap();
    // The id was taken meanwhile.
    state
        .db()
        .write(|tx| {
            workspace::save_request(tx, &request("req_at_root", None, "https://x.test/new"))
        })
        .unwrap();
    let report = restore_deleted_impl(&state, "ws1".into(), token.clone()).unwrap();
    assert!(report.restored.is_empty());
    assert_eq!(report.failed.len(), 1);
    assert_eq!(report.failed[0].id, "req_at_root");
    assert_eq!(report.failed[0].kind, DeletedKind::Request);

    // The clash is gone: the same token still works.
    request_delete_impl(&state, "ws1".into(), "req_at_root".into()).unwrap();
    let retry = restore_deleted_impl(&state, "ws1".into(), token).unwrap();
    assert_eq!(retry.restored, vec!["req_at_root".to_owned()]);

    // A collection whose id came back is refused as a whole.
    let token = collection_delete_impl(&state, "ws1".into(), "col_a".into()).unwrap();
    state
        .db()
        .write(|tx| {
            workspace::save_collection(tx, &Collection::new("col_a", "ws1", "Again").unwrap())
        })
        .unwrap();
    let report = restore_deleted_impl(&state, "ws1".into(), token).unwrap();
    assert!(report.restored.is_empty());
    assert_eq!(report.failed[0].kind, DeletedKind::Collection);
}

#[test]
fn the_hold_lasts_sixty_seconds() {
    let state = state();
    seed(&state);
    let t0 = Instant::now();
    let secs = Duration::from_secs;

    // Expired: restore is NotFound, and the held secret is gone from memory.
    let expired = delete_at(&state, "ws1", DeletedKind::Collection, "col_a", t0).unwrap();
    let late = restore_at(&state, "ws1", &expired, t0 + secs(61)).unwrap_err();
    assert!(matches!(late, AppError::NotFound { .. }), "{late}");
    assert_eq!(state.delete_undo.held_count(), 0);

    // The expired collection is gone for good: seed it afresh. Still held at 59 s.
    seed(&state);
    let held = delete_at(&state, "ws1", DeletedKind::Collection, "col_a", t0).unwrap();
    assert!(
        restore_at(&state, "ws1", &held, t0 + secs(59))
            .unwrap()
            .failed
            .is_empty()
    );
}

#[test]
fn the_timer_drops_an_expired_hold_without_anyone_asking() {
    let state = state();
    seed(&state);
    // Held since 61 s ago: already past its limit when the timer starts.
    let long_ago = Instant::now() - Duration::from_secs(61);
    let token = delete_at(&state, "ws1", DeletedKind::Request, "req_at_root", long_ago).unwrap();
    assert_eq!(state.delete_undo.held_count(), 1);
    state.delete_undo.arm_timer();
    let deadline = Instant::now() + Duration::from_secs(10);
    while state.delete_undo.held_count() > 0 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(state.delete_undo.held_count(), 0);
    assert!(restore_deleted_impl(&state, "ws1".into(), token).is_err());
}
