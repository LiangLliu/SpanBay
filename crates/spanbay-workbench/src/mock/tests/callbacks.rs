//! Response callback tests.

use std::sync::atomic::{AtomicUsize, Ordering};

use spanbay_model::items::MockCallback;
use spanbay_model::models::{HttpMethod, KeyValue};

use super::super::callbacks::CallbackSlot;
use super::super::server::MockServerManager;
use super::support::*;

#[test]
fn callbacks_fire_with_sanitized_headers_and_bounded_slots() {
    static COUNTER: AtomicUsize = AtomicUsize::new(0);
    let first = CallbackSlot::acquire(&COUNTER, 2).expect("first slot");
    let second = CallbackSlot::acquire(&COUNTER, 2).expect("second slot");
    assert!(CallbackSlot::acquire(&COUNTER, 2).is_none());
    assert_eq!(COUNTER.load(Ordering::SeqCst), 2);
    drop(first);
    let third = CallbackSlot::acquire(&COUNTER, 2).expect("slot freed by drop");
    drop((second, third));
    assert_eq!(COUNTER.load(Ordering::SeqCst), 0);

    let collector_manager = MockServerManager::new();
    let mut collector = server(vec![route(
        "route_collect",
        "POST",
        "/collect",
        vec![response("resp_collect", 200, "collected", vec![])],
    )]);
    collector.id = "mock_collector".into();
    let collector_addr = collector_manager.start(collector).expect("collector");

    let mut config = server(vec![{
        let mut route = route(
            "route_trigger",
            "GET",
            "/trigger",
            vec![response("resp_trigger", 200, "ok", vec![])],
        );
        route.responses[0].callback_ids = vec!["callback_1".into()];
        route
    }]);
    config.callbacks = vec![MockCallback {
        id: "callback_1".into(),
        name: "collect".into(),
        documentation: String::new(),
        method: HttpMethod::Post,
        url: format!("http://{collector_addr}/collect"),
        delay_ms: 0,
        headers: vec![
            KeyValue {
                key: "x-ok\r\nEvil".into(),
                value: "v\r\nx-injected: 1".into(),
                enabled: true,
                description: None,
            },
            KeyValue {
                key: "Content-Length".into(),
                value: "999".into(),
                enabled: true,
                description: None,
            },
        ],
        body: r#"{"fired":true}"#.into(),
    }];

    let manager = MockServerManager::new();
    let bound = manager.start(config).expect("server should start");
    assert_eq!(get(bound, "/trigger").2, "ok");

    wait_until("the callback to reach the collector", || {
        !collector_manager.logs("mock_collector").is_empty()
    });
    let logs = collector_manager.logs("mock_collector");
    assert_eq!(logs.len(), 1);
    assert_eq!(logs[0].request_body, r#"{"fired":true}"#);
    let value_of = |name: &str| {
        logs[0]
            .request_headers
            .iter()
            .find(|h| h.key == name)
            .map(|h| h.value.as_str())
    };
    assert_eq!(value_of("x-okevil"), Some("vx-injected: 1"));
    assert_eq!(value_of("x-injected"), None);
    assert_eq!(value_of("content-length"), Some("14"));
}

#[test]
fn callback_results_land_on_the_log_row_and_the_live_stream() {
    use std::sync::{Arc, Mutex};

    use spanbay_model::events::{EventSink, MockLogEvent};

    let collector_manager = MockServerManager::new();
    let mut collector = server(vec![route(
        "route_collect",
        "POST",
        "/collect",
        vec![response("resp_collect", 204, "", vec![])],
    )]);
    collector.id = "mock_collector".into();
    let collector_addr = collector_manager.start(collector).expect("collector");

    let callback = |id: &str, url: String| MockCallback {
        id: id.into(),
        name: id.into(),
        documentation: String::new(),
        method: HttpMethod::Post,
        url,
        delay_ms: 0,
        headers: Vec::new(),
        body: String::new(),
    };
    let mut config = server(vec![{
        let mut route = route(
            "route_trigger",
            "GET",
            "/trigger",
            vec![response("resp_trigger", 200, "ok", vec![])],
        );
        route.responses[0].callback_ids = vec!["cb_ok".into(), "cb_bad".into()];
        route
    }]);
    config.callbacks = vec![
        callback("cb_ok", format!("http://{collector_addr}/collect")),
        callback("cb_bad", "not a url".into()),
    ];
    let manager = MockServerManager::new();
    let bound = manager.start(config).expect("server should start");
    let streamed = Arc::new(Mutex::new(Vec::new()));
    let sink = {
        let streamed = Arc::clone(&streamed);
        Arc::new(move |event: MockLogEvent| {
            if let MockLogEvent::Callback { log_id, result } = event {
                streamed.lock().unwrap().push((log_id, result.name));
            }
            true
        }) as Arc<dyn EventSink<MockLogEvent>>
    };
    manager.subscribe_logs("mock_flow", sink).unwrap();
    assert_eq!(get(bound, "/trigger").2, "ok");

    wait_until("both callback results", || {
        manager.logs("mock_flow")[0].callbacks.len() == 2
    });
    let row = &manager.logs("mock_flow")[0];
    let by_name = |name: &str| row.callbacks.iter().find(|c| c.name == name).unwrap();
    assert_eq!(by_name("cb_ok").status, Some(204));
    assert_eq!(by_name("cb_bad").error.as_deref(), Some("invalid URL"));
    wait_until("both results streamed", || {
        streamed.lock().unwrap().len() == 2
    });
    assert!(streamed.lock().unwrap().iter().all(|(id, _)| id == &row.id));
}

#[test]
fn self_and_cyclic_callbacks_stop_without_looping() {
    let port = free_port();
    let mut self_cfg = server(vec![{
        let mut r = route(
            "route_self",
            "GET",
            "/loop",
            vec![response("resp_self", 200, "ok", vec![])],
        );
        r.responses[0].callback_ids = vec!["cb_self".into()];
        r
    }]);
    self_cfg.port = port;
    self_cfg.callbacks = vec![MockCallback {
        id: "cb_self".into(),
        name: "self".into(),
        documentation: String::new(),
        method: HttpMethod::Get,
        url: format!("http://127.0.0.1:{port}/loop"),
        delay_ms: 0,
        headers: Vec::new(),
        body: String::new(),
    }];
    let self_mgr = MockServerManager::new();
    let self_bound = self_mgr.start(self_cfg).expect("self server starts");
    assert_eq!(get(self_bound, "/loop").2, "ok");
    let self_logs = self_mgr.logs("mock_flow");
    assert_eq!(self_logs.len(), 1);
    assert!(
        self_logs[0].callbacks[0]
            .error
            .as_deref()
            .is_some_and(|e| e.contains("callback loop"))
    );

    // Two servers calling each other bounce up to MAX_PROXY_HOPS (3) then stop.
    let port_a = free_port();
    let port_b = free_port();
    let make_peer = |id: &str, p: u16, target_p: u16| {
        let mut cfg = server(vec![{
            let mut r = route(
                "route_ping",
                "GET",
                "/ping",
                vec![response("resp_ping", 200, "pong", vec![])],
            );
            r.responses[0].callback_ids = vec!["cb_peer".into()];
            r
        }]);
        cfg.id = id.into();
        cfg.port = p;
        cfg.callbacks = vec![MockCallback {
            id: "cb_peer".into(),
            name: "peer".into(),
            documentation: String::new(),
            method: HttpMethod::Get,
            url: format!("http://127.0.0.1:{target_p}/ping"),
            delay_ms: 0,
            headers: Vec::new(),
            body: String::new(),
        }];
        cfg
    };
    let mgr_a = MockServerManager::new();
    let mgr_b = MockServerManager::new();
    let bound_a = mgr_a
        .start(make_peer("mock_a", port_a, port_b))
        .expect("a starts");
    let _bound_b = mgr_b
        .start(make_peer("mock_b", port_b, port_a))
        .expect("b starts");

    assert_eq!(get(bound_a, "/ping").2, "pong");
    wait_until("cycle stops at hop limit", || {
        mgr_b
            .logs("mock_b")
            .iter()
            .any(|row| row.callbacks.iter().any(|cb| cb.error.is_some()))
    });
    // A(0)->B(1)->A(2)->B(3, stopped): 2 hits on A and 2 hits on B.
    assert_eq!(mgr_a.logs("mock_a").len(), 2);
    assert_eq!(mgr_b.logs("mock_b").len(), 2);
}
