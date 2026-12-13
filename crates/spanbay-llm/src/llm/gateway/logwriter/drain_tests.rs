use std::sync::Arc;
use std::time::{Duration, Instant};

use spanbay_model::settings::Settings;
use spanbay_store::Db;

use super::super::tests::Harness;
use crate::llm::runtime::LlmRuntime;
use crate::llm::{
    records::{LogPage, RequestLogEntry},
    store,
};

/// A dropped runtime must not lose the rows it queued: each job carries the runtime until
/// the writer stored it.
#[test]
fn a_dropped_runtime_flushes_every_queued_row() {
    let h = Harness::build(|_| {});
    let path = h.path.clone();
    let llm = Arc::new(
        LlmRuntime::new(
            Db::open(path.clone()).unwrap(),
            Arc::new(Settings::default()),
            Arc::clone(h.llm.secrets()),
        )
        .unwrap(),
    );
    let queue = llm.log_with(256).unwrap();
    for index in 0..24 {
        queue.submit(super::LogJob::from_entry(RequestLogEntry {
            ts_ms: super::now_ms(),
            source: "gateway".into(),
            provider_id: Some("p".into()),
            status: 200,
            outcome: "success".into(),
            requested_model: "m".into(),
            request_id: Some(format!("rq-drain-{index}")),
            input_tokens: Some(10),
            ..RequestLogEntry::default()
        }));
    }
    drop(queue);
    drop(llm);

    let reader = Db::open(path).unwrap().conn().unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let page = store::list_log(
            &reader,
            &LogPage {
                limit: 64,
                ..LogPage::default()
            },
        )
        .unwrap();
        if page.len() == 24 {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "queued rows were lost: {} of 24",
            page.len()
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}
