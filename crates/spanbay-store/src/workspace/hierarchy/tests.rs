//! Storage tests for workspaces, collections, folders, and requests.

use crate::{PlacementFault, StorageError};
use rusqlite::Connection;
use spanbay_model::models::Assertion;
use spanbay_model::{
    ApiKeyLocation, AuthConfig, Collection, CollectionId, Environment, EnvironmentVariable,
    ExecutionHistoryEntry, Folder, FolderId, HttpMethod, KeyValue, ProtocolKind, Request,
    RequestBody, RequestId, Workspace, WorkspaceId,
};

use crate::Db;
use crate::{workspace, write};

#[test]
fn hierarchy_entities_round_trip_list_touch_and_cascade() {
    let store = Db::open_in_memory().unwrap().conn().unwrap();
    assert!(Workspace::new("ws_invalid", "   ").is_err());
    assert_eq!(super::workspace_count(&store).unwrap(), 0);

    let billing = Workspace::new("ws_billing", " Billing APIs ").unwrap();
    let identity = Workspace::new("ws_identity", "Identity APIs").unwrap();
    write(&store, |tx| workspace::save_workspace(tx, &billing)).unwrap();
    write(&store, |tx| workspace::save_workspace(tx, &identity)).unwrap();
    assert_eq!(
        workspace::get_workspace(&store, &billing.id).unwrap(),
        Some(billing.clone())
    );

    assert!(
        write(&store, |tx| workspace::rename_workspace(
            tx,
            &identity.id,
            "Identity"
        ))
        .unwrap()
    );
    assert_eq!(
        workspace::get_workspace(&store, &identity.id)
            .unwrap()
            .map(|w| w.name),
        Some("Identity".to_owned())
    );
    assert!(
        !write(&store, |tx| workspace::rename_workspace(
            tx,
            &WorkspaceId::new("ws_missing").unwrap(),
            "Ghost"
        ))
        .unwrap()
    );
    assert!(write(&store, |tx| workspace::touch_workspace(tx, &identity.id)).unwrap());
    assert!(
        !write(&store, |tx| workspace::touch_workspace(
            tx,
            &WorkspaceId::new("ws_missing").unwrap()
        ))
        .unwrap()
    );
    assert_eq!(
        workspace::list_workspaces(&store)
            .unwrap()
            .into_iter()
            .map(|w| w.id)
            .collect::<Vec<_>>(),
        vec![identity.id.clone(), billing.id.clone()]
    );

    let mut collection =
        Collection::new("col_billing", billing.id.as_str(), "Billing Collection").unwrap();
    collection.description = "Reusable billing calls".into();
    collection.auth = AuthConfig::Basic {
        username: "user".into(),
        password_ref: "{{password}}".into(),
    };
    collection.variables = vec![
        EnvironmentVariable::plain("baseUrl", "https://api.example.com").unwrap(),
        EnvironmentVariable::masked("token", "local-secret").unwrap(),
    ];
    collection.pre_request_script = "pm.test('pre', () => {});".into();
    collection.test_script = "console.log('done');".into();
    collection.position = 2;
    write(&store, |tx| workspace::save_collection(tx, &collection)).unwrap();
    assert_eq!(
        workspace::get_collection(&store, &billing.id, &collection.id).unwrap(),
        Some(collection.clone())
    );

    let mut parent = Folder::new("fold_parent", collection.id.as_str(), "Billing").unwrap();
    parent.description = "Invoice endpoints".into();
    parent.auth = AuthConfig::ApiKey {
        key: "X-Key".into(),
        value_ref: "{{key}}".into(),
        location: ApiKeyLocation::Header,
    };
    parent.pre_request_script = "console.log('folder');".into();
    parent.test_script = "pm.test('folder', () => {});".into();
    parent.position = 3;
    let child = Folder::new("fold_child", collection.id.as_str(), "Invoices")
        .unwrap()
        .with_parent(parent.id.as_str())
        .unwrap();
    write(&store, |tx| workspace::save_folder(tx, &parent)).unwrap();
    write(&store, |tx| workspace::save_folder(tx, &child)).unwrap();
    assert_eq!(
        workspace::get_folder(&store, &billing.id, &parent.id).unwrap(),
        Some(parent.clone())
    );
    assert_eq!(
        workspace::get_folder(&store, &billing.id, &child.id).unwrap(),
        Some(child.clone())
    );

    let mut request = Request::new(
        "req_list_invoices",
        billing.id.as_str(),
        "List invoices",
        "{{baseUrl}}/v1/invoices",
    )
    .unwrap()
    .with_collection(collection.id.as_str())
    .unwrap()
    .with_folder(child.id.as_str())
    .unwrap();
    request.protocol = ProtocolKind::Graphql;
    request.method = HttpMethod::Post;
    request.query_params.push(KeyValue {
        key: "customer_id".into(),
        value: "{{customerId}}".into(),
        enabled: true,
        description: None,
    });
    request.headers.push(KeyValue {
        key: "Authorization".into(),
        value: "Bearer {{token}}".into(),
        enabled: true,
        description: None,
    });
    request.auth = AuthConfig::Bearer {
        token_ref: "secret://env/token".into(),
    };
    request.body = RequestBody::Graphql {
        query: "query AccountSummary { account { id } }".into(),
        variables_json: Some("{\"customerId\":\"{{customerId}}\"}".into()),
        operation_name: Some("AccountSummary".into()),
    };
    request.assertions = vec![
        Assertion::StatusEquals { value: 200 },
        Assertion::StatusIn {
            values: vec![200, 201],
        },
        Assertion::HeaderExists {
            key: "Content-Type".into(),
        },
        Assertion::JsonPathEquals {
            path: "data.items[0].id".into(),
            value: serde_json::json!("inv_1"),
        },
        Assertion::ResponseTimeLessThanMs { value: 800 },
    ];
    request.network_options.retry_count = 1;
    request.network_options.send_cookies = false;
    write(&store, |tx| workspace::save_request(tx, &request)).unwrap();
    assert_eq!(
        workspace::get_request(&store, &billing.id, &request.id).unwrap(),
        Some(request.clone())
    );
    assert_eq!(
        workspace::list_collections(&store, billing.id.as_str()).unwrap(),
        vec![collection.clone()]
    );
    assert_eq!(
        workspace::list_folders(&store, &billing.id, &collection.id)
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        workspace::list_requests(&store, billing.id.as_str()).unwrap(),
        vec![request.clone()]
    );

    let mut bad_req = request.clone();
    bad_req.assertions = vec![Assertion::HeaderEquals {
        key: "  ".into(),
        value: "application/json".into(),
    }];
    assert!(write(&store, |tx| workspace::save_request(tx, &bad_req)).is_err());

    let env = Environment::new("env_staging", billing.id.as_str(), "Staging").unwrap();
    write(&store, |tx| workspace::save_environment(tx, &env)).unwrap();
    assert_eq!(
        workspace::list_environments(&store, billing.id.as_str()).unwrap(),
        vec![env.clone()]
    );
    assert!(
        workspace::list_environments(&store, identity.id.as_str())
            .unwrap()
            .is_empty()
    );

    let history = ExecutionHistoryEntry::from_success(
        "hist_list",
        &request,
        Some(env.id.as_str()),
        200,
        "OK",
        "https://api.example.com/v1",
        42,
        "{\"ok\":true}",
        11,
        1,
        "1700000000000",
    )
    .unwrap();
    write(&store, |tx| {
        workspace::save_execution_history(tx, &history, workspace::HISTORY_RETENTION_PER_WORKSPACE)
    })
    .unwrap();

    // Deleting folder unfiles child request; deleting workspace cascades everything.
    assert!(
        write(&store, |tx| workspace::delete_folder(
            tx,
            &billing.id,
            &child.id
        ))
        .unwrap()
    );
    assert_eq!(
        workspace::get_request(&store, &billing.id, &request.id)
            .unwrap()
            .unwrap()
            .folder_id,
        None
    );
    assert!(write(&store, |tx| workspace::delete_workspace(tx, &billing.id)).unwrap());
    assert!(!write(&store, |tx| workspace::delete_workspace(tx, &billing.id)).unwrap());
    assert_eq!(workspace::get_workspace(&store, &billing.id).unwrap(), None);
    assert!(
        workspace::list_collections(&store, billing.id.as_str())
            .unwrap()
            .is_empty()
    );
    assert!(
        workspace::list_requests(&store, billing.id.as_str())
            .unwrap()
            .is_empty()
    );
    assert!(
        workspace::list_environments(&store, billing.id.as_str())
            .unwrap()
            .is_empty()
    );
    assert!(
        workspace::list_execution_history(&store, billing.id.as_str(), 20)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn imported_collection_saves_nested_folders_and_rolls_back_on_error_or_cycle() {
    let store = Db::open_in_memory().unwrap().conn().unwrap();
    let workspace = Workspace::new("ws_import", "Import").unwrap();
    let collection = Collection::new("col_import", workspace.id.as_str(), "Import").unwrap();
    let parent = Folder::new("fold_parent", collection.id.as_str(), "Parent").unwrap();
    let child = Folder::new("fold_child", collection.id.as_str(), "Child")
        .unwrap()
        .with_parent(parent.id.as_str())
        .unwrap();
    let request = Request::new(
        "req_import",
        workspace.id.as_str(),
        "Request",
        "https://example.com",
    )
    .unwrap()
    .with_collection(collection.id.as_str())
    .unwrap()
    .with_folder(child.id.as_str())
    .unwrap();
    write(&store, |tx| workspace::save_workspace(tx, &workspace)).unwrap();

    write(&store, |tx| {
        workspace::save_imported_collection(
            tx,
            &collection,
            &[child.clone(), parent.clone()],
            std::slice::from_ref(&request),
        )
    })
    .unwrap();
    assert_eq!(
        workspace::get_collection(&store, &workspace.id, &collection.id).unwrap(),
        Some(collection.clone())
    );
    assert_eq!(
        workspace::get_folder(&store, &workspace.id, &child.id).unwrap(),
        Some(child)
    );
    assert_eq!(
        workspace::get_request(&store, &workspace.id, &request.id).unwrap(),
        Some(request.clone())
    );

    // Folder cycle rolls back.
    let col_cycle = Collection::new("col_cycle", workspace.id.as_str(), "Cycle").unwrap();
    let f1 = Folder::new("f1", col_cycle.id.as_str(), "F1")
        .unwrap()
        .with_parent("f2")
        .unwrap();
    let f2 = Folder::new("f2", col_cycle.id.as_str(), "F2")
        .unwrap()
        .with_parent("f1")
        .unwrap();
    assert!(matches!(
        write(&store, |tx| workspace::save_imported_collection(
            tx,
            &col_cycle,
            &[f1, f2],
            &[]
        )),
        Err(StorageError::InvalidFolderMove { .. })
    ));
    assert_eq!(
        workspace::get_collection(&store, &workspace.id, &col_cycle.id).unwrap(),
        None
    );

    // Database failure on request insert rolls back collection update.
    let mut updated = collection.clone();
    updated.name = "Changed".into();
    let mut failing_req = request;
    failing_req.id = RequestId::new("req_fail").unwrap();
    let new_folder = Folder::new("fold_new", collection.id.as_str(), "New").unwrap();
    failing_req.folder_id = Some(new_folder.id.clone());
    let mut first_request = failing_req.clone();
    first_request.id = RequestId::new("req_first").unwrap();
    store
        .execute_batch(
            "CREATE TRIGGER fail_import_request BEFORE INSERT ON requests
             WHEN NEW.id = 'req_fail' BEGIN SELECT RAISE(ABORT, 'import failure'); END;",
        )
        .unwrap();
    assert!(matches!(
        write(&store, |tx| workspace::save_imported_collection(
            tx,
            &updated,
            std::slice::from_ref(&new_folder),
            &[first_request.clone(), failing_req]
        )),
        Err(StorageError::Sqlite(_))
    ));
    assert_eq!(
        workspace::get_collection(&store, &workspace.id, &collection.id).unwrap(),
        Some(collection)
    );
    assert_eq!(
        workspace::get_folder(&store, &workspace.id, &new_folder.id).unwrap(),
        None
    );
    assert_eq!(
        workspace::get_request(&store, &workspace.id, &first_request.id).unwrap(),
        None
    );
}

#[test]
fn moves_placement_validation_and_workspace_isolation() {
    let store = Db::open_in_memory().unwrap().conn().unwrap();
    let owner = Workspace::new("ws_owner", "Owner").unwrap();
    let other = Workspace::new("ws_other", "Other").unwrap();
    write(&store, |tx| workspace::save_workspace(tx, &owner)).unwrap();
    write(&store, |tx| workspace::save_workspace(tx, &other)).unwrap();

    let col1 = Collection::new("col_1", "ws_owner", "One").unwrap();
    let col2 = Collection::new("col_2", "ws_owner", "Two").unwrap();
    let foreign_col = Collection::new("col_foreign", "ws_other", "Foreign").unwrap();
    write(&store, |tx| workspace::save_collection(tx, &col1)).unwrap();
    write(&store, |tx| workspace::save_collection(tx, &col2)).unwrap();
    write(&store, |tx| workspace::save_collection(tx, &foreign_col)).unwrap();

    let parent = Folder::new("fold_parent", "col_1", "Parent").unwrap();
    let child = Folder::new("fold_child", "col_1", "Child")
        .unwrap()
        .with_parent(parent.id.as_str())
        .unwrap();
    let foreign_fold = Folder::new("fold_foreign", "col_foreign", "Foreign").unwrap();
    write(&store, |tx| workspace::save_folder(tx, &parent)).unwrap();
    write(&store, |tx| workspace::save_folder(tx, &child)).unwrap();
    write(&store, |tx| workspace::save_folder(tx, &foreign_fold)).unwrap();

    // Folder cycle and invalid collection placement checks.
    for bad_parent in [
        Some(parent.id.clone()),
        Some(child.id.clone()),
        Some(foreign_fold.id.clone()),
        Some(FolderId::new("fold_missing").unwrap()),
    ] {
        let mut invalid = parent.clone();
        invalid.parent_folder_id = bad_parent;
        assert!(matches!(
            write(&store, |tx| workspace::save_folder(tx, &invalid)),
            Err(StorageError::InvalidFolderMove { .. })
        ));
    }
    let mut wrong_col_folder = parent.clone();
    wrong_col_folder.collection_id = col2.id.clone();
    assert!(matches!(
        write(&store, |tx| workspace::save_folder(tx, &wrong_col_folder)),
        Err(StorageError::InvalidFolderMove {
            fault: PlacementFault::Invalid,
            ..
        })
    ));

    // Request placement faults: missing collection, foreign collection, mismatched folder.
    let mut req = Request::new("req_1", "ws_owner", "R1", "https://a.test").unwrap();
    req.collection_id = Some(CollectionId::new("col_gone").unwrap());
    assert!(matches!(
        write(&store, |tx| workspace::save_request(tx, &req)),
        Err(StorageError::InvalidRequestPlacement {
            fault: PlacementFault::NotFound,
            ..
        })
    ));
    req.collection_id = Some(foreign_col.id.clone());
    assert!(matches!(
        write(&store, |tx| workspace::save_request(tx, &req)),
        Err(StorageError::InvalidRequestPlacement {
            fault: PlacementFault::Conflict,
            ..
        })
    ));
    req.collection_id = Some(col2.id.clone());
    req.folder_id = Some(parent.id.clone());
    assert!(matches!(
        write(&store, |tx| workspace::save_request(tx, &req)),
        Err(StorageError::InvalidRequestPlacement { .. })
    ));

    // Request with folder in same workspace (with and without collection).
    req.collection_id = None;
    write(&store, |tx| workspace::save_request(tx, &req)).unwrap();
    req.collection_id = Some(col1.id.clone());
    req.folder_id = Some(child.id.clone());
    write(&store, |tx| workspace::save_request(tx, &req)).unwrap();

    // Move request updates parent/position and saturates at i64::MAX.
    let moved_req = write(&store, |tx| {
        workspace::move_request(
            tx,
            &owner.id,
            &req.id,
            Some(&col1.id),
            Some(&parent.id),
            Some(i64::MAX),
        )
    })
    .unwrap()
    .unwrap();
    assert_eq!(
        (moved_req.folder_id, moved_req.position),
        (Some(parent.id.clone()), i64::MAX)
    );
    let loose = Request::new("req_loose", "ws_owner", "Loose", "https://a.test/loose").unwrap();
    write(&store, |tx| workspace::save_request(tx, &loose)).unwrap();
    let appended = write(&store, |tx| {
        workspace::move_request(
            tx,
            &owner.id,
            &loose.id,
            Some(&col1.id),
            Some(&parent.id),
            None,
        )
    })
    .unwrap()
    .unwrap();
    assert_eq!(appended.position, i64::MAX);

    write(&store, |tx| {
        workspace::move_request(
            tx,
            &owner.id,
            &req.id,
            Some(&col1.id),
            Some(&child.id),
            Some(1),
        )
    })
    .unwrap();

    // Cross-workspace isolation: reads, saves, moves, and deletes.
    assert!(matches!(
        write(&store, |tx| workspace::save_collection(
            tx,
            &Collection::new("col_1", "ws_other", "Stolen").unwrap()
        )),
        Err(StorageError::ItemWorkspaceMismatch { .. })
    ));
    assert!(matches!(
        write(&store, |tx| workspace::save_folder(
            tx,
            &Folder::new("fold_parent", "col_foreign", "Stolen").unwrap()
        )),
        Err(StorageError::ItemWorkspaceMismatch { .. })
    ));
    assert!(matches!(
        write(&store, |tx| workspace::save_request(
            tx,
            &Request::new("req_1", "ws_other", "Stolen", "https://b.test").unwrap()
        )),
        Err(StorageError::ItemWorkspaceMismatch { .. })
    ));
    assert_eq!(
        workspace::get_collection(&store, &other.id, &col1.id).unwrap(),
        None
    );
    assert_eq!(
        workspace::get_folder(&store, &other.id, &parent.id).unwrap(),
        None
    );
    assert_eq!(
        workspace::get_request(&store, &other.id, &req.id).unwrap(),
        None
    );
    assert!(
        workspace::list_folders(&store, &other.id, &col2.id)
            .unwrap()
            .is_empty()
    );
    assert!(
        !write(&store, |tx| workspace::delete_request(
            tx, &other.id, &req.id
        ))
        .unwrap()
    );
    assert!(
        !write(&store, |tx| workspace::delete_folder(
            tx, &other.id, &parent.id
        ))
        .unwrap()
    );
    assert!(
        !write(&store, |tx| workspace::delete_collection(
            tx, &other.id, &col2.id
        ))
        .unwrap()
    );
    assert!(matches!(
        write(&store, |tx| workspace::move_request(
            tx,
            &owner.id,
            &req.id,
            Some(&foreign_col.id),
            None,
            None
        )),
        Err(StorageError::InvalidRequestPlacement { .. })
    ));
    assert_eq!(
        write(&store, |tx| workspace::move_request(
            tx,
            &other.id,
            &req.id,
            Some(&col1.id),
            None,
            None
        ))
        .unwrap(),
        None
    );
    assert!(
        write(&store, |tx| workspace::delete_request(
            tx, &owner.id, &req.id
        ))
        .unwrap()
    );
    assert!(
        write(&store, |tx| workspace::delete_folder(
            tx, &owner.id, &parent.id
        ))
        .unwrap()
    );
    assert!(
        write(&store, |tx| workspace::delete_collection(
            tx, &owner.id, &col2.id
        ))
        .unwrap()
    );
    assert_eq!(
        workspace::get_request(&store, &owner.id, &req.id).unwrap(),
        None
    );
    assert_eq!(
        workspace::get_folder(&store, &owner.id, &child.id).unwrap(),
        None
    );
    assert_eq!(
        workspace::get_collection(&store, &owner.id, &col2.id).unwrap(),
        None
    );
}

#[test]
fn the_agent_marker_reads_back_on_the_request_and_its_tree_summary_and_survives_a_save() {
    let store = Db::open_in_memory().unwrap().conn().unwrap();
    write(&store, |tx| {
        workspace::save_workspace(tx, &Workspace::new("ws_ag", "Agent").unwrap())
    })
    .unwrap();
    let request = Request::new("req_ag", "ws_ag", "GET /x", "https://api.test/x").unwrap();
    write(&store, |tx| workspace::save_request(tx, &request)).unwrap();
    let workspace = WorkspaceId::new("ws_ag").unwrap();
    let id = RequestId::new("req_ag").unwrap();
    let read = |store: &Connection| {
        (
            workspace::get_request(store, &workspace, &id)
                .unwrap()
                .unwrap()
                .agent_touched_ms,
            workspace::workspace_tree(store, &workspace)
                .unwrap()
                .requests[0]
                .agent_touched_ms,
        )
    };
    assert_eq!(read(&store), (None, None));
    assert!(
        write(&store, |tx| workspace::mark_request_agent_touched(
            tx, "ws_ag", "req_ag", 42
        ))
        .unwrap()
    );
    // A save from the editor does not clear it; only a send from the UI does.
    write(&store, |tx| workspace::save_request(tx, &request)).unwrap();
    assert_eq!(read(&store), (Some(42), Some(42)));
    assert!(
        write(&store, |tx| workspace::clear_request_agent_touched(
            tx, "ws_ag", "req_ag"
        ))
        .unwrap()
    );
    assert_eq!(read(&store), (None, None));
}

#[test]
fn an_invalid_imported_collection_is_rejected_whole() {
    let store = Db::open_in_memory().unwrap().conn().unwrap();
    let ws = Workspace::new("ws_bad_import", "Bad import").unwrap();
    write(&store, |tx| workspace::save_workspace(tx, &ws)).unwrap();
    write(&store, |tx| {
        workspace::save_collection(
            tx,
            &Collection::new("col_elsewhere", ws.id.as_str(), "Elsewhere").unwrap(),
        )
    })
    .unwrap();
    let collection = Collection::new("col_bad", ws.id.as_str(), "Bad").unwrap();
    let folder = |id: &str| Folder::new(id, "col_bad", id).unwrap();
    let request = |id: &str| {
        Request::new(id, ws.id.as_str(), id, "https://a.test")
            .unwrap()
            .with_collection("col_bad")
            .unwrap()
    };
    let loose_request =
        Request::new("req_loose", ws.id.as_str(), "Loose", "https://a.test").unwrap();
    let foreign_folder_request = request("req_foreign_folder")
        .with_folder("fold_absent")
        .unwrap();

    let folder_cases: [(Vec<Folder>, &str); 3] = [
        (
            vec![Folder::new("fold_other", "col_elsewhere", "Other").unwrap()],
            "imported folder must belong to the imported collection",
        ),
        (
            vec![folder("fold_twice"), folder("fold_twice")],
            "imported collection contains duplicate folder IDs",
        ),
        (
            vec![folder("fold_orphan").with_parent("fold_absent").unwrap()],
            "imported folder parent fold_absent not found",
        ),
    ];
    for (folders, message) in folder_cases {
        let error = write(&store, |tx| {
            workspace::save_imported_collection(tx, &collection, &folders, &[])
        })
        .unwrap_err();
        assert!(
            matches!(
                &error,
                StorageError::InvalidFolderMove { reason, fault: PlacementFault::Invalid }
                    if reason == message
            ),
            "{error:?}"
        );
        assert_eq!(
            workspace::get_collection(&store, &ws.id, &collection.id).unwrap(),
            None
        );
    }

    let request_cases: [(Vec<Request>, &str); 3] = [
        (
            vec![loose_request],
            "imported request must belong to the imported collection and its folders",
        ),
        (
            vec![foreign_folder_request],
            "imported request must belong to the imported collection and its folders",
        ),
        (
            vec![request("req_twice"), request("req_twice")],
            "imported collection contains duplicate request IDs",
        ),
    ];
    for (requests, message) in request_cases {
        let error = write(&store, |tx| {
            workspace::save_imported_collection(tx, &collection, &[], &requests)
        })
        .unwrap_err();
        assert!(
            matches!(
                &error,
                StorageError::InvalidRequestPlacement { reason, fault: PlacementFault::Invalid }
                    if reason == message
            ),
            "{error:?}"
        );
        assert_eq!(
            workspace::get_collection(&store, &ws.id, &collection.id).unwrap(),
            None
        );
        assert!(
            workspace::get_request(&store, &ws.id, &requests[0].id)
                .unwrap()
                .is_none()
        );
    }
}

#[test]
fn sidebar_rows_keep_full_urls_and_follow_saves_and_moves() {
    let store = Db::open_in_memory().unwrap().conn().unwrap();
    let workspace = Workspace::new("sidebar-ws", "Sidebar").unwrap();
    let other = Workspace::new("sidebar-other", "Other").unwrap();
    write(&store, |tx| workspace::save_workspace(tx, &workspace)).unwrap();
    write(&store, |tx| workspace::save_workspace(tx, &other)).unwrap();
    let collection = Collection::new("sidebar-col", workspace.id.as_str(), "Collection").unwrap();
    write(&store, |tx| workspace::save_collection(tx, &collection)).unwrap();
    let folder = Folder::new("sidebar-folder", collection.id.as_str(), "Folder").unwrap();
    write(&store, |tx| workspace::save_folder(tx, &folder)).unwrap();
    let url = format!("https://example.test/{}tail", "a".repeat(280));
    let mut request = Request::new("sidebar-req", workspace.id.as_str(), "Before", &url)
        .unwrap()
        .with_collection(collection.id.as_str())
        .unwrap()
        .with_folder(folder.id.as_str())
        .unwrap();
    request.body = RequestBody::Json {
        content: format!("{{\"data\":\"{}\"}}", "x".repeat(4096)),
    };
    write(&store, |tx| workspace::save_request(tx, &request)).unwrap();
    assert_eq!(
        workspace::request_workspace(&store, &request.id).unwrap(),
        Some(workspace.id.clone())
    );
    assert!(
        workspace::get_request(&store, &other.id, &request.id)
            .unwrap()
            .is_none()
    );
    assert_eq!(
        workspace::list_request_sidebar_rows(&store, &workspace.id).unwrap(),
        vec![spanbay_model::SidebarRequest::from(&request)]
    );
    assert_eq!(
        workspace::workspace_tree(&store, &workspace.id)
            .unwrap()
            .requests[0]
            .url
            .chars()
            .count(),
        256
    );

    request.name = "After".to_owned();
    write(&store, |tx| workspace::save_request(tx, &request)).unwrap();
    let moved = write(&store, |tx| {
        workspace::move_request(tx, &workspace.id, &request.id, None, None, None)
    })
    .unwrap()
    .unwrap();
    assert_eq!(
        workspace::list_request_sidebar_rows(&store, &workspace.id).unwrap(),
        vec![spanbay_model::SidebarRequest::from(&moved)]
    );
    assert_eq!(
        workspace::list_request_sidebar_rows(&store, &workspace.id).unwrap()[0].url,
        url
    );
}
