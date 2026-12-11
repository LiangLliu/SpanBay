//! The mock servers' hit history writer the state owns.
//!
//! Single responsibility: persist the history rows the mock servers produce, one transaction per
//! batch, on the writer thread `MockHistoryWriter` runs.

use spanbay_base::logging::{LogLevel, log_line};
use spanbay_model::{ExecutionHistoryEntry, WorkspaceId};
use spanbay_store::{Db, workspace};
use spanbay_workbench::mock::{HISTORY_QUEUE_CAPACITY, MockHistoryWriter};

/// Builds the store-backed mock hit history writer (one connection borrow per batch).
///
/// # Errors
/// Returns an I/O error if the writer thread cannot be spawned.
pub fn mock_history_writer(db: Db) -> std::io::Result<MockHistoryWriter> {
    MockHistoryWriter::spawn(HISTORY_QUEUE_CAPACITY, move |rows| {
        persist_mock_history_rows(&db, rows);
    })
}

/// Writes one batch of mock hits in one transaction, skipping rows whose workspace was deleted
/// meanwhile. Failures are logged and dropped so history never disturbs mock serving.
fn persist_mock_history_rows(db: &Db, rows: &[ExecutionHistoryEntry]) {
    let result = db.write(|tx| {
        let mut known: Vec<(&WorkspaceId, bool)> = Vec::new();
        for row in rows {
            if known.iter().all(|(id, _)| *id != &row.workspace_id) {
                let exists = workspace::get_workspace(tx, &row.workspace_id)
                    .ok()
                    .flatten()
                    .is_some();
                known.push((&row.workspace_id, exists));
            }
        }
        let is_live = |row: &ExecutionHistoryEntry| {
            known
                .iter()
                .any(|(id, exists)| *exists && *id == &row.workspace_id)
        };
        if rows.iter().all(is_live) {
            workspace::save_execution_history_batch(
                tx,
                rows,
                workspace::HISTORY_RETENTION_PER_WORKSPACE,
            )
        } else {
            let live: Vec<ExecutionHistoryEntry> =
                rows.iter().filter(|row| is_live(row)).cloned().collect();
            workspace::save_execution_history_batch(
                tx,
                &live,
                workspace::HISTORY_RETENTION_PER_WORKSPACE,
            )
        }
    });
    if let Err(error) = result {
        log_line(
            LogLevel::Warn,
            "mock.history",
            &format!("could not record {} mock hits: {error}", rows.len()),
        );
    }
}

#[cfg(test)]
mod tests {
    use spanbay_model::HistoryFilter;
    use spanbay_model::models::{HistorySource, Request, Workspace};

    use super::*;

    #[test]
    fn mock_history_writer_persists_live_workspaces_and_skips_deleted_ones() {
        let db = Db::open_in_memory().unwrap();
        db.write(|tx| workspace::save_workspace(tx, &Workspace::new("ws_mock", "Mock").unwrap()))
            .unwrap();
        let writer = mock_history_writer(db.clone()).unwrap();
        let mk_row = |ws: &str, n: usize| {
            let req = Request::new(
                format!("req_{n}"),
                ws,
                format!("GET /n{n}"),
                format!("http://127.0.0.1:4010/n{n}"),
            )
            .unwrap();
            let mut row = ExecutionHistoryEntry::from_success(
                format!("hist_mock_{n}"),
                &req,
                None,
                200,
                "OK",
                format!("http://127.0.0.1:4010/n{n}"),
                1,
                "ok",
                2,
                1,
                format!("2026-01-01T00:00:{:02}Z", n % 60),
            )
            .unwrap();
            row.request_id = None;
            row.source = HistorySource::Mock;
            row.source_name = "Orders mock".into();
            row.source_id = "mock_flow".into();
            row
        };
        writer.submit(mk_row("ws_gone", 1));
        for n in 2..=151 {
            writer.submit(mk_row("ws_mock", n));
        }
        writer.flush();
        let live = workspace::query_execution_history(
            &db.conn().unwrap(),
            "ws_mock",
            &HistoryFilter::default(),
            200,
            None,
        )
        .unwrap()
        .entries;
        let gone = workspace::query_execution_history(
            &db.conn().unwrap(),
            "ws_gone",
            &HistoryFilter::default(),
            200,
            None,
        )
        .unwrap()
        .entries;
        assert_eq!(live.len(), 150);
        assert!(gone.is_empty());
    }
}
