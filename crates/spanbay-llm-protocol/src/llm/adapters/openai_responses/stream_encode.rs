//! Client stream encoding: hub events to a Responses SSE stream. This module keeps the stream's
//! state; `stream_emit` writes the frames.

use serde_json::Value;

use spanbay_model::hub::{
    HubCitation, HubEvent, HubFinish, HubUsage, MAX_REASONING_BYTES, MAX_TEXT_BYTES,
    MAX_TOOL_ARGUMENT_BYTES, too_large,
};
use spanbay_model::wire::Protocol;

use super::DEFAULT_RESPONSE_ID;
use super::encode_items::{
    Outcome, ResponseHead, annotation_json, client_reasoning_item, function_call_item,
    is_own_search, message_item, output_text_part, reasoning_item, refusal_part, response_object,
    status_of, web_search_call_item,
};
use super::stream_emit::{Emitter, PartKind};
use crate::llm::adapters::{StreamEncoder, unix_now, utf16_len};

/// Appends `delta` to `acc` unless that would take it past `cap` bytes; `false` when refused.
fn append_capped(acc: &mut String, delta: &str, cap: usize) -> bool {
    if acc.len() + delta.len() > cap {
        return false;
    }
    acc.push_str(delta);
    true
}

/// The `code` of a failed response: the documented code the error kind names, else
/// `server_error`.
fn failure_code(kind: Option<&str>) -> &'static str {
    match kind {
        Some("rate_limit_exceeded" | "rate_limit_error" | "rate_limit" | "rate_limited") => {
            "rate_limit_exceeded"
        }
        Some("invalid_prompt") => "invalid_prompt",
        Some("invalid_image") => "invalid_image",
        _ => "server_error",
    }
}

/// The content part of a message being streamed.
struct OpenPart {
    kind: PartKind,
    text: String,
    annotations: Vec<Value>,
    /// The prefix of `text` that `cited_len` already counts: citations count the text
    /// lazily, so a stream without citations never counts it.
    counted_bytes: usize,
    /// The length of `text[..counted_bytes]` in UTF-16 units, the unit of citation indices.
    cited_len: u32,
}

/// The message or reasoning item being streamed; at most one is open at a time.
enum OpenBlock {
    Message {
        output_index: usize,
        item_id: String,
        /// The closed content parts.
        content: Vec<Value>,
        /// The open part, numbered `content.len()`.
        part: Option<OpenPart>,
    },
    Reasoning {
        output_index: usize,
        item_id: String,
        text: String,
    },
}

/// What proves a reasoning item to its producer: another protocol's signature or encrypted
/// payload, or this protocol's encrypted content.
#[derive(Default)]
struct Proof {
    id: Option<String>,
    signature: Option<String>,
    encrypted: Option<String>,
}

/// A function call item; calls stay open until the stream finishes.
struct ToolItem {
    index: u32,
    output_index: usize,
    item_id: String,
    call_id: String,
    name: String,
    arguments: String,
}

enum Closing {
    Block(OpenBlock, Proof),
    Tool(ToolItem),
}

impl Closing {
    fn output_index(&self) -> usize {
        match self {
            Self::Block(
                OpenBlock::Message { output_index, .. } | OpenBlock::Reasoning { output_index, .. },
                _,
            ) => *output_index,
            Self::Tool(tool) => tool.output_index,
        }
    }
}

pub(super) struct ResponsesEncoder {
    emitter: Emitter,
    created_at: u64,
    started: bool,
    /// An error went out or the stream finished; nothing more is written.
    finished: bool,
    /// The reason of the `Finish` event; `finish` writes the terminal frame.
    finish_reason: Option<HubFinish>,
    origin: Option<Protocol>,
    id: String,
    model: String,
    usage: HubUsage,
    next_output: usize,
    /// Closed items with their output index. Tool items close last, so this order differs from
    /// the output index and the final response sorts it.
    output: Vec<(usize, Value)>,
    open: Option<OpenBlock>,
    tools: Vec<ToolItem>,
}

impl ResponsesEncoder {
    pub(super) fn new() -> Self {
        Self {
            emitter: Emitter::new(),
            created_at: unix_now(),
            started: false,
            finished: false,
            finish_reason: None,
            origin: None,
            id: DEFAULT_RESPONSE_ID.into(),
            model: String::new(),
            usage: HubUsage::default(),
            next_output: 0,
            output: Vec::new(),
            open: None,
            tools: Vec::new(),
        }
    }

    fn head(&self) -> ResponseHead<'_> {
        ResponseHead {
            id: &self.id,
            model: &self.model,
            created_at: self.created_at,
        }
    }

    /// Every closed item in output order. Only terminal frames call it, so the items move out.
    fn take_output(&mut self) -> Vec<Value> {
        let mut items = std::mem::take(&mut self.output);
        items.sort_by_key(|(output_index, _)| *output_index);
        items.into_iter().map(|(_, item)| item).collect()
    }

    fn start(&mut self, out: &mut Vec<u8>) {
        if self.started {
            return;
        }
        self.started = true;
        let response = response_object(&self.head(), &Outcome::InProgress, Vec::new());
        self.emitter.started(out, response);
    }

    /// `Start`: the first one names the response; every one opens the stream if it is not open.
    fn on_start(&mut self, out: &mut Vec<u8>, id: &str, model: &str) {
        if !self.started {
            if !id.is_empty() {
                id.clone_into(&mut self.id);
            }
            model.clone_into(&mut self.model);
        }
        self.start(out);
    }

    /// `Finish`: closes every open item and keeps the reason for the terminal frame.
    fn on_finish(&mut self, out: &mut Vec<u8>, reason: &HubFinish) {
        self.start(out);
        self.close_all(out);
        self.finish_reason = Some(reason.clone());
    }

    fn alloc(&mut self) -> usize {
        let output_index = self.next_output;
        self.next_output += 1;
        output_index
    }

    /// The reasoning item toward the client. The item keeps the id its added event carried, so an
    /// upstream item id is not repeated; the encrypted payload carries the reasoning to the next
    /// turn.
    fn reasoning_output(&self, item_id: &str, text: &str, proof: &Proof) -> Value {
        client_reasoning_item(
            text,
            proof.signature.as_deref(),
            proof.encrypted.as_deref(),
            proof.id.as_deref(),
            self.origin,
            item_id,
        )
        .unwrap_or_else(|| reasoning_item(item_id, text, None))
    }

    /// Writes the closing events of an item and records it for the final response.
    fn finish_item(&mut self, out: &mut Vec<u8>, closing: Closing) {
        let output_index = closing.output_index();
        let item = match closing {
            Closing::Block(
                OpenBlock::Message {
                    item_id,
                    mut content,
                    part,
                    ..
                },
                _,
            ) => {
                if let Some(part) = part {
                    let value = self.close_part(out, output_index, &item_id, content.len(), part);
                    content.push(value);
                }
                message_item(&item_id, "completed", content)
            }
            Closing::Block(OpenBlock::Reasoning { item_id, text, .. }, proof) => {
                self.emitter
                    .reasoning_closed(out, output_index, &item_id, &text);
                self.reasoning_output(&item_id, &text, &proof)
            }
            Closing::Tool(tool) => {
                self.emitter.arguments_done(
                    out,
                    output_index,
                    &tool.item_id,
                    &tool.name,
                    &tool.arguments,
                );
                function_call_item(
                    &tool.item_id,
                    "completed",
                    &tool.call_id,
                    &tool.name,
                    &tool.arguments,
                )
            }
        };
        self.emitter.item_done(out, output_index, item.clone());
        self.output.push((output_index, item));
    }

    /// Writes the done events of a content part and returns the part.
    fn close_part(
        &mut self,
        out: &mut Vec<u8>,
        output_index: usize,
        item_id: &str,
        content_index: usize,
        part: OpenPart,
    ) -> Value {
        let value = match part.kind {
            PartKind::Text => output_text_part(&part.text, part.annotations),
            PartKind::Refusal => refusal_part(&part.text),
        };
        self.emitter.part_closed(
            out,
            output_index,
            item_id,
            content_index,
            part.kind,
            &part.text,
            value.clone(),
        );
        value
    }

    fn close_block(&mut self, out: &mut Vec<u8>, proof: Proof) {
        if let Some(open) = self.open.take() {
            self.finish_item(out, Closing::Block(open, proof));
        }
    }

    /// Closes the open block and every tool call, in output order.
    fn close_all(&mut self, out: &mut Vec<u8>) {
        let mut closing: Vec<Closing> = self
            .open
            .take()
            .map(|open| Closing::Block(open, Proof::default()))
            .into_iter()
            .collect();
        closing.extend(
            std::mem::take(&mut self.tools)
                .into_iter()
                .map(Closing::Tool),
        );
        closing.sort_by_key(Closing::output_index);
        for item in closing {
            self.finish_item(out, item);
        }
    }

    /// Opens a message with an open part of `kind` unless one is open; a part of the other kind
    /// closes first.
    fn ensure_part(&mut self, out: &mut Vec<u8>, kind: PartKind) {
        if !matches!(self.open, Some(OpenBlock::Message { .. })) {
            self.close_block(out, Proof::default());
            let output_index = self.alloc();
            let item_id = format!("msg_{output_index}");
            self.emitter.message_opened(out, output_index, &item_id);
            self.open = Some(OpenBlock::Message {
                output_index,
                item_id,
                content: Vec::new(),
                part: None,
            });
        }
        let Some(OpenBlock::Message {
            output_index,
            item_id,
            content,
            part,
        }) = self.open.take()
        else {
            return;
        };
        let mut content = content;
        let part = match part {
            Some(open) if open.kind == kind => Some(open),
            other => {
                if let Some(open) = other {
                    let value = self.close_part(out, output_index, &item_id, content.len(), open);
                    content.push(value);
                }
                self.emitter
                    .part_opened(out, output_index, &item_id, content.len(), kind);
                Some(OpenPart {
                    kind,
                    text: String::new(),
                    annotations: Vec::new(),
                    counted_bytes: 0,
                    cited_len: 0,
                })
            }
        };
        self.open = Some(OpenBlock::Message {
            output_index,
            item_id,
            content,
            part,
        });
    }

    fn ensure_reasoning(&mut self, out: &mut Vec<u8>) {
        if matches!(self.open, Some(OpenBlock::Reasoning { .. })) {
            return;
        }
        self.close_block(out, Proof::default());
        let output_index = self.alloc();
        let item_id = format!("rs_{output_index}");
        self.emitter.reasoning_opened(out, output_index, &item_id);
        self.open = Some(OpenBlock::Reasoning {
            output_index,
            item_id,
            text: String::new(),
        });
    }

    fn open_tool(&mut self, out: &mut Vec<u8>, index: u32, call_id: &str, name: &str) {
        self.close_block(out, Proof::default());
        let output_index = self.alloc();
        let item_id = format!("fc_{output_index}");
        self.emitter
            .tool_opened(out, output_index, &item_id, call_id, name);
        self.tools.push(ToolItem {
            index,
            output_index,
            item_id,
            call_id: call_id.to_owned(),
            name: name.to_owned(),
            arguments: String::new(),
        });
    }

    fn on_part_delta(&mut self, out: &mut Vec<u8>, kind: PartKind, delta: &str) {
        self.start(out);
        self.ensure_part(out, kind);
        let Some(OpenBlock::Message {
            output_index,
            item_id,
            content,
            part: Some(part),
        }) = &mut self.open
        else {
            return;
        };
        if !append_capped(&mut part.text, delta, MAX_TEXT_BYTES) {
            return self.fail(out, &too_large("answer text", MAX_TEXT_BYTES), None);
        }
        self.emitter
            .part_delta(out, *output_index, item_id, content.len(), kind, delta);
    }

    fn on_reasoning_delta(&mut self, out: &mut Vec<u8>, delta: &str) {
        if delta.is_empty() {
            return;
        }
        self.start(out);
        self.ensure_reasoning(out);
        let Some(OpenBlock::Reasoning {
            output_index,
            item_id,
            text,
        }) = &mut self.open
        else {
            return;
        };
        if !append_capped(text, delta, MAX_REASONING_BYTES) {
            return self.fail(out, &too_large("reasoning text", MAX_REASONING_BYTES), None);
        }
        self.emitter
            .reasoning_delta(out, *output_index, item_id, delta);
    }

    /// The proof of a reasoning block: it closes the open reasoning item, or, when none is open
    /// (a block without readable text), goes out as a reasoning item of its own. An empty proof
    /// with nothing open adds nothing.
    fn on_proof(&mut self, out: &mut Vec<u8>, proof: Proof) {
        self.start(out);
        if matches!(self.open, Some(OpenBlock::Reasoning { .. })) {
            return self.close_block(out, proof);
        }
        if proof.id.is_none() && proof.signature.is_none() && proof.encrypted.is_none() {
            return;
        }
        self.close_block(out, Proof::default());
        let output_index = self.alloc();
        let item_id = format!("rs_{output_index}");
        let added = reasoning_item(&item_id, "", None);
        self.emitter.item_added(out, output_index, added);
        let item = self.reasoning_output(&item_id, "", &proof);
        self.emitter.item_done(out, output_index, item.clone());
        self.output.push((output_index, item));
    }

    fn on_tool_delta(&mut self, out: &mut Vec<u8>, index: u32, delta: &str) {
        let Some(tool) = self.tools.iter_mut().rev().find(|tool| tool.index == index) else {
            return;
        };
        if !append_capped(&mut tool.arguments, delta, MAX_TOOL_ARGUMENT_BYTES) {
            return self.fail(
                out,
                &too_large("tool-call arguments", MAX_TOOL_ARGUMENT_BYTES),
                None,
            );
        }
        self.emitter
            .arguments_delta(out, tool.output_index, &tool.item_id, delta);
    }

    /// Adds a citation to the open text part (opening one when needed); without a range it covers
    /// the part's text so far.
    fn cite(&mut self, out: &mut Vec<u8>, citation: &HubCitation) {
        self.ensure_part(out, PartKind::Text);
        let Some(OpenBlock::Message {
            output_index,
            item_id,
            content,
            part: Some(part),
        }) = &mut self.open
        else {
            return;
        };
        // `text` only grows by whole strings, so `counted_bytes` is always a char boundary.
        let uncounted = part.text.get(part.counted_bytes..).unwrap_or_default();
        part.cited_len = part.cited_len.saturating_add(utf16_len(uncounted));
        part.counted_bytes = part.text.len();
        let annotation = annotation_json(citation, 0, part.cited_len);
        let annotation_index = part.annotations.len();
        part.annotations.push(annotation.clone());
        self.emitter.annotation_added(
            out,
            *output_index,
            item_id,
            content.len(),
            annotation_index,
            annotation,
        );
    }

    /// An own web search: added and done at once, since the search already ran upstream.
    fn search_call(&mut self, out: &mut Vec<u8>, id: &str, input: &Value) {
        self.close_block(out, Proof::default());
        let output_index = self.alloc();
        let added = web_search_call_item(id, "in_progress", input);
        self.emitter.item_added(out, output_index, added);
        let item = web_search_call_item(id, "completed", input);
        self.emitter.item_done(out, output_index, item.clone());
        self.output.push((output_index, item));
    }

    /// Ends the stream with an `error` event and a `response.failed` event that carries the
    /// items finished so far.
    fn fail(&mut self, out: &mut Vec<u8>, message: &str, kind: Option<&str>) {
        self.emitter.error(out, message, kind);
        let output = self.take_output();
        let outcome = Outcome::Failed {
            code: failure_code(kind),
            message,
            usage: &self.usage,
        };
        let response = response_object(&self.head(), &outcome, output);
        self.emitter.ended(out, "response.failed", response);
        self.finished = true;
    }
}

impl StreamEncoder for ResponsesEncoder {
    fn push(&mut self, event: &HubEvent) -> Vec<u8> {
        let mut out = Vec::new();
        if self.finished {
            return out;
        }
        match event {
            HubEvent::Start { id, model } => self.on_start(&mut out, id, model),
            HubEvent::TextDelta { text } => self.on_part_delta(&mut out, PartKind::Text, text),
            HubEvent::RefusalDelta { text } => {
                self.on_part_delta(&mut out, PartKind::Refusal, text);
            }
            HubEvent::ReasoningDelta { text } => self.on_reasoning_delta(&mut out, text),
            HubEvent::ReasoningSignature { signature } => {
                let proof = Proof {
                    id: None,
                    signature: Some(signature.clone()),
                    encrypted: None,
                };
                self.on_proof(&mut out, proof);
            }
            HubEvent::RedactedReasoning { data } => {
                let proof = Proof {
                    id: None,
                    signature: None,
                    encrypted: Some(data.clone()),
                };
                self.on_proof(&mut out, proof);
            }
            HubEvent::ReasoningItem { id, encrypted } => {
                let proof = Proof {
                    id: id.clone(),
                    signature: None,
                    encrypted: encrypted.clone(),
                };
                self.on_proof(&mut out, proof);
            }
            HubEvent::TextSignature { .. }
            | HubEvent::Served { .. }
            | HubEvent::ServerToolResult { .. } => {}
            HubEvent::Origin { protocol } => self.origin = Some(*protocol),
            HubEvent::ToolCallStart {
                index, id, name, ..
            } => {
                self.start(&mut out);
                self.open_tool(&mut out, *index, id, name);
            }
            HubEvent::ToolCallDelta { index, arguments } => {
                self.on_tool_delta(&mut out, *index, arguments);
            }
            HubEvent::Usage { usage } => self.usage.merge(usage),
            HubEvent::Citation { citation } => {
                self.start(&mut out);
                self.cite(&mut out, citation);
            }
            HubEvent::ServerToolStart { id, name, input } => {
                if is_own_search(self.origin, name) {
                    self.start(&mut out);
                    self.search_call(&mut out, id, input);
                }
            }
            HubEvent::Finish { reason } => self.on_finish(&mut out, reason),
            HubEvent::Error { message, kind } => {
                self.fail(&mut out, message, kind.as_deref());
            }
        }
        out
    }

    fn finish(&mut self) -> Vec<u8> {
        if self.finished || !self.started {
            return Vec::new();
        }
        let reason = self.finish_reason.take().unwrap_or(HubFinish::Stop);
        let mut out = Vec::new();
        self.close_all(&mut out);
        let (status, incomplete_reason) = status_of(&reason);
        let kind = if status == "completed" {
            "response.completed"
        } else {
            "response.incomplete"
        };
        let output = self.take_output();
        let outcome = Outcome::Ended {
            status,
            incomplete_reason,
            usage: &self.usage,
        };
        let response = response_object(&self.head(), &outcome, output);
        self.emitter.ended(&mut out, kind, response);
        self.finished = true;
        out
    }
}
