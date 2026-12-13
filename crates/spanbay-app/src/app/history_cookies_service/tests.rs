//! Tests of history paging.

use spanbay_app_state::AppState;
use spanbay_model::{ExecutionHistoryEntry, ExecutionHistoryResultKind, HistoryFilter, Request};
use spanbay_store::{workspace, write};

use super::*;
use crate::app::workspace_create_impl;

fn state_with_workspace() -> AppState {
    let state = AppState::open_in_memory().expect("state opens");
    workspace_create_impl(&state, "ws_1".into(), "Workspace".into()).expect("workspace");
    state
}

#[test]
fn history_page_reports_has_more_in_server_order_and_searches() {
    let state = state_with_workspace();
    let request = Request::new(
        "req_1",
        "ws_1",
        "List users",
        "https://api.example.com/users",
    )
    .expect("request");
    {
        let store = state.db().conn().unwrap();
        write(&store, |tx| workspace::save_request(tx, &request)).expect("save request");
        for index in 0..5 {
            let entry = ExecutionHistoryEntry::from_success(
                format!("hist_{index}"),
                &request,
                None,
                if index == 3 { 0 } else { 200 },
                "OK",
                "https://api.example.com/users",
                10,
                "{}",
                2,
                1,
                format!("170000000000{index}"),
            )
            .expect("entry");
            let entry = if index == 3 {
                ExecutionHistoryEntry {
                    result_kind: ExecutionHistoryResultKind::Failure,
                    request_name: "Broken call".into(),
                    ..entry
                }
            } else {
                entry
            };
            write(&store, |tx| {
                workspace::save_execution_history(
                    tx,
                    &entry,
                    workspace::HISTORY_RETENTION_PER_WORKSPACE,
                )
            })
            .expect("save history");
        }
    }
    let ids = |page: &HistoryPageDto| {
        page.entries
            .iter()
            .map(|entry| entry.id.as_str().to_owned())
            .collect::<Vec<_>>()
    };
    let page = |filter: HistoryFilter, limit, cursor: Option<String>| {
        history_page_impl(&state, "ws_1".into(), filter, limit, cursor).expect("page")
    };

    let first = page(HistoryFilter::default(), Some(2), None);
    assert_eq!(ids(&first), ["hist_4", "hist_3"]);
    assert_eq!(first.total, Some(5));
    assert!(first.next_cursor.is_some());
    let second = page(HistoryFilter::default(), Some(2), first.next_cursor.clone());
    assert_eq!(ids(&second), ["hist_2", "hist_1"]);
    assert_eq!(second.total, None);
    let last = page(
        HistoryFilter::default(),
        Some(2),
        second.next_cursor.clone(),
    );
    assert_eq!(ids(&last), ["hist_0"]);
    assert_eq!(last.next_cursor, None);
    let exact = page(HistoryFilter::default(), Some(5), None);
    assert_eq!((exact.entries.len(), exact.next_cursor), (5, None));
    let default_size = page(HistoryFilter::default(), None, None);
    assert_eq!(default_size.entries.len(), 5);

    let blank = HistoryFilter {
        query: "  ".into(),
        ..HistoryFilter::default()
    };
    assert_eq!(page(blank, Some(10), None).entries.len(), 5);
    let failures = HistoryFilter {
        include_failed: true,
        ..HistoryFilter::default()
    };
    assert_eq!(ids(&page(failures, None, None)), ["hist_3"]);
    let server_errors = HistoryFilter {
        status_classes: vec![5],
        ..HistoryFilter::default()
    };
    assert!(page(server_errors, None, None).entries.is_empty());
    let text = HistoryFilter {
        query: " BROKEN ".into(),
        ..HistoryFilter::default()
    };
    let found = page(text, Some(1), None);
    assert_eq!(
        (ids(&found), found.next_cursor, found.total),
        (vec!["hist_3".to_owned()], None, Some(1))
    );

    let invalid = history_page_impl(
        &state,
        "ws_1".into(),
        HistoryFilter::default(),
        None,
        Some("not-a-cursor".into()),
    )
    .expect_err("a foreign cursor is rejected");
    assert!(
        matches!(invalid, AppError::Validation { .. }),
        "{invalid:?}"
    );

    let cleared = crate::app::history_clear_filtered_impl(
        &state,
        "ws_1".into(),
        HistoryFilter {
            query: "broken".into(),
            ..HistoryFilter::default()
        },
    )
    .expect("clear filtered");
    assert_eq!(cleared, 1);
    assert_eq!(page(HistoryFilter::default(), None, None).entries.len(), 4);
}
