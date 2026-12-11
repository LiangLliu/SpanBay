//! Streaming a model answer to a gateway client.
//!
//! Single responsibility: pull chunks from the upstream, forward them (verbatim for a
//! same-protocol upstream, re-encoded for a different one), and watch the events for the figures
//! the request log needs: time to first token, token usage, in-stream errors, the text generated.
//! It records the attempt's health and ends the call's [`Journal`] exactly once: when the stream
//! ends, fails, or the client goes away (the body is dropped, which also closes the upstream
//! connection). With a capture on it records the frames of both directions.

use std::collections::VecDeque;
use std::convert::Infallible;
use std::time::Instant;

use bytes::Bytes;
use futures_util::stream;
use http_body_util::{BodyExt, StreamBody};
use hyper::body::Frame;

use crate::llm::adapters::StreamEncoder;
use crate::llm::capture::redact_text;
use crate::llm::client::HealthGuard;
use crate::llm::failure::{FailureKind, classify};
use crate::llm::health::Outcome;
use crate::llm::hub::HubEvent;
use crate::llm::upstream::{AttemptError, Chunk, UpstreamStream, carries_content};

use super::ending::UPSTREAM_ERROR_WITHHELD;
use super::exchange::FrameTap;
use super::journal::{Ended, Journal};
use super::server::{Context, GatewayBody};

/// Redacts an upstream stream error message with the active needles, or withholds it when the
/// secret store cannot be read.
async fn redact_stream_error(context: Context, message: &str) -> String {
    match context.redaction_needles().await {
        Some(needles) => redact_text(message, &needles).0,
        None => UPSTREAM_ERROR_WITHHELD.to_owned(),
    }
}
/// The frame recorders of a captured stream.
struct Taps {
    client: FrameTap,
    /// Original frames are retained separately because error frames may be rewritten.
    upstream: Option<FrameTap>,
}

/// Forwards one upstream stream to one client.
pub(super) struct Pump {
    upstream: UpstreamStream,
    buffered: VecDeque<Chunk>,
    /// `Some` when the client speaks a different protocol than the upstream.
    encoder: Option<Box<dyn StreamEncoder>>,
    /// Renders an in-stream error for a verbatim stream.
    error_encoder: Box<dyn StreamEncoder>,
    guard: HealthGuard,
    journal: Journal,
    taps: Option<Taps>,
    stream_error: Option<(String, FailureKind)>,
    finished: bool,
    /// The health outcome and the log entry have been recorded.
    logged: bool,
}

impl Pump {
    /// A pump over `upstream` (whose already-read `buffered` chunks come first). `encoder` re-encodes
    /// for a client of another protocol; `error_encoder` renders an in-stream error otherwise.
    pub(super) fn new(
        upstream: UpstreamStream,
        buffered: Vec<Chunk>,
        encoder: Option<Box<dyn StreamEncoder>>,
        error_encoder: Box<dyn StreamEncoder>,
        guard: HealthGuard,
        journal: Journal,
    ) -> Self {
        let started = Instant::now();
        let taps = journal.capturing().then(|| Taps {
            client: FrameTap::new(started),
            upstream: Some(FrameTap::new(started)),
        });
        Self {
            upstream,
            buffered: buffered.into(),
            encoder,
            error_encoder,
            guard,
            journal,
            taps,
            stream_error: None,
            finished: false,
            logged: false,
        }
    }

    /// The response body that drives this pump as hyper polls it.
    pub(super) fn into_body(self) -> GatewayBody {
        let frames = stream::unfold(self, |mut pump| async move {
            let bytes = pump.next_bytes().await?;
            Some((Ok::<_, Infallible>(Frame::data(bytes)), pump))
        });
        StreamBody::new(frames).boxed_unsync()
    }

    fn observe(&mut self, event: &HubEvent) {
        if carries_content(event) {
            self.journal.first_content();
        }
        match event {
            HubEvent::TextDelta { text }
            | HubEvent::RefusalDelta { text }
            | HubEvent::ReasoningDelta { text } => {
                self.journal.generated(text);
            }
            HubEvent::ToolCallDelta { arguments, .. } => self.journal.generated(arguments),
            HubEvent::Usage { usage } => self.journal.add_usage(usage),
            HubEvent::Error { .. } => {}
            _ => {}
        }
    }

    /// Bytes for the client, and what the capture sees of them.
    fn deliver(&mut self, out: Bytes) -> Option<Bytes> {
        if out.is_empty() {
            return None;
        }
        if let Some(taps) = &mut self.taps {
            taps.client.feed(&out);
        }
        self.journal.sent_to_client(out.len());
        Some(out)
    }

    async fn next_bytes(&mut self) -> Option<Bytes> {
        while !self.finished {
            if self.stream_error.is_some() {
                return self.complete();
            }
            let mut chunk = match self.buffered.pop_front() {
                Some(chunk) => chunk,
                None => match self.upstream.next_chunk().await {
                    Some(Ok(chunk)) => chunk,
                    Some(Err(error)) => return self.fail(&error).await,
                    None => return self.complete(),
                },
            };
            if let Some(Taps {
                upstream: Some(tap),
                ..
            }) = &mut self.taps
            {
                tap.feed(&chunk.raw);
            }
            for event in &mut chunk.events {
                self.observe(event);
                if let HubEvent::Error { message, kind } = event {
                    let failure = classify(None, message);
                    let context = self.journal.context().clone();
                    let safe = redact_stream_error(context, message).await;
                    self.stream_error = Some((safe.clone(), failure));
                    *message = safe;
                    // A plain type word (`overloaded_error`) tells the client how to react; each
                    // encoder maps it into its own dialect. Anything else is not repeated.
                    let word = kind.as_deref().is_some_and(|kind| {
                        (1..=64).contains(&kind.len())
                            && kind.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                    });
                    if !word {
                        *kind = Some("upstream_error".to_owned());
                    }
                    break;
                }
            }
            let out_bytes = if let Some(encoder) = &mut self.encoder {
                let mut out = Vec::new();
                for event in &chunk.events {
                    out.extend(encoder.push(event));
                    if matches!(event, HubEvent::Error { .. }) {
                        break;
                    }
                }
                Bytes::from(out)
            } else if let Some((raw_range, event_range)) = chunk.error_frames.into_iter().next() {
                // Preserve every ordinary frame byte-for-byte, replacing only the complete error
                // frame. No prefix of a split error frame has been sent yet.
                let mut out = Vec::from(&chunk.raw[..raw_range.start]);
                for event in &chunk.events[event_range] {
                    out.extend(self.error_encoder.push(event));
                    if matches!(event, HubEvent::Error { .. }) {
                        break;
                    }
                }
                Bytes::from(out)
            } else {
                chunk.raw
            };
            if let Some(bytes) = self.deliver(out_bytes) {
                return Some(bytes);
            }
        }
        None
    }

    /// The upstream ended normally: close the client stream and log.
    fn complete(&mut self) -> Option<Bytes> {
        self.finished = true;
        let tail = self
            .encoder
            .as_mut()
            .map(|encoder| encoder.finish())
            .unwrap_or_default();
        let bytes = self.deliver(Bytes::from(tail));
        match self.stream_error.take() {
            Some((message, kind)) => self.finalize(
                Outcome::Failure,
                Ended::Failed {
                    kind,
                    error: message,
                    status: 200,
                },
            ),
            None => self.finalize(Outcome::Success, Ended::Success),
        }
        bytes
    }

    /// The upstream broke mid-stream: tell the client in its own protocol and log.
    async fn fail(&mut self, error: &AttemptError) -> Option<Bytes> {
        self.finished = true;
        let context = self.journal.context().clone();
        let message = redact_stream_error(context, &error.message()).await;
        let event = HubEvent::Error {
            message: message.clone(),
            kind: Some("upstream_error".to_owned()),
        };
        // Every break, a clean close without the end marker included, ends with an error frame in
        // the client's protocol after the bytes already forwarded: a client must never take half
        // an answer for a whole one (docs/architecture.md §8).
        let encoder = match &mut self.encoder {
            Some(encoder) => encoder,
            None => &mut self.error_encoder,
        };
        let mut out = encoder.push(&event);
        out.extend(encoder.finish());
        let bytes = self.deliver(Bytes::from(out));
        if matches!(error, AttemptError::Cancelled) {
            self.finalize(Outcome::Canceled, Ended::Canceled);
        } else {
            self.finalize(
                Outcome::Failure,
                Ended::Failed {
                    status: 200,
                    error: message,
                    kind: match error.kind() {
                        FailureKind::Unknown => FailureKind::ProviderError,
                        kind => kind,
                    },
                },
            );
        }
        bytes
    }

    fn finalize(&mut self, outcome: Outcome, ended: Ended) {
        if self.logged {
            return;
        }
        self.logged = true;
        self.finished = true;
        self.guard.finish(outcome);
        if let Some(taps) = self.taps.take() {
            self.journal
                .frames(taps.client.finish(), taps.upstream.map(FrameTap::finish));
        }
        self.journal.end(&ended);
    }
}

impl Drop for Pump {
    /// The client went away before the stream ended.
    fn drop(&mut self) {
        self.finalize(Outcome::Canceled, Ended::Canceled);
    }
}
