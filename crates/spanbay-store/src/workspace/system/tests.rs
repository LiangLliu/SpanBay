use super::*;
use crate::Db;
use crate::{workspace, write};
use spanbay_model::items::MockServer;
use spanbay_model::{Request, Workspace};

#[test]
fn counts_requests_and_mock_servers_per_workspace() {
    let store = Db::open_in_memory()
        .unwrap()
        .conn()
        .expect("in-memory store");
    let workspace = Workspace::new("ws-a", "Alpha").expect("valid workspace");
    let other = Workspace::new("ws-b", "Beta").expect("valid workspace");
    write(&store, |tx| workspace::save_workspace(tx, &workspace)).expect("save ws-a");
    write(&store, |tx| workspace::save_workspace(tx, &other)).expect("save ws-b");
    assert_eq!(
        count_workspace_items(&store, "ws-a").expect("empty counts"),
        (0, 0)
    );

    let req1 = Request::new("req-1", "ws-a", "Get Orders", "https://example.com/orders")
        .expect("valid request");
    let req2 = Request::new(
        "req-2",
        "ws-a",
        "Create Order",
        "https://example.com/orders",
    )
    .expect("valid request");
    write(&store, |tx| workspace::save_request(tx, &req1)).expect("save req-1");
    write(&store, |tx| workspace::save_request(tx, &req2)).expect("save req-2");

    let mock1 = MockServer {
        id: "mock-1".into(),
        workspace_id: workspace.id.clone(),
        name: "Orders Mock".into(),
        port: 3101,
        endpoint_prefix: String::new(),
        latency_ms: 0,
        cors_enabled: true,
        headers: Vec::new(),
        routes: Vec::new(),
        data_buckets: Vec::new(),
        callbacks: Vec::new(),
        proxy_enabled: false,
        proxy_base_url: String::new(),
        proxy_remove_prefix: false,
        proxy_req_headers: Vec::new(),
        proxy_res_headers: Vec::new(),
        updated_at_ms: 100,
        environment_id: None,
    };
    write(&store, |tx| workspace::save_mock_server(tx, &mock1)).expect("save mock-1");

    assert_eq!(
        count_workspace_items(&store, "ws-a").expect("ws-a counts"),
        (2, 1)
    );
    assert_eq!(
        count_workspace_items(&store, "ws-b").expect("ws-b counts"),
        (0, 0)
    );
}
