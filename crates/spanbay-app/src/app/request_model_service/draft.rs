//! Draft normalisation.
//!
//! A draft is a plain [`Request`]: missing optional fields were already defaulted by
//! deserialisation (network options included), so only workspace ownership, id and name need
//! coercing here.

use crate::app::factory_service::new_entity_id;
use crate::app::into_app_error;
use crate::error::AppError;
use crate::workspace::models::{Request, RequestId, WorkspaceId};

/// Name of a request whose name is blank.
const UNTITLED_REQUEST: &str = "Untitled Request";

/// Makes a request safe to edit and to save: it belongs to `workspace_id`, has an id, and has a
/// non-blank name ([`UNTITLED_REQUEST`] otherwise).
pub fn draft_normalize(mut request: Request, workspace_id: &str) -> Result<Request, AppError> {
    request.workspace_id = WorkspaceId::new(workspace_id).map_err(into_app_error)?;
    if request.id.as_str().trim().is_empty() {
        request.id = RequestId::new(new_entity_id("req")).map_err(into_app_error)?;
    }
    if request.name.trim().is_empty() {
        UNTITLED_REQUEST.clone_into(&mut request.name);
    }
    Ok(request)
}
