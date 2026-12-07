//! Lightweight row-count queries for workspace item badges.
//!
//! Uses `prepare_cached` over indexed `workspace_id` columns so shell workspace switchers and
//! running-work summaries never deserialize full request or mock-server JSON blobs just to count
//! rows.

use rusqlite::params;

use super::{StorageError, WorkspaceStore};

impl WorkspaceStore {
    /// Returns `(request_count, mock_server_count)` for `workspace_id` using indexed `COUNT(*)`
    /// queries without reading or deserializing row payloads.
    pub fn count_workspace_items(
        &self,
        workspace_id: &str,
    ) -> Result<(usize, usize), StorageError> {
        let req_count: i64 = self
            .connection
            .prepare_cached("SELECT COUNT(*) FROM requests WHERE workspace_id = ?1")?
            .query_row(params![workspace_id], |row| row.get(0))?;
        let mock_count: i64 = self
            .connection
            .prepare_cached("SELECT COUNT(*) FROM mock_servers WHERE workspace_id = ?1")?
            .query_row(params![workspace_id], |row| row.get(0))?;
        Ok((
            usize::try_from(req_count).unwrap_or(0),
            usize::try_from(mock_count).unwrap_or(0),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use spanbay_model::items::MockServer;
    use spanbay_model::{Request, Workspace};

    #[test]
    fn counts_requests_and_mock_servers_per_workspace() {
        let store = WorkspaceStore::open_in_memory().expect("in-memory store");
        let workspace = Workspace::new("ws-a", "Alpha").expect("valid workspace");
        let other = Workspace::new("ws-b", "Beta").expect("valid workspace");
        store.save_workspace(&workspace).expect("save ws-a");
        store.save_workspace(&other).expect("save ws-b");
        assert_eq!(
            store.count_workspace_items("ws-a").expect("empty counts"),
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
        store.save_request(&req1).expect("save req-1");
        store.save_request(&req2).expect("save req-2");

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
        store.save_mock_server(&mock1).expect("save mock-1");

        assert_eq!(
            store.count_workspace_items("ws-a").expect("ws-a counts"),
            (2, 1)
        );
        assert_eq!(
            store.count_workspace_items("ws-b").expect("ws-b counts"),
            (0, 0)
        );
    }
}
