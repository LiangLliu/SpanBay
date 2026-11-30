//! The request-log row of one in-process chat call (source `agent`).
//!
//! Single responsibility: wrap [`JournalCore`] with agent-specific metadata (`run_id`,
//! `message_id`, `purpose`, `finish_reason`) and submit one `agent` row on the runtime's log
//! writer when the call ends, however it ends.

use std::sync::Arc;

use crate::llm::gateway::logwriter::LogJob;
use crate::llm::hub::{HubFinish, HubUsage};
pub(super) use crate::llm::journal::{Ended, JournalCore};
use crate::llm::router::{Plan, SkippedTarget, Target};
use crate::llm::runtime::{LlmRuntime, now_ms};
use crate::llm::upstream::{AttemptError, UpstreamMeta};
use crate::llm::usage::estimate_tokens;
use crate::llm::wire::Protocol;

/// The row of one call, queued when the call ends.
pub(super) struct Journal {
    runtime: Arc<LlmRuntime>,
    tag: super::CallTag,
    core: JournalCore,
    /// How the serving answer ended, when the stream or answer said.
    finish: Option<HubFinish>,
}

impl Journal {
    /// Starts the row of a call for `requested` (the `provider/model` the caller used).
    pub(super) fn new(
        runtime: &Arc<LlmRuntime>,
        tag: &super::CallTag,
        requested: &str,
        stream: bool,
    ) -> Self {
        Self {
            runtime: Arc::clone(runtime),
            tag: tag.clone(),
            core: JournalCore::new(requested, stream, now_ms()),
            finish: None,
        }
    }

    /// Notes how the serving answer ended.
    pub(super) fn finished(&mut self, finish: &HubFinish) {
        self.finish = Some(finish.clone());
    }

    /// Notes the targets the plan left out (`skipped: disabled`...).
    pub(super) fn planned(&mut self, plan: &Plan) {
        self.core.skipped_targets(&plan.skipped);
    }

    /// Lists the targets a plan left out, also when the plan failed.
    pub(super) fn skipped_targets(&mut self, skipped: &[SkippedTarget]) {
        self.core.skipped_targets(skipped);
    }

    /// A target refused at attempt time (its circuit opened or a probe is in flight).
    pub(super) fn skipped(&mut self, target: &Target, reason: &str) {
        self.core.skipped(target, Some(&target.key_id), reason);
    }

    /// An attempt against `target` is starting (a drop before response headers still keeps its
    /// provider, key and model on the row).
    pub(super) fn attempting(&mut self, target: &Target) {
        self.core
            .remember(target, None, UpstreamMeta::unsent(), false, true);
    }

    /// An attempt failed before it served anything.
    pub(super) fn failed(
        &mut self,
        target: &Target,
        protocol: Option<Protocol>,
        meta: UpstreamMeta,
        error: &AttemptError,
    ) {
        self.core
            .record_failed(target, protocol, meta, error, false);
    }

    /// An attempt was cancelled before it served anything.
    pub(super) fn canceled(
        &mut self,
        target: &Target,
        protocol: Option<Protocol>,
        meta: UpstreamMeta,
    ) {
        self.core.record_canceled(target, protocol, meta);
    }

    /// An attempt answered and now serves the call.
    pub(super) fn serving(
        &mut self,
        target: &Target,
        protocol: Option<Protocol>,
        meta: UpstreamMeta,
    ) {
        self.core.remember(target, protocol, meta, true, false);
    }

    /// The serving stream delivered its first content event (the first one counts).
    pub(super) fn first_content(&mut self) {
        self.core.first_content();
    }

    /// Notes what the serving stream delivered, for the estimate of a call cut short.
    pub(super) fn generated(&mut self, text: &str) {
        self.core.generated(text);
    }

    /// Takes the token counts a stream or answer reported.
    pub(super) fn add_usage(&mut self, usage: &HubUsage) {
        self.core.add_usage(usage);
    }

    /// Ends the call and queues its row (once).
    pub(super) fn end(&mut self, ended: &Ended) {
        let Some(mut done) = self.core.finalize(ended, |_| {}) else {
            return;
        };
        let failed_over = done.entry.attempts.as_array().is_some_and(|a| a.len() > 1);
        // A call cut short after it served (cancelled, or broken mid-stream) is billed for
        // what it received; output the upstream never reported is estimated from the text.
        let mut tokens_estimated = false;
        if done.serving
            && done.outcome != "success"
            && done.usage.output_tokens.is_none()
            && !done.generated.is_empty()
        {
            done.usage.output_tokens = Some(estimate_tokens(&done.generated));
            done.usage.input_tokens.get_or_insert(0);
            tokens_estimated = true;
        }
        done.entry.protocol_in = done
            .protocol_out
            .unwrap_or(Protocol::OpenaiChat)
            .as_str()
            .to_owned();
        done.entry.input_tokens = done.usage.input_tokens;
        done.entry.output_tokens = done.usage.output_tokens;
        done.entry.cached_tokens = done.usage.cached_input_tokens;
        done.entry.cache_write_tokens = done.usage.cache_write_tokens;
        done.entry.reasoning_tokens = done.usage.reasoning_tokens;
        done.entry.tokens_estimated = tokens_estimated;
        done.entry.source = "agent".to_owned();
        done.entry.source_ref.clone_from(&self.tag.session);
        done.entry.session_id.clone_from(&self.tag.session);
        done.entry.request_id = Some(crate::llm::store::new_request_id());
        done.entry.run_id = self.tag.meta.as_ref().map(|meta| meta.run_id.clone());
        done.entry.message_id = self
            .tag
            .meta
            .as_ref()
            .and_then(|meta| meta.message_id.clone());
        done.entry.purpose = self
            .tag
            .meta
            .as_ref()
            .map(|meta| meta.purpose.as_str().to_owned());
        done.entry.finish_reason = self.finish.as_ref().map(finish_reason);
        done.entry.timing = done.timing;

        let mut job = LogJob::from_entry(done.entry);
        job.any_attempt_failed = failed_over || done.outcome == "failure";
        // A writer that cannot start loses the row; the call itself is unaffected.
        if let Ok(log) = self.runtime.log() {
            log.submit(job);
        }
    }
}

/// The stored word of how an answer ended (`finish_reason`).
fn finish_reason(finish: &HubFinish) -> String {
    match finish {
        HubFinish::Pause => "needs_continuation".to_owned(),
        HubFinish::Other(word) => word.chars().take(64).collect(),
        _ => finish.as_str().to_owned(),
    }
}

impl Drop for Journal {
    fn drop(&mut self) {
        self.end(&Ended::Canceled);
    }
}
