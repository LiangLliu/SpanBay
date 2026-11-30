//! Entity factories, ids and reorder/duplicate helpers.
//!
//! Single responsibility: everything a shell needs to *create* or *rearrange* workspace
//! entities without re-implementing the rules: the one id generator, the starter workspace,
//! the unsaved `*_new` defaults, pure reorder/duplicate/remove over DTO lists, and the mock
//! route helpers (from a log entry, test request, CRUD endpoint listing).
//!
//! The `*_new` functions never persist. Store-aware ones (`mock_server_new`, `flow_new`) only read the
//! store under a short lock to pick a free port or an unused name; the shell saves the result with the regular `*_save` use-case.

mod defaults;
mod lists;
mod mock_routes;
#[cfg(test)]
mod tests;

use crate::workspace::variables::uuid_v4;

pub use defaults::{
    assertion_new, environment_new, flow_new, flow_step_new, mock_bucket_new, mock_callback_new,
    mock_response_new, mock_route_new, mock_rule_new, mock_server_new,
};
pub(crate) use defaults::{first_free_port, port_is_bindable};
pub use lists::{
    flow_duplicate, flow_step_duplicate, flow_step_remove, flow_steps_reorder,
    mock_response_duplicate, mock_route_duplicate,
};
pub use mock_routes::{
    MockCrudEndpoint, MockRouteTestRequest, mock_crud_endpoints, mock_route_from_exchange,
    mock_route_from_log, mock_route_test_request, mock_routes_from_recordings,
    mock_server_add_route,
};

/// Returns a collision-resistant id `<prefix>_<random UUID v4>`: the one generator for every
/// workspace entity id (mock servers, routes, flows, environments, ...).
#[must_use]
pub fn new_entity_id(prefix: &str) -> String {
    format!("{prefix}_{}", uuid_v4())
}
