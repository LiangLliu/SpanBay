//! Response-body helpers and execution error classification shared by the HTTP send path.

use spanbay_desktop::core::app::{BodySource, response_format_body_impl};
use spanbay_desktop::core::error::AppError;
use spanbay_desktop::core::executor::ExecutionResult;
use spanbay_desktop::core::response_viewer::ResponseBodyFormat;
use spanbay_desktop::i18n::Tr;

use crate::ui::Tone;

use super::RequestsView;
use super::model::RequestFailureInfo;

pub(super) fn this_status(view: &mut RequestsView, tone: Tone, msg: String) {
    view.status_msg = Some((tone, msg));
}

/// The parts of a response body a background job needs, copied once instead of cloning the whole
/// [`ExecutionResult`] (headers, cookies, trace, …).
pub(super) struct ResponseBody {
    pub(super) src: BodySource,
    /// Inline preview text, kept only when `src` is not the text itself (handle / Base64).
    preview: Option<String>,
}

impl ResponseBody {
    pub(super) fn of(resp: &ExecutionResult) -> Self {
        let src = body_source_of(resp);
        let preview = (!matches!(src, BodySource::Text(_))).then(|| resp.body_text.clone());
        Self { src, preview }
    }

    pub(super) fn is_handle(&self) -> bool {
        matches!(self.src, BodySource::Handle(_))
    }

    /// Unformatted body text: streamed from the handle for large bodies, else the inline text.
    pub(super) fn raw_text(&self, state: &spanbay_desktop::core::app::AppState) -> String {
        match &self.src {
            BodySource::Text(text) => text.clone(),
            BodySource::Handle(_) => {
                response_format_body_impl(state, self.src.clone(), ResponseBodyFormat::Text)
                    .map(|f| f.text)
                    .unwrap_or_else(|_| self.preview.clone().unwrap_or_default())
            }
            BodySource::Base64(_) => self.preview.clone().unwrap_or_default(),
        }
    }
}

pub(super) fn body_source_of(resp: &ExecutionResult) -> BodySource {
    if let Some(handle) = &resp.body_handle {
        BodySource::Handle(handle.clone())
    } else if let Some(b64) = &resp.body_base64 {
        BodySource::Base64(b64.clone())
    } else {
        BodySource::Text(resp.body_text.clone())
    }
}

pub(super) fn classify_error(
    err: &AppError,
    lang: spanbay_desktop::core::model::settings::Language,
) -> RequestFailureInfo {
    let r = Tr(lang).requests();
    match err {
        AppError::Cancelled { bytes_received, .. } => RequestFailureInfo {
            kind_label: r.act_cancelled_kind().into(),
            message: match bytes_received {
                Some(b) if *b > 0 => r.act_stopped_with_bytes(b),
                _ => r.act_stopped_no_bytes().into(),
            },
            attempt_count: None,
            connect_phase: None,
            unresolved_keys: Vec::new(),
            history_unsaved: false,
            is_cancelled: true,
        },
        AppError::Validation {
            message,
            detail,
            keys,
        } => RequestFailureInfo {
            kind_label: r.act_validation_kind().into(),
            message: message.clone(),
            attempt_count: None,
            connect_phase: None,
            unresolved_keys: keys.as_deref().cloned().unwrap_or_default(),
            history_unsaved: detail.history_unsaved.unwrap_or(false),
            is_cancelled: false,
        },
        AppError::Network {
            message,
            connect_phase,
            attempt_count,
            detail,
            ..
        } => RequestFailureInfo {
            kind_label: r.act_network_kind().into(),
            message: message.clone(),
            attempt_count: *attempt_count,
            connect_phase: *connect_phase,
            unresolved_keys: Vec::new(),
            history_unsaved: detail.history_unsaved.unwrap_or(false),
            is_cancelled: false,
        },
        other => RequestFailureInfo {
            kind_label: r.act_exec_fail_kind().into(),
            message: other.message().to_owned(),
            attempt_count: None,
            connect_phase: None,
            unresolved_keys: Vec::new(),
            history_unsaved: false,
            is_cancelled: false,
        },
    }
}
