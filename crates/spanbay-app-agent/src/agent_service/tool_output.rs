//! Reading the kept full output of a tool call back in pages ("Show full
//! output", `read_output`), and clearing it.
//!
//! Single responsibility: check that the call belongs to the chat and that the core kept its
//! output (`agent_tool_calls.spill_ref`), then page through the file the runner wrote
//! (`<data_dir>/tool-output/<session_id>/<call_id>`); the file name, offset and size limits are
//! `crate::agent_tools::shell::read_tool_output`'s. Purge removes the files of one chat or all.

use crate::agent::secret_guard::expand_needles;
use crate::agent::tool_output_files::{CLEARED, session_dir, touch_session};
use crate::agent::tools::shell_meta::ToolOutputChunk;
use crate::agent::tools::shell_meta::valid_call_id;
use crate::agent_tools::shell::read_tool_output;
use crate::error::AppError;
use crate::secrets::redact_secrets;

use crate::app::{AppState, into_app_error};

/// One page of the full output of call `call_id` of chat `session_id`, from byte `offset`, at
/// most `limit` bytes (capped at 64 KiB; a page never ends inside a character).
///
/// # Errors
/// [`AppError::Validation`] for a call id that is not a safe file name, [`AppError::NotFound`]
/// when the chat made no such call, no full output was kept for it, or it was cleared since,
/// [`AppError::Unsupported`] without a data directory.
pub fn agent_tool_output_read_impl(
    state: &AppState,
    session_id: &str,
    call_id: &str,
    offset: u64,
    limit: u32,
) -> Result<ToolOutputChunk, AppError> {
    if !valid_call_id(call_id) {
        return Err(AppError::validation(
            "the call id is not a valid output name",
        ));
    }
    let record = state
        .store()
        .get_tool_call(session_id, call_id)
        .map_err(into_app_error)?
        .ok_or_else(|| AppError::not_found("this chat made no such tool call"))?;
    let root = tool_output_root(state)?;
    if record.spill_ref.is_none() {
        return Err(AppError::not_found("no full output was kept for this call"));
    }
    let dir = session_dir(&root, session_id)
        .ok_or_else(|| AppError::validation("the chat id is not a valid output name"))?;
    let mut chunk =
        read_tool_output(&dir, call_id, offset, limit).map_err(|error| match error {
            AppError::NotFound { .. } => AppError::not_found(CLEARED),
            other => other,
        })?;
    touch_session(&root, session_id);
    // Kept files are redacted when written. This covers any secret saved since; a secret cut by
    // a page boundary is not matched here, which the write side handles. If the secret store
    // cannot be read, fail closed and return a static notice rather than unredacted text.
    let needles = match state.secrets().try_active_redaction_needles() {
        Ok(needles) => expand_needles(needles),
        Err(error) => {
            spanbay_base::logging::log_line(
                spanbay_base::logging::LogLevel::Warn,
                "agent.tool_output",
                &format!(
                    "secret store unreadable, kept tool output withheld: {}",
                    error.message()
                ),
            );
            return Ok(ToolOutputChunk {
                text: crate::agent_tools::spanbay::REDACTION_UNAVAILABLE_NOTICE.to_owned(),
                next_offset: chunk.total,
                eof: true,
                ..chunk
            });
        }
    };
    chunk.text = redact_secrets(&chunk.text, &needles);
    Ok(chunk)
}

/// Reads the entire kept spill file for `(session_id, call_id)` in one pass (verifying ownership,
/// `spill_ref`, and redacting secrets once instead of once per 64 KiB page). Used by `read_output`
/// when `grep` is supplied.
///
/// # Errors
/// Same error cases as [`agent_tool_output_read_impl`].
pub(crate) fn agent_tool_output_read_all_impl(
    state: &AppState,
    session_id: &str,
    call_id: &str,
) -> Result<String, AppError> {
    if !valid_call_id(call_id) {
        return Err(AppError::validation(
            "the call id is not a valid output name",
        ));
    }
    let record = state
        .store()
        .get_tool_call(session_id, call_id)
        .map_err(into_app_error)?
        .ok_or_else(|| AppError::not_found("this chat made no such tool call"))?;
    let root = tool_output_root(state)?;
    if record.spill_ref.is_none() {
        return Err(AppError::not_found("no full output was kept for this call"));
    }
    let dir = session_dir(&root, session_id)
        .ok_or_else(|| AppError::validation("the chat id is not a valid output name"))?;
    let path = dir.join(call_id);
    let bytes = std::fs::read(&path).map_err(|error| match error.kind() {
        std::io::ErrorKind::NotFound => AppError::not_found(CLEARED),
        _ => AppError::internal(format!("reading kept output failed: {error}")),
    })?;
    touch_session(&root, session_id);
    let needles = match state.secrets().try_active_redaction_needles() {
        Ok(needles) => expand_needles(needles),
        Err(error) => {
            spanbay_base::logging::log_line(
                spanbay_base::logging::LogLevel::Warn,
                "agent.tool_output",
                &format!(
                    "secret store unreadable, kept tool output withheld: {}",
                    error.message()
                ),
            );
            return Err(AppError::internal(
                crate::agent_tools::spanbay::REDACTION_UNAVAILABLE_NOTICE,
            ));
        }
    };
    let raw = String::from_utf8_lossy(&bytes);
    Ok(redact_secrets(&raw, &needles))
}

/// `<data_dir>/tool-output`.
fn tool_output_root(state: &AppState) -> Result<std::path::PathBuf, AppError> {
    state
        .data_dirs()
        .map(|dirs| dirs.root.join("tool-output"))
        .ok_or_else(|| AppError::unsupported("this state has no data folder to read output from"))
}
