//! The request-log row of one gateway call, and its capture.
//!
//! Single responsibility: wrap [`JournalCore`] with gateway-specific capture recording and
//! attempt accounting, then queue one [`LogJob`] when the call ends, however it ends.

use serde_json::Value;

use spanbay_base::time::now_ms;

use crate::llm::capture::{BoundedBody, RawExchange, bound_body};
use crate::llm::capture_record::{CapturedFrames, TimingJson};
use crate::llm::hub::HubUsage;
pub(super) use crate::llm::journal::{Ended, JournalCore};
use crate::llm::router::{Plan, SkippedTarget, Target};
use crate::llm::upstream::{AttemptError, UpstreamMeta};
use crate::llm::usage::estimate_tokens_bytes;
use crate::llm::wire::Protocol;

use super::chat::Inbound;
use super::exchange::Sent;
use super::logwriter::LogJob;
use super::reply::DROPPED_HEADER;
use super::server::Context;

/// A request whose body is at most this large also stores its hub decode in the capture.
const HUB_CAPTURE_MAX_BYTES: u64 = 256 * 1024;

/// The row of one call, queued when the call ends.
pub(super) struct Journal {
    context: Context,
    protocol_in: Protocol,
    /// Size and token estimate of the client's body, precomputed so `inbound.bytes` is not
    /// pinned in memory for the lifetime of a streaming response.
    request_bytes: u64,
    request_tokens_est: u64,
    core: JournalCore,
    last_sent: Option<Sent>,
    last_error_body: Option<BoundedBody>,
    resp_bytes: u64,
    capture: Option<Box<RawExchange>>,
}

impl Journal {
    /// Starts the row of a call for `requested` (the name the client used). `capture` says the
    /// capture policy may want this exchange: the client's side is copied now.
    pub(super) fn new(
        context: &Context,
        inbound: &Inbound,
        requested: &str,
        stream: bool,
        capture: bool,
    ) -> Self {
        let ts_ms = now_ms();
        let capture = capture.then(|| {
            Box::new(RawExchange {
                request_log_id: 0,
                ts_ms,
                client_protocol: inbound.protocol,
                client_req_headers: inbound.headers.clone(),
                client_req_body: Some(bound_body(&inbound.bytes)),
                hub_request: None,
                upstream_url: String::new(),
                upstream_req_headers: Vec::new(),
                upstream_req_body: None,
                upstream_status: None,
                upstream_resp_headers: Vec::new(),
                upstream_resp_body: None,
                client_resp_headers: Vec::new(),
                client_resp_body: None,
                upstream_frames: None,
                client_frames: None,
                translation_notes: Vec::new(),
                timing: TimingJson::default(),
            })
        });
        Self {
            context: context.clone(),
            protocol_in: inbound.protocol,
            request_bytes: inbound.bytes.len() as u64,
            request_tokens_est: estimate_tokens_bytes(&inbound.bytes),
            core: JournalCore::new(requested, stream, ts_ms),
            last_sent: None,
            last_error_body: None,
            resp_bytes: 0,
            capture,
        }
    }

    /// Whether the exchange is being copied for a possible capture.
    pub(super) fn capturing(&self) -> bool {
        self.capture.is_some()
    }

    /// Whether the client's request body is small enough to store its hub decode too.
    pub(super) fn wants_hub(&self) -> bool {
        self.capture.is_some() && self.request_bytes <= HUB_CAPTURE_MAX_BYTES
    }

    /// The request context (for loading redaction needles on in-stream errors).
    pub(super) fn context(&self) -> &Context {
        &self.context
    }

    /// Notes the targets the plan left out (`skipped: disabled`...).
    pub(super) fn planned(&mut self, plan: &Plan) {
        self.core.skipped_targets(&plan.skipped);
    }

    /// Lists the targets a plan left out, also when the plan failed.
    pub(super) fn skipped_targets(&mut self, skipped: &[SkippedTarget]) {
        self.core.skipped_targets(skipped);
    }

    /// A target refused at attempt time (its circuit opened, or it cannot carry a feature).
    pub(super) fn skipped(&mut self, target: &Target, key: bool, reason: &str) {
        self.core
            .skipped(target, key.then_some(target.key_id.as_str()), reason);
    }

    /// An attempt against `target` is starting (`context.note_attempt` waits until the attempt
    /// ends so the attempt counter is never double-counted).
    pub(super) fn attempting(&mut self, target: &Target, protocol: Option<Protocol>) {
        self.core
            .remember(target, protocol, UpstreamMeta::unsent(), false, true);
        self.last_sent = None;
        self.last_error_body = None;
    }

    /// An attempt was cancelled before it served anything.
    pub(super) fn canceled(
        &mut self,
        target: &Target,
        protocol: Option<Protocol>,
        meta: UpstreamMeta,
        sent: Option<Sent>,
    ) {
        self.context
            .note_attempt(&target.provider_id, &target.model);
        self.core.record_canceled(target, protocol, meta);
        self.last_sent = sent;
        self.last_error_body = None;
    }

    /// An attempt failed before it served anything.
    pub(super) fn failed(
        &mut self,
        target: &Target,
        protocol: Option<Protocol>,
        meta: UpstreamMeta,
        error: &AttemptError,
        sent: Option<Sent>,
    ) {
        let error_body = self
            .capture
            .is_some()
            .then(|| match error {
                AttemptError::Status { body, .. } => Some(bound_body(body.as_bytes())),
                AttemptError::NotSse { preview, .. } => Some(bound_body(preview.as_bytes())),
                _ => None,
            })
            .flatten();
        self.context
            .note_attempt(&target.provider_id, &target.model);
        self.core.record_failed(target, protocol, meta, error, true);
        self.last_sent = sent;
        self.last_error_body = error_body;
    }

    /// An attempt answered and now serves the call.
    pub(super) fn serving(
        &mut self,
        target: &Target,
        protocol: Option<Protocol>,
        meta: UpstreamMeta,
        sent: Option<Sent>,
    ) {
        self.context
            .note_attempt(&target.provider_id, &target.model);
        self.core.remember(target, protocol, meta, true, false);
        self.last_sent = sent;
        self.last_error_body = None;
    }

    /// The serving stream delivered its first content event (the first one counts).
    pub(super) fn first_content(&mut self) {
        self.core.first_content();
    }

    /// Takes the token counts a stream or answer reported.
    pub(super) fn add_usage(&mut self, usage: &HubUsage) {
        self.core.add_usage(usage);
    }

    /// Adds model output to the text the token estimate falls back on.
    pub(super) fn generated(&mut self, text: &str) {
        self.core.generated(text);
    }

    /// Counts bytes delivered to the client.
    pub(super) fn sent_to_client(&mut self, bytes: usize) {
        self.resp_bytes += bytes as u64;
    }

    /// The client's answer as a whole body (non-streaming calls and errors).
    pub(super) fn client_answer(&mut self, content_type: &str, dropped: Option<&str>, body: &[u8]) {
        self.resp_bytes = body.len() as u64;
        if self.capture.is_some() {
            let bounded = bound_body(body);
            self.client_headers(content_type, dropped);
            if let Some(capture) = &mut self.capture {
                capture.client_resp_body = Some(bounded);
            }
        }
    }

    /// The client's answer as a stream: the headers now, the frames at the end.
    pub(super) fn client_stream(&mut self, content_type: &str, dropped: Option<&str>) {
        self.client_headers(content_type, dropped);
    }

    fn client_headers(&mut self, content_type: &str, dropped: Option<&str>) {
        let request_id = self.context.request_id.clone();
        if let Some(capture) = &mut self.capture {
            capture.client_resp_headers = vec![
                ("content-type".to_owned(), content_type.to_owned()),
                ("x-spanbay-request-id".to_owned(), request_id),
            ];
            if let Some(names) = dropped {
                capture
                    .client_resp_headers
                    .push((DROPPED_HEADER.to_owned(), names.to_owned()));
            }
        }
    }

    /// The upstream's whole answer, stored when it differs from what the client got.
    pub(super) fn upstream_answer(&mut self, body: &[u8]) {
        if let Some(capture) = &mut self.capture {
            capture.upstream_resp_body = Some(bound_body(body));
        }
    }

    /// The frames of the client's stream and, for a translated one, the upstream's.
    pub(super) fn frames(&mut self, client: CapturedFrames, upstream: Option<CapturedFrames>) {
        if let Some(capture) = &mut self.capture {
            capture.client_frames = Some(client);
            capture.upstream_frames = upstream;
        }
    }

    /// Ends the call and queues its row (once).
    pub(super) fn end(&mut self, ended: &Ended) {
        let context = &self.context;
        let Some(mut done) = self.core.finalize(ended, |last| {
            context.note_attempt(&last.provider_id, &last.model);
        }) else {
            return;
        };
        let sent = self.last_sent.take();
        let error_body = self.last_error_body.take();
        let any_attempt_failed = done.entry.attempts.as_array().is_some_and(|rows| {
            rows.iter().any(|row| {
                !matches!(
                    row.get("outcome").and_then(Value::as_str),
                    Some("success" | "skipped")
                )
            })
        });
        let mut estimated = false;
        if done.outcome == "success"
            && done.serving
            && done.usage.input_tokens.is_none()
            && done.usage.output_tokens.is_none()
        {
            done.usage.input_tokens = Some(self.request_tokens_est);
            done.usage.output_tokens = Some(done.generated_tokens.unwrap_or(0));
            estimated = true;
        } else if done.outcome != "success"
            && done.serving
            && done.usage.output_tokens.is_none()
            && let Some(estimated_out) = done.generated_tokens
        {
            // Cut short after it served; the reported input stays, the rest is estimated.
            done.usage
                .input_tokens
                .get_or_insert(self.request_tokens_est);
            done.usage.output_tokens = Some(estimated_out);
            estimated = true;
        }
        done.entry.protocol_in = self.protocol_in.as_str().to_owned();
        done.entry.input_tokens = done.usage.input_tokens;
        done.entry.output_tokens = done.usage.output_tokens;
        done.entry.cached_tokens = done.usage.cached_input_tokens;
        done.entry.cache_write_tokens = done.usage.cache_write_tokens;
        done.entry.reasoning_tokens = done.usage.reasoning_tokens;
        done.entry.tokens_estimated = estimated;
        done.entry.translated = sent.as_ref().is_some_and(|s| s.reencoded);
        done.entry.req_bytes = Some(self.request_bytes);
        done.entry.resp_bytes = Some(self.resp_bytes);
        done.entry.timing.clone_from(&done.timing);

        let mut job = LogJob::from_entry(done.entry);
        job.any_attempt_failed = any_attempt_failed;
        job.raw = self.capture.take().map(|capture| {
            let mut raw = *capture;
            if let Some(last) = done.facts {
                raw.upstream_status = last.meta.status;
                raw.upstream_resp_headers = last.meta.response_headers;
                if let Some(sent) = sent {
                    raw.upstream_url = sent.url;
                    raw.upstream_req_headers = sent.headers;
                    raw.upstream_req_body = sent.body;
                    raw.translation_notes = sent.notes;
                    raw.hub_request = sent.hub;
                }
                if error_body.is_some() {
                    raw.upstream_resp_body = error_body;
                }
            }
            raw.timing = done.timing.unwrap_or_default();
            raw
        });
        self.context.submit(job);
    }
}

impl Drop for Journal {
    fn drop(&mut self) {
        self.end(&Ended::Canceled);
    }
}
