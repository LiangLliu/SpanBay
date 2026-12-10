//! Draft normalisation.
//!
//! A draft is a plain [`Request`]: missing optional fields were already defaulted by
//! deserialisation (network options included), so only workspace ownership, id and name need
//! coercing here.

use spanbay_base::error::AppError;
use spanbay_model::models::{Request, RequestId, WorkspaceId};

use crate::app::factory_service::prefixed_uuid_id;

/// Name of a request whose name is blank.
const UNTITLED_REQUEST: &str = "Untitled Request";

/// Makes a request safe to edit and to save: it belongs to `workspace_id`, has an id, and has a
/// non-blank name ([`UNTITLED_REQUEST`] otherwise).
pub fn draft_normalize(mut request: Request, workspace_id: &str) -> Result<Request, AppError> {
    request.workspace_id = WorkspaceId::new(workspace_id)?;
    if request.id.as_str().trim().is_empty() {
        request.id = RequestId::new(prefixed_uuid_id("req"))?;
    }
    if request.name.trim().is_empty() {
        UNTITLED_REQUEST.clone_into(&mut request.name);
    }
    Ok(request)
}
