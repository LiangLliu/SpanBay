//! Shared request-log journal core used by both the in-process client (`client::journal`) and
//! the local gateway (`gateway::journal`).
//!
//! Collects per-attempt rows and phase timings, tracks single-provider fallback attribution when
//! every candidate is skipped, and builds the shared [`RequestLogEntry`] skeleton on completion.

use std::time::Instant;

use serde_json::{Value, json};

use spanbay_base::time::ceil_ms;
use spanbay_model::phase::PhaseValue;

use crate::llm::capture_record::{AttemptTiming, TimingJson};
use crate::llm::failover::describe;
use crate::llm::failure::FailureKind;
use crate::llm::hub::HubUsage;
use crate::llm::records::RequestLogEntry;
use crate::llm::router::{SkippedTarget, Target};
use crate::llm::upstream::{AttemptError, UpstreamMeta};
use crate::llm::wire::Protocol;

/// How a call ended, for its row.
pub(crate) enum Ended {
    /// The answer was delivered in full.
    Success,
    /// The call failed with `status`, the error text and the failure category.
    Failed {
        status: u16,
        error: String,
        kind: FailureKind,
    },
    /// The caller went away (cancel token or dropped future/stream).
    Canceled,
}

/// The target and connection of the attempt that served (or last ran).
pub(crate) struct AttemptedCore {
    pub provider_id: String,
    pub provider_name: String,
    pub key_id: String,
    pub model: String,
    pub protocol: Option<Protocol>,
    pub meta: UpstreamMeta,
    /// First content event reached the caller at this instant.
    pub first_content: Option<Instant>,
    /// The attempt delivered an answer (it serves).
    pub serving: bool,
    /// True from `attempting` until `failed`, `canceled` or `serving` records the attempt.
    pub in_flight: bool,
}

/// Single-provider fallback attribution when every candidate was skipped before any attempt ran.
pub(crate) enum SkippedAttribution {
    None,
    One {
        provider_id: String,
        provider_name: String,
        key_id: Option<String>,
        model: Option<String>,
    },
    Ambiguous,
}

impl SkippedAttribution {
    pub(crate) fn note(
        &mut self,
        provider_id: &str,
        provider_name: &str,
        key_id: Option<&str>,
        model: &str,
    ) {
        match self {
            Self::None => {
                *self = Self::One {
                    provider_id: provider_id.to_owned(),
                    provider_name: provider_name.to_owned(),
                    key_id: key_id.map(str::to_owned),
                    model: Some(model.to_owned()),
                };
            }
            Self::One {
                provider_id: known_provider,
                key_id: known_key,
                model: known_model,
                ..
            } => {
                if known_provider != provider_id {
                    *self = Self::Ambiguous;
                    return;
                }
                if known_key.as_deref() != key_id {
                    *known_key = None;
                }
                if known_model.as_deref() != Some(model) {
                    *known_model = None;
                }
            }
            Self::Ambiguous => {}
        }
    }
}

/// One entry of the row's attempt list (no secrets).
struct AttemptRow<'a> {
    provider: &'a str,
    key_id: Option<&'a str>,
    model: &'a str,
    protocol: Option<Protocol>,
    status: Option<u16>,
    outcome: &'a str,
    latency_ms: u64,
    error: Option<String>,
    retry_after_s: Option<u64>,
}

impl AttemptRow<'_> {
    fn json(self) -> Value {
        let mut row = json!({
            "provider": self.provider,
            "key_id": self.key_id,
            "model": self.model,
            "protocol": self.protocol.map(Protocol::as_str),
            "status": self.status,
            "outcome": self.outcome,
            "latency_ms": self.latency_ms,
            "error": self.error,
        });
        if let Some(wait) = self.retry_after_s {
            row["retry_after_s"] = json!(wait);
        }
        row
    }
}

/// Milliseconds since `started`, rounded up like the headers time, so the parts of an attempt
/// never add up to more than its end.
pub(crate) fn millis(started: Instant) -> u64 {
    ceil_ms(started.elapsed())
}

/// Output of [`JournalCore::finalize`], ready for client- or gateway-specific decoration.
pub(crate) struct FinalizedJournal {
    pub entry: RequestLogEntry,
    pub facts: Option<AttemptedCore>,
    pub serving: bool,
    pub usage: HubUsage,
    /// Estimated output tokens tallied incrementally from generated text (`None` when empty).
    pub generated_tokens: Option<u64>,
    pub timing: Option<TimingJson>,
    pub outcome: &'static str,
    pub protocol_out: Option<Protocol>,
}

/// Shared state of one call journal across client and gateway paths.
pub(crate) struct JournalCore {
    requested: String,
    stream: bool,
    started: Instant,
    ts_ms: i64,
    attempts: Vec<Value>,
    timings: Vec<AttemptTiming>,
    last: Option<AttemptedCore>,
    skipped: SkippedAttribution,
    usage: HubUsage,
    generated_tally: spanbay_model::tokens::Tally,
    generated_bytes: usize,
    logged: bool,
}

impl JournalCore {
    pub(crate) fn new(requested: &str, stream: bool, ts_ms: i64) -> Self {
        Self {
            requested: requested.to_owned(),
            stream,
            started: Instant::now(),
            ts_ms,
            attempts: Vec::new(),
            timings: Vec::new(),
            last: None,
            skipped: SkippedAttribution::None,
            usage: HubUsage::default(),
            generated_tally: spanbay_model::tokens::Tally::default(),
            generated_bytes: 0,
            logged: false,
        }
    }

    pub(crate) fn skipped_targets(&mut self, skipped: &[SkippedTarget]) {
        for skipped in skipped {
            self.skipped.note(
                &skipped.provider_id,
                &skipped.provider_name,
                skipped.key_id.as_deref(),
                &skipped.model,
            );
            self.skipped_row(
                &skipped.provider_name,
                skipped.key_id.as_deref(),
                &skipped.model,
                &skipped.reason,
            );
        }
    }

    pub(crate) fn skipped_row(
        &mut self,
        provider: &str,
        key_id: Option<&str>,
        model: &str,
        reason: &str,
    ) {
        self.attempts.push(
            AttemptRow {
                provider,
                key_id,
                model,
                protocol: None,
                status: None,
                outcome: "skipped",
                latency_ms: 0,
                error: Some(reason.to_owned()),
                retry_after_s: None,
            }
            .json(),
        );
    }

    pub(crate) fn skipped(&mut self, target: &Target, key_id: Option<&str>, reason: &str) {
        self.skipped.note(
            &target.provider_id,
            &target.provider_name,
            key_id,
            &target.model,
        );
        self.skipped_row(&target.provider_name, key_id, &target.model, reason);
    }

    pub(crate) fn remember(
        &mut self,
        target: &Target,
        protocol: Option<Protocol>,
        meta: UpstreamMeta,
        serving: bool,
        in_flight: bool,
    ) {
        self.last = Some(AttemptedCore {
            provider_id: target.provider_id.clone(),
            provider_name: target.provider_name.clone(),
            key_id: target.key_id.clone(),
            model: target.model.clone(),
            protocol,
            meta,
            first_content: None,
            serving,
            in_flight,
        });
    }

    pub(crate) fn record_failed(
        &mut self,
        target: &Target,
        protocol: Option<Protocol>,
        meta: UpstreamMeta,
        error: &AttemptError,
        include_retry_after: bool,
    ) {
        let (outcome, reason) = describe(error);
        let latency = millis(meta.started());
        let retry_after_s = include_retry_after
            .then(|| {
                error
                    .retry_after()
                    .filter(|_| matches!(error.status(), Some(429 | 503)))
                    .and_then(|wait| u64::try_from(wait.as_millis().div_ceil(1000)).ok())
            })
            .flatten();
        self.attempts.push(
            AttemptRow {
                provider: &target.provider_name,
                key_id: Some(&target.key_id),
                model: &target.model,
                protocol,
                status: error.status().or(meta.status),
                outcome,
                latency_ms: latency,
                error: Some(reason),
                retry_after_s,
            }
            .json(),
        );
        self.timings
            .push(meta.timing(PhaseValue::NotNeeded, latency));
        self.remember(target, protocol, meta, false, false);
    }

    pub(crate) fn record_canceled(
        &mut self,
        target: &Target,
        protocol: Option<Protocol>,
        meta: UpstreamMeta,
    ) {
        let latency = millis(meta.started());
        self.attempts.push(
            AttemptRow {
                provider: &target.provider_name,
                key_id: Some(&target.key_id),
                model: &target.model,
                protocol,
                status: meta.status,
                outcome: "canceled",
                latency_ms: latency,
                error: None,
                retry_after_s: None,
            }
            .json(),
        );
        self.timings
            .push(meta.timing(PhaseValue::NotNeeded, latency));
        self.remember(target, protocol, meta, false, false);
    }

    pub(crate) fn first_content(&mut self) {
        if let Some(last) = self
            .last
            .as_mut()
            .filter(|last| last.first_content.is_none())
        {
            last.first_content = Some(Instant::now());
        }
    }

    pub(crate) fn generated(&mut self, text: &str) {
        if !text.is_empty() && self.generated_bytes < crate::llm::hub::MAX_TEXT_BYTES {
            self.generated_tally.text(text);
            self.generated_bytes = self.generated_bytes.saturating_add(text.len());
        }
    }
    pub(crate) fn add_usage(&mut self, usage: &HubUsage) {
        self.usage.merge(usage);
    }

    /// Finalizes the call once, returning `None` if already logged.
    pub(crate) fn finalize(
        &mut self,
        ended: &Ended,
        on_in_flight: impl FnOnce(&AttemptedCore),
    ) -> Option<FinalizedJournal> {
        if self.logged {
            return None;
        }
        self.logged = true;
        let (status, outcome, error, kind) = match ended {
            Ended::Success => (200, "success", None, None),
            Ended::Failed {
                status,
                error,
                kind,
            } => (*status, "failure", Some(error.clone()), Some(*kind)),
            Ended::Canceled => (
                if self.last.as_ref().is_some_and(|last| last.serving) {
                    200
                } else {
                    499
                },
                "canceled",
                None,
                Some(FailureKind::Cancelled),
            ),
        };
        let mut attempts = std::mem::take(&mut self.attempts);
        let mut timings = std::mem::take(&mut self.timings);
        let mut ttft_ms = None;
        let serving_last = if self.last.as_ref().is_some_and(|last| last.serving) {
            self.last.take()
        } else {
            None
        };
        if let Some(last) = serving_last {
            let first = last.first_content.map(|at| {
                u64::try_from(
                    at.saturating_duration_since(last.meta.started())
                        .as_millis(),
                )
                .unwrap_or(u64::MAX)
            });
            ttft_ms = last.first_content.map(|at| {
                u64::try_from(at.saturating_duration_since(self.started).as_millis())
                    .unwrap_or(u64::MAX)
            });
            let first_token = if !self.stream {
                PhaseValue::NotNeeded
            } else {
                first.map_or(PhaseValue::NotMeasured, |at| {
                    PhaseValue::Ms(at.saturating_sub(last.meta.headers_ms.unwrap_or(0)))
                })
            };
            // The parts of the attempt (time to headers, then to the first token) fit in its end.
            let end_ms = millis(last.meta.started())
                .max(last.meta.headers_ms.unwrap_or(0) + first_token.ms().unwrap_or(0));
            attempts.push(
                AttemptRow {
                    provider: &last.provider_name,
                    key_id: Some(&last.key_id),
                    model: &last.model,
                    protocol: last.protocol,
                    status: last.meta.status,
                    outcome,
                    latency_ms: end_ms,
                    error: error.clone(),
                    retry_after_s: None,
                }
                .json(),
            );
            timings.push(last.meta.timing(first_token, end_ms));
            self.last = Some(last);
        } else if let Some(last) = self.last.as_ref().filter(|last| last.in_flight) {
            on_in_flight(last);
            let latency = millis(last.meta.started());
            attempts.push(
                AttemptRow {
                    provider: &last.provider_name,
                    key_id: Some(&last.key_id),
                    model: &last.model,
                    protocol: last.protocol,
                    status: last.meta.status,
                    outcome,
                    latency_ms: latency,
                    error: error.clone(),
                    retry_after_s: None,
                }
                .json(),
            );
            timings.push(last.meta.timing(PhaseValue::NotNeeded, latency));
        }
        let ended_attempt_ms: u64 = timings.iter().filter_map(|t| t.end_ms.ms()).sum();
        // The call took at least as long as its attempts (rounding up can make them add to more).
        let total_ms = millis(self.started).max(ended_attempt_ms);
        let facts = self.last.take();
        let serving = facts.as_ref().is_some_and(|last| last.serving);
        let protocol_out = facts.as_ref().and_then(|last| last.protocol);
        let (provider_id, provider_name, key_id, upstream_model) = match &facts {
            Some(last) => (
                Some(last.provider_id.clone()),
                Some(last.provider_name.clone()),
                Some(last.key_id.clone()),
                Some(last.model.clone()),
            ),
            None => match std::mem::replace(&mut self.skipped, SkippedAttribution::None) {
                SkippedAttribution::One {
                    provider_id,
                    provider_name,
                    key_id,
                    model,
                } => (Some(provider_id), Some(provider_name), key_id, model),
                SkippedAttribution::None | SkippedAttribution::Ambiguous => {
                    (None, None, None, None)
                }
            },
        };
        let timing = (!timings.is_empty()).then(|| TimingJson {
            queue_ms: total_ms.saturating_sub(ended_attempt_ms),
            attempts: timings,
        });
        let entry = RequestLogEntry {
            ts_ms: self.ts_ms,
            requested_model: self.requested.clone(),
            provider_id,
            provider_name,
            key_id,
            upstream_model,
            protocol_out: protocol_out.map(|protocol| protocol.as_str().to_owned()),
            status,
            outcome: outcome.to_owned(),
            stream: self.stream,
            latency_ms: total_ms,
            ttft_ms,
            attempts: Value::Array(attempts),
            error,
            // Retired with aliases; the column keeps old rows only.
            alias: None,
            failure_kind: kind,
            upstream_request_id: facts
                .as_ref()
                .and_then(|last| last.meta.upstream_request_id.clone()),
            ..RequestLogEntry::default()
        };
        let generated_tokens = (self.generated_bytes > 0).then(|| self.generated_tally.tokens());
        self.generated_tally = spanbay_model::tokens::Tally::default();
        self.generated_bytes = 0;
        Some(FinalizedJournal {
            entry,
            facts,
            serving,
            usage: std::mem::take(&mut self.usage),
            generated_tokens,
            timing,
            outcome,
            protocol_out,
        })
    }
}
