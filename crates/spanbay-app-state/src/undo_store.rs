//! In-memory hold for deleted things that an Undo toast can still bring back.
//!
//! Single responsibility: keep a removed value (an environment, a request subtree), secret
//! values included, until its hard limit (60 s) or until a restore spends it, and drop it on
//! time so secrets never outlive the hold. Holds what the `environment_service`,
//! `tree_service` and `history_cookies_service` use-cases of `spanbay-app` delete.

use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use spanbay_base::id::prefixed_uuid;
use spanbay_model::{
    Collection, Environment, ExecutionHistoryEntry, Flow, FlowRunSummary, Folder, FolderId,
    MockServer, Request, RequestId, WorkspaceId,
};

/// The longest a deleted value stays restorable, whatever the toast does.
const UNDO_LIMIT: Duration = Duration::from_secs(60);

/// Opaque handle of a deleted value that a restore use-case can bring back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct UndoToken(pub String);

/// A value an [`UndoStore`] can hold: it knows the workspace that may restore it.
pub trait UndoHeld: Clone {
    /// The workspace whose id a restore must present.
    fn workspace_id(&self) -> &WorkspaceId;
}

struct UndoEntry<T> {
    token: String,
    workspace_id: WorkspaceId,
    value: T,
    expires_at: Instant,
}

struct UndoState<T> {
    entries: Vec<UndoEntry<T>>,
    timer_running: bool,
    closed: bool,
}

struct UndoShared<T> {
    state: Mutex<UndoState<T>>,
    wake: Condvar,
}

impl<T> UndoShared<T> {
    fn lock(&self) -> MutexGuard<'_, UndoState<T>> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Deleted values held in memory for the Undo toast.
///
/// An entry lives until its hard limit, `UNDO_LIMIT` (60 s) after the delete. Every
/// method takes the current instant, so tests drive expiry with synthetic instants. Expired
/// entries are dropped on every access, and [`Self::arm_timer`] keeps one timer thread that drops
/// them on time, so secret values leave memory even when nothing touches the store again.
pub struct UndoStore<T: Send + 'static> {
    shared: Arc<UndoShared<T>>,
}

impl<T: Send + 'static> Default for UndoStore<T> {
    fn default() -> Self {
        Self {
            shared: Arc::new(UndoShared {
                state: Mutex::new(UndoState {
                    entries: Vec::new(),
                    timer_running: false,
                    closed: false,
                }),
                wake: Condvar::new(),
            }),
        }
    }
}

impl<T: UndoHeld + Send + 'static> UndoStore<T> {
    /// Holds `value` until `now + 60 s` and returns its token.
    pub fn insert_at(&self, now: Instant, value: T) -> UndoToken {
        let token = prefixed_uuid("undo");
        let mut state = self.shared.lock();
        state.entries.retain(|entry| entry.expires_at > now);
        state.entries.push(UndoEntry {
            token: token.clone(),
            workspace_id: value.workspace_id().clone(),
            value,
            expires_at: now + UNDO_LIMIT,
        });
        UndoToken(token)
    }

    /// The held value of `token` in `workspace_id`, if it has not expired. The entry stays until
    /// [`Self::discard`], so a restore that fails can be retried.
    pub fn peek_at(&self, now: Instant, workspace_id: &WorkspaceId, token: &str) -> Option<T> {
        let mut state = self.shared.lock();
        state.entries.retain(|entry| entry.expires_at > now);
        state
            .entries
            .iter()
            .find(|entry| entry.token == token && &entry.workspace_id == workspace_id)
            .map(|entry| entry.value.clone())
    }

    /// Drops the entry of `token`.
    pub fn discard(&self, token: &str) {
        self.shared
            .lock()
            .entries
            .retain(|entry| entry.token != token);
    }

    /// Drops every entry that expired at `now`.
    pub fn purge_at(&self, now: Instant) {
        self.shared
            .lock()
            .entries
            .retain(|entry| entry.expires_at > now);
    }

    /// How many entries are held (tests: proves the timer or a purge dropped them).
    #[cfg(any(test, feature = "test-support"))]
    pub fn held_count(&self) -> usize {
        self.shared.lock().entries.len()
    }

    /// Makes sure a timer thread is waiting for the earliest expiry, and wakes it so it re-reads
    /// the deadlines after an insert. The thread ends when no entry is left or the
    /// store is dropped. A thread that cannot be spawned is harmless: every access purges too.
    pub fn arm_timer(&self) {
        let mut state = self.shared.lock();
        if state.closed || state.entries.is_empty() {
            return;
        }
        if state.timer_running {
            self.shared.wake.notify_all();
            return;
        }
        state.timer_running = true;
        let shared = Arc::clone(&self.shared);
        if std::thread::Builder::new()
            .name("spanbay-undo".into())
            .spawn(move || Self::run_timer(&shared))
            .is_err()
        {
            state.timer_running = false;
        }
    }

    fn run_timer(shared: &UndoShared<T>) {
        let mut state = shared.lock();
        loop {
            let now = Instant::now();
            state.entries.retain(|entry| entry.expires_at > now);
            let next = state.entries.iter().map(|entry| entry.expires_at).min();
            let Some(next) = next.filter(|_| !state.closed) else {
                state.timer_running = false;
                return;
            };
            state = shared
                .wake
                .wait_timeout(state, next.saturating_duration_since(now))
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }
}

impl<T: Send + 'static> Drop for UndoStore<T> {
    fn drop(&mut self) {
        let mut state = self.shared.lock();
        state.entries.clear();
        state.closed = true;
        self.shared.wake.notify_all();
    }
}

/// Deleted environments, secret values included, held for the Undo toast.
pub type EnvironmentUndoStore = UndoStore<Environment>;

impl UndoHeld for Environment {
    fn workspace_id(&self) -> &WorkspaceId {
        &self.workspace_id
    }
}

/// What is held for one delete of the request tree, a mock server or a flow.
#[derive(Clone)]
pub enum Held {
    Request(Box<Request>),
    /// A mock server definition (restored stopped).
    MockServer(Box<MockServer>),
    /// A flow with its stored run summaries (newest first).
    Flow {
        flow: Box<Flow>,
        runs: Vec<FlowRunSummary>,
    },
    /// The folder and its subfolders (parents first) and the requests that were in any of them.
    Folder {
        folders: Vec<Folder>,
        links: Vec<(RequestId, FolderId)>,
    },
    /// The collection with its secret values, every folder (parents first) and every request.
    Collection {
        collection: Box<Collection>,
        folders: Vec<Folder>,
        requests: Vec<Request>,
    },
    /// An import's "Update" (or id-keeping "Replace") into a stored collection: that collection
    /// as it was (a `Collection`, not deleted), what the import added, which a restore deletes
    /// before it writes the old state back, and the other collections of the same name a
    /// "Replace" removed. `after` is the collection as the import left it (a `Collection`): a
    /// restore refuses when the stored collection no longer matches it, so later edits are never
    /// overwritten.
    Updated {
        before: Box<Held>,
        after: Box<Held>,
        added_folders: Vec<FolderId>,
        added_requests: Vec<RequestId>,
        removed: Vec<Held>,
    },
}

/// A deleted request, folder, collection, mock server or flow, secret values included, held for
/// the Undo toast.
#[derive(Clone)]
pub struct DeletedSubtree {
    pub workspace_id: WorkspaceId,
    pub held: Held,
}

impl UndoHeld for DeletedSubtree {
    fn workspace_id(&self) -> &WorkspaceId {
        &self.workspace_id
    }
}

/// Deleted requests, folders and collections restorable for up to 60 s.
pub type DeleteUndoStore = UndoStore<DeletedSubtree>;

/// History rows of one delete, held for its Undo.
#[derive(Clone)]
pub struct HeldHistory {
    pub workspace_id: WorkspaceId,
    pub entries: Vec<ExecutionHistoryEntry>,
}

impl UndoHeld for HeldHistory {
    fn workspace_id(&self) -> &WorkspaceId {
        &self.workspace_id
    }
}

/// Deleted history rows restorable for up to 60 s.
pub type HistoryUndoStore = UndoStore<HeldHistory>;

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Debug, PartialEq)]
    struct Held(WorkspaceId);

    impl UndoHeld for Held {
        fn workspace_id(&self) -> &WorkspaceId {
            &self.0
        }
    }

    fn ws(id: &str) -> WorkspaceId {
        WorkspaceId::new(id).unwrap()
    }

    #[test]
    fn peek_keeps_the_entry_until_discard_or_expiry() {
        let store = UndoStore::default();
        let t0 = Instant::now();
        let secs = Duration::from_secs;
        let kept = store.insert_at(t0, Held(ws("ws1")));
        assert_eq!(store.peek_at(t0, &ws("ws2"), &kept.0), None);
        for _ in 0..2 {
            assert_eq!(
                store.peek_at(t0 + secs(59), &ws("ws1"), &kept.0),
                Some(Held(ws("ws1")))
            );
        }
        assert_eq!(store.peek_at(t0 + secs(60), &ws("ws1"), &kept.0), None);

        let other = store.insert_at(t0, Held(ws("ws1")));
        store.discard(&other.0);
        assert_eq!(store.peek_at(t0, &ws("ws1"), &other.0), None);
    }
}
