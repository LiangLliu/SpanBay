//! Store-aware unsaved default entities (`mock_server_new`, `flow_new`) and loopback port probing.
//! Pure entity defaults and list helpers live in `spanbay_model::factories`.

use std::collections::HashSet;
use std::net::{Ipv4Addr, Ipv6Addr, TcpListener};

use spanbay_app_state::AppState;
use spanbay_base::error::AppError;
use spanbay_base::id::prefixed_uuid;
use spanbay_model::factories::unused_name;
use spanbay_model::items::{Flow, MockServer};
use spanbay_model::models::WorkspaceId;
use spanbay_store::workspace;

use super::super::ensure_workspace_exists;
/// Lowest port from `first` upward that none of `used` occupies and `is_bindable` accepts.
pub(crate) fn first_free_port(
    first: u16,
    used: &[u16],
    is_bindable: impl Fn(u16) -> bool,
) -> Result<u16, AppError> {
    let used: HashSet<u16> = used.iter().copied().collect();
    (first..=u16::MAX)
        .find(|port| !used.contains(port) && is_bindable(*port))
        .ok_or_else(|| {
            AppError::conflict(format!("every mock server port from {first} up is taken"))
        })
}

/// Whether `port` can be bound on loopback right now (the probe listeners are dropped at once):
/// free on `127.0.0.1` and not in use on `[::1]`, matching what starting a mock server needs. A
/// machine without IPv6 loopback counts as free there, as at start.
pub(crate) fn port_is_bindable(port: u16) -> bool {
    let Ok(_ipv4) = TcpListener::bind((Ipv4Addr::LOCALHOST, port)) else {
        return false;
    };
    !matches!(
        TcpListener::bind((Ipv6Addr::LOCALHOST, port)),
        Err(error) if error.kind() == std::io::ErrorKind::AddrInUse
    )
}

/// Builds an unsaved mock server for `workspace_id`.
///
/// The port is the first one from `mock.first_port` (3001) upward that no *saved* mock server of any workspace
/// uses (servers share one machine, so another workspace's port counts) and that a probe can
/// bind on loopback right now ([`port_is_bindable`]). The probe is a hint only: the port may be taken before the
/// server starts, and starting then reports a port in use. The name is
/// `Local mock` for the first server, then `Mock server N`, never repeating an existing name.
pub fn mock_server_new(state: &AppState, workspace_id: &str) -> Result<MockServer, AppError> {
    mock_server_new_with(state, workspace_id, port_is_bindable)
}

/// [`mock_server_new`] with the loopback probe injected, so tests do not depend on which ports
/// the machine has free.
pub(super) fn mock_server_new_with(
    state: &AppState,
    workspace_id: &str,
    is_bindable: impl Fn(u16) -> bool,
) -> Result<MockServer, AppError> {
    let (names, ports) = {
        let store = state.db().conn()?;
        ensure_workspace_exists(&store, workspace_id)?;
        let names: Vec<String> = workspace::list_mock_servers(&store, workspace_id)?
            .into_iter()
            .map(|server| server.name)
            .collect();
        (names, workspace::list_mock_server_ports(&store)?)
    };
    let defaults = state.settings().mock.clone();
    Ok(MockServer {
        id: prefixed_uuid("mock"),
        workspace_id: WorkspaceId::new(workspace_id)?,
        name: unused_name("Local mock", "Mock server", &names),
        port: first_free_port(defaults.first_port, &ports, is_bindable)?,
        endpoint_prefix: String::new(),
        latency_ms: defaults.default_latency_ms,
        cors_enabled: defaults.cors_default,
        headers: Vec::new(),
        routes: Vec::new(),
        data_buckets: Vec::new(),
        callbacks: Vec::new(),
        proxy_enabled: false,
        proxy_base_url: String::new(),
        proxy_remove_prefix: true,
        proxy_req_headers: Vec::new(),
        proxy_res_headers: Vec::new(),
        updated_at_ms: 0,
        environment_id: None,
    })
}

/// Builds an unsaved empty flow; the name is `Smoke flow` for a workspace's first flow, then
/// `Flow N`, never repeating an existing name.
pub fn flow_new(state: &AppState, workspace_id: &str) -> Result<Flow, AppError> {
    let names: Vec<String> = {
        let store = state.db().conn()?;
        ensure_workspace_exists(&store, workspace_id)?;
        workspace::list_flows(&store, workspace_id)?
            .into_iter()
            .map(|flow| flow.name)
            .collect()
    };
    Ok(Flow {
        id: prefixed_uuid("flow"),
        workspace_id: WorkspaceId::new(workspace_id)?,
        name: unused_name("Smoke flow", "Flow", &names),
        description: String::new(),
        steps: Vec::new(),
        updated_at_ms: 0,
        options: Default::default(),
    })
}
