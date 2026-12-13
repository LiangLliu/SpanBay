//! Run lists, the "Last run" line, a run's cells and recovery of interrupted runs.

use spanbay_app_state::AppState;
use spanbay_store::write;

use super::support::{empty_input, healthy, open_state, quick, run_ok, upstream};
use crate::{RecoveredRun, llm_probe_recover_impl, llm_probe_results_impl};

fn interrupt(state: &AppState, run_id: &str, dropped: &[&str]) {
    let store = state.db().conn().unwrap();
    let connection = &*store;
    let mut doc = spanbay_llm::llm::store::get_probe_run(connection, run_id)
        .unwrap()
        .unwrap()
        .summary;
    doc.as_object_mut().unwrap().remove("totals");
    write(connection, |tx| {
        spanbay_llm::llm::store::reopen_probe_run(tx, run_id, &doc, dropped)
    })
    .unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn interrupted_runs_recover_and_resume_remaining_cells() {
    let (_dir, state) = open_state();
    let a = upstream(&state, "a", healthy).await;
    let (first, _) = run_ok(&state, quick(a.items(&["a1", "a2"]))).await;
    interrupt(&state, &first.run_id, &["stream"]);

    let recovered = llm_probe_recover_impl(&state).unwrap();
    assert_eq!(
        recovered,
        [RecoveredRun {
            run_id: first.run_id.clone(),
            provider_id: Some("a".to_owned()),
            not_tested: 2,
        }]
    );
    let row = spanbay_llm::llm::store::get_probe_run(&state.db().conn().unwrap(), &first.run_id)
        .unwrap()
        .unwrap();
    assert!(row.finished_at_ms.is_some());
    assert!(llm_probe_recover_impl(&state).unwrap().is_empty());

    let mut input = empty_input();
    input.remaining_of = Some(first.run_id);
    let (second, _) = run_ok(&state, input).await;
    assert_eq!((second.total, second.passed), (2, 2));
    assert_eq!(
        llm_probe_results_impl(&state, Some(&a.key_id))
            .unwrap()
            .len(),
        6
    );
}
