//! Gemini's closed wire enums: the `google.rpc.Code` names of error bodies and the
//! `Candidate.finishReason` values, with their mappings to HTTP statuses and hub finishes.

use spanbay_model::hub::HubFinish;

/// The `google.rpc.Code` names Gemini puts in `error.status`, with their HTTP statuses
/// (<https://cloud.google.com/apis/design/errors#handling_errors>).
const RPC_CODES: [(&str, u16); 16] = [
    ("INVALID_ARGUMENT", 400),
    ("FAILED_PRECONDITION", 400),
    ("OUT_OF_RANGE", 400),
    ("UNAUTHENTICATED", 401),
    ("PERMISSION_DENIED", 403),
    ("NOT_FOUND", 404),
    ("ABORTED", 409),
    ("ALREADY_EXISTS", 409),
    ("RESOURCE_EXHAUSTED", 429),
    ("CANCELLED", 499),
    ("DATA_LOSS", 500),
    ("UNKNOWN", 500),
    ("INTERNAL", 500),
    ("UNIMPLEMENTED", 501),
    ("UNAVAILABLE", 503),
    ("DEADLINE_EXCEEDED", 504),
];

/// The `error.status` word of an HTTP status.
pub(super) fn rpc_status_of(status: u16) -> &'static str {
    match status {
        400 | 413 => "INVALID_ARGUMENT",
        401 => "UNAUTHENTICATED",
        // A spent budget or token allowance is a quota, which Gemini reports as exhausted.
        402 | 429 => "RESOURCE_EXHAUSTED",
        403 => "PERMISSION_DENIED",
        404 => "NOT_FOUND",
        408 | 504 => "DEADLINE_EXCEEDED",
        409 => "ABORTED",
        499 => "CANCELLED",
        501 => "UNIMPLEMENTED",
        503 => "UNAVAILABLE",
        405..=499 => "FAILED_PRECONDITION",
        500.. => "INTERNAL",
        _ => "UNKNOWN",
    }
}

/// The `google.rpc.Code` name `kind` spells, when it is one.
fn rpc_name(kind: &str) -> Option<(&'static str, u16)> {
    RPC_CODES.into_iter().find(|(name, _)| *name == kind)
}

/// The `error.status` of an error body: `kind` when it already is a `google.rpc.Code` name (an
/// upstream Gemini error passed on), else the word of `status`.
pub(super) fn rpc_status(status: u16, kind: &str) -> &'static str {
    rpc_name(kind).map_or_else(|| rpc_status_of(status), |(name, _)| name)
}

/// The HTTP status and `error.status` of an in-stream error whose type word is `kind`: a
/// `google.rpc.Code` name, another protocol's error type, or the gateway's own words.
pub(super) fn stream_error_status(kind: Option<&str>) -> (u16, &'static str) {
    let Some(kind) = kind else {
        return (500, "INTERNAL");
    };
    if let Some((name, code)) = rpc_name(kind) {
        return (code, name);
    }
    let code = match kind {
        "invalid_request_error" | "invalid_request" | "bad_request" => 400,
        "authentication_error" | "invalid_api_key" => 401,
        "billing_error" | "insufficient_quota" => 402,
        "permission_error" | "permission_denied" => 403,
        "not_found_error" | "not_found" => 404,
        "request_too_large" => 413,
        "rate_limit_error" | "rate_limit_exceeded" => 429,
        "overloaded_error" | "overloaded" | "server_overloaded" => 503,
        "timeout" | "timeout_error" => 504,
        _ => 500,
    };
    (code, rpc_status_of(code))
}

/// How a Gemini finish reason reaches the hub.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ending {
    Stop,
    Length,
    Pause,
    Filter,
    /// An abnormal end the hub has no variant for: [`HubFinish::Other`] with the lowercase word.
    Abnormal,
}

/// Every `Candidate.finishReason` value of the Generative Language API and its hub ending.
const FINISH_REASONS: [(&str, Ending); 23] = [
    ("FINISH_REASON_UNSPECIFIED", Ending::Stop),
    ("STOP", Ending::Stop),
    ("MAX_TOKENS", Ending::Length),
    ("CONTINUATION", Ending::Pause),
    ("SAFETY", Ending::Filter),
    ("RECITATION", Ending::Filter),
    ("LANGUAGE", Ending::Filter),
    ("BLOCKLIST", Ending::Filter),
    ("PROHIBITED_CONTENT", Ending::Filter),
    ("SPII", Ending::Filter),
    ("IMAGE_SAFETY", Ending::Filter),
    ("IMAGE_PROHIBITED_CONTENT", Ending::Filter),
    ("IMAGE_RECITATION", Ending::Filter),
    ("ESCALATION", Ending::Filter),
    ("PUP_LIMITED_DISABLED", Ending::Filter),
    ("OTHER", Ending::Abnormal),
    ("MALFORMED_FUNCTION_CALL", Ending::Abnormal),
    ("IMAGE_OTHER", Ending::Abnormal),
    ("NO_IMAGE", Ending::Abnormal),
    ("UNEXPECTED_TOOL_CALL", Ending::Abnormal),
    ("TOO_MANY_TOOL_CALLS", Ending::Abnormal),
    ("MISSING_THOUGHT_SIGNATURE", Ending::Abnormal),
    ("MALFORMED_RESPONSE", Ending::Abnormal),
];

/// The hub finish of a Gemini `finishReason`; Gemini says `STOP` after function calls too, so
/// `has_calls` turns a normal stop into [`HubFinish::ToolCalls`]. A value this table does not
/// know is the abnormal `other`, so no Gemini-only word reaches another protocol's client.
pub(super) fn decode_finish(reason: Option<&str>, has_calls: bool) -> HubFinish {
    let ending = reason.map_or(Ending::Stop, |reason| {
        FINISH_REASONS
            .iter()
            .find(|(wire, _)| *wire == reason)
            .map_or(Ending::Abnormal, |(_, ending)| *ending)
    });
    match ending {
        Ending::Stop if has_calls => HubFinish::ToolCalls,
        Ending::Stop => HubFinish::Stop,
        Ending::Length => HubFinish::Length,
        Ending::Pause => HubFinish::Pause,
        Ending::Filter => HubFinish::ContentFilter,
        Ending::Abnormal => HubFinish::Other(
            reason
                .filter(|reason| FINISH_REASONS.iter().any(|(wire, _)| wire == reason))
                .map_or_else(|| "other".to_owned(), str::to_ascii_lowercase),
        ),
    }
}

/// The Gemini `finishReason` of a hub finish. Another protocol's word ([`HubFinish::Other`]) is
/// sent as the Gemini value it names (`malformed_function_call`), else as `OTHER`.
pub(super) fn encode_finish(finish: &HubFinish) -> &'static str {
    match finish {
        HubFinish::Stop | HubFinish::ToolCalls => "STOP",
        // `CONTINUATION` promises a continuation token, which only Gemini itself hands out.
        HubFinish::Length | HubFinish::Pause => "MAX_TOKENS",
        HubFinish::ContentFilter => "SAFETY",
        HubFinish::Other(word) => FINISH_REASONS
            .iter()
            .find(|(wire, ending)| *ending == Ending::Abnormal && wire.eq_ignore_ascii_case(word))
            .map_or("OTHER", |(wire, _)| wire),
    }
}
