//! Folder trust: the stored answer per canonical folder, its instructions hash and revoke.

use crate::agent::test_support::*;
use crate::{agent, write};

#[test]
fn folder_trust_is_per_folder_replaced_by_a_new_answer_and_revocable() {
    let store = Db::open_in_memory().unwrap().conn().unwrap();

    assert!(!agent::is_folder_trusted(&store, "/work/a").unwrap());
    write(&store, |tx| {
        agent::folder_trust_set(tx, "/work/a", true, Some("h1"), 5)
    })
    .unwrap();
    assert!(agent::is_folder_trusted(&store, "/work/a").unwrap());
    assert!(!agent::is_folder_trusted(&store, "/work/a/sub").unwrap());
    // Trusting again after a change replaces the stored instructions hash.
    write(&store, |tx| {
        agent::folder_trust_set(tx, "/work/a", true, Some("h2"), 6)
    })
    .unwrap();
    let stored = agent::folder_trust_get(&store, "/work/a").unwrap().unwrap();
    assert_eq!(
        (stored.instructions_sha256.as_deref(), stored.decided_at_ms),
        (Some("h2"), 6)
    );
    assert_eq!(agent::folder_trust_list(&store).unwrap().len(), 1);
    assert!(write(&store, |tx| agent::folder_trust_revoke(tx, "/work/a")).unwrap());
}
