//! Read-only workspace tree and single-request query facades.
//!
//! Single responsibility: expose workspace-scoped folder listings, lightweight sidebar rows, and
//! single-request lookups (with optimistic-concurrency revisions) behind [`AppState`] so UI shells
//! never reach into [`AppState::store`] directly.

use spanbay_app_state::AppState;
use spanbay_base::error::AppError;
use spanbay_model::hierarchy::SidebarRequest;
use spanbay_model::{Folder, Request, RequestId, WorkspaceId};
use spanbay_store::workspace;

use super::workspace_service::{with_folder_revision, with_request_revision};

/// Lists all folders in `workspace_id` with optimistic-concurrency revision hashes attached.
pub fn workspace_folder_list_impl(
    state: &AppState,
    workspace_id: &str,
) -> Result<Vec<Folder>, AppError> {
    let ws = WorkspaceId::new(workspace_id)?;
    let folders = workspace::list_workspace_folders(&*state.db().conn()?, &ws)?;
    Ok(folders.into_iter().map(with_folder_revision).collect())
}

/// Lists lightweight sidebar request rows scoped to `workspace_id`.
pub fn request_sidebar_rows_impl(
    state: &AppState,
    workspace_id: &str,
) -> Result<Vec<SidebarRequest>, AppError> {
    let ws = WorkspaceId::new(workspace_id)?;
    workspace::list_request_sidebar_rows(&*state.db().conn()?, &ws).map_err(AppError::from)
}

/// Loads a single request inside `workspace_id` without attaching a revision hash.
pub fn request_get_impl(
    state: &AppState,
    workspace_id: &str,
    request_id: &str,
) -> Result<Option<Request>, AppError> {
    let ws = WorkspaceId::new(workspace_id)?;
    let id = RequestId::new(request_id)?;
    workspace::get_request(&*state.db().conn()?, &ws, &id).map_err(AppError::from)
}

/// Loads a single request inside `workspace_id` with its optimistic-concurrency revision hash.
pub fn request_get_with_revision_impl(
    state: &AppState,
    workspace_id: &str,
    request_id: &str,
) -> Result<Option<Request>, AppError> {
    Ok(request_get_impl(state, workspace_id, request_id)?.map(with_request_revision))
}

/// Loads a single request by id across workspaces with its revision hash attached.
///
/// Uses `known_workspace` as a fast path when supplied; if `known_workspace` is invalid or no
/// longer holds `request_id`, falls back to resolving the owning workspace from storage.
pub fn request_get_any_workspace_impl(
    state: &AppState,
    request_id: &str,
    known_workspace: Option<&str>,
) -> Result<Option<Request>, AppError> {
    let id = RequestId::new(request_id)?;
    let store = state.db().conn()?;
    if let Some(ws_str) = known_workspace
        && let Ok(ws) = WorkspaceId::new(ws_str)
        && let Some(req) = workspace::get_request(&store, &ws, &id)?
    {
        return Ok(Some(with_request_revision(req)));
    }
    let Some(workspace) = workspace::request_workspace(&store, &id)? else {
        return Ok(None);
    };
    let req = workspace::get_request(&store, &workspace, &id)?;
    Ok(req.map(with_request_revision))
}

#[cfg(test)]
mod tests {
    use spanbay_model::{Collection, Folder, Request};
    use spanbay_store::write;

    use super::*;
    use crate::app::{folder_revision, request_revision, workspace_create_impl};

    fn seed_two_workspaces(state: &AppState) {
        workspace_create_impl(state, "ws-alpha".into(), "Alpha".into()).unwrap();
        workspace_create_impl(state, "ws-beta".into(), "Beta".into()).unwrap();

        let col_a = Collection::new("col-a", "ws-alpha", "Col A").unwrap();
        let col_b = Collection::new("col-b", "ws-beta", "Col B").unwrap();
        let fld_a = Folder::new("fld-a", "col-a", "Folder A").unwrap();
        let fld_b = Folder::new("fld-b", "col-b", "Folder B").unwrap();
        let mut req_a = Request::new("req-a", "ws-alpha", "Get A", "https://a.example").unwrap();
        req_a.collection_id = Some(col_a.id.clone());
        req_a.folder_id = Some(fld_a.id.clone());
        let mut req_b = Request::new("req-b", "ws-beta", "Get B", "https://b.example").unwrap();
        req_b.collection_id = Some(col_b.id.clone());
        req_b.folder_id = Some(fld_b.id.clone());

        let store = state.db().conn().unwrap();
        write(&store, |tx| workspace::save_collection(tx, &col_a)).unwrap();
        write(&store, |tx| workspace::save_collection(tx, &col_b)).unwrap();
        write(&store, |tx| workspace::save_folder(tx, &fld_a)).unwrap();
        write(&store, |tx| workspace::save_folder(tx, &fld_b)).unwrap();
        write(&store, |tx| workspace::save_request(tx, &req_a)).unwrap();
        write(&store, |tx| workspace::save_request(tx, &req_b)).unwrap();
    }

    #[test]
    fn reads_stay_isolated_per_workspace_and_attach_revisions() {
        let state = AppState::open_in_memory().unwrap();
        seed_two_workspaces(&state);

        let raw_folders_a = workspace::list_workspace_folders(
            &state.db().conn().unwrap(),
            &WorkspaceId::new("ws-alpha").unwrap(),
        )
        .unwrap();
        let folders_a = workspace_folder_list_impl(&state, "ws-alpha").unwrap();
        assert_eq!(folders_a.len(), 1);
        assert_eq!(folders_a[0].id.as_str(), "fld-a");
        assert_eq!(
            folders_a[0].revision.as_deref(),
            Some(folder_revision(&raw_folders_a[0]).as_str())
        );
        assert_eq!(
            folders_a[0].revision.as_deref(),
            Some(folder_revision(&folders_a[0]).as_str())
        );
        let folders_b = workspace_folder_list_impl(&state, "ws-beta").unwrap();
        assert_eq!(folders_b.len(), 1);
        assert_eq!(folders_b[0].id.as_str(), "fld-b");

        let rows_a = request_sidebar_rows_impl(&state, "ws-alpha").unwrap();
        assert_eq!(rows_a.len(), 1);
        assert_eq!(rows_a[0].id, "req-a");

        assert!(
            request_get_impl(&state, "ws-alpha", "req-b")
                .unwrap()
                .is_none(),
            "cross-workspace get must return None"
        );
        let raw_a = request_get_impl(&state, "ws-alpha", "req-a")
            .unwrap()
            .expect("req-a exists in ws-alpha");
        assert!(raw_a.revision.is_none());

        let rev_a = request_get_with_revision_impl(&state, "ws-alpha", "req-a")
            .unwrap()
            .expect("req-a exists with revision");
        assert_eq!(
            rev_a.revision.as_deref(),
            Some(request_revision(&raw_a).as_str())
        );
        assert_eq!(
            rev_a.revision.as_deref(),
            Some(request_revision(&rev_a).as_str())
        );
        let mut touched = rev_a.clone();
        touched.agent_touched_ms = Some(1_700_000_000_000);
        assert_eq!(
            request_revision(&touched),
            request_revision(&raw_a),
            "non-content fields like agent_touched_ms and revision must not change request_revision"
        );
    }

    #[test]
    fn any_workspace_lookup_falls_back_when_known_workspace_is_stale_or_invalid() {
        let state = AppState::open_in_memory().unwrap();
        seed_two_workspaces(&state);

        // Stale workspace hint (request lives in ws-beta, hint says ws-alpha) must fall back.
        let found_stale = request_get_any_workspace_impl(&state, "req-b", Some("ws-alpha"))
            .unwrap()
            .expect("stale hint must fall back to owning workspace");
        assert_eq!(found_stale.workspace_id.as_str(), "ws-beta");
        assert_eq!(
            found_stale.revision.as_deref(),
            Some(request_revision(&found_stale).as_str())
        );
        // Invalid workspace hint must also fall back.
        let found_invalid_hint = request_get_any_workspace_impl(&state, "req-b", Some(""))
            .unwrap()
            .expect("invalid hint must fall back to owning workspace");
        assert_eq!(found_invalid_hint.workspace_id.as_str(), "ws-beta");

        // No hint resolves directly via request_workspace.
        let found_none = request_get_any_workspace_impl(&state, "req-a", None)
            .unwrap()
            .expect("unhinted lookup finds req-a");
        assert_eq!(found_none.workspace_id.as_str(), "ws-alpha");

        // Missing request returns Ok(None); invalid id propagates AppError.
        assert!(
            request_get_any_workspace_impl(&state, "req-missing", Some("ws-alpha"))
                .unwrap()
                .is_none()
        );
        assert!(request_get_any_workspace_impl(&state, "", None).is_err());
        assert!(workspace_folder_list_impl(&state, "").is_err());
    }
}
