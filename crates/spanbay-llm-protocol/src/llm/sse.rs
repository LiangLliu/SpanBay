//! Server-sent events: an incremental parser for upstream streams and a frame writer for ours.
//!
//! Single responsibility: turn raw response bytes into [`SseEvent`]s and back. The parser is
//! hand-written and tolerant: it accepts `\n`, `\r\n` and `\r` line ends, ignores comment lines,
//! joins multi-line `data:` fields with `\n`, strips one leading space after the colon, skips a
//! leading UTF-8 BOM and keeps a multi-byte character that a network chunk split.
//!
//! It is hand-written because it needs hard per-line and per-event limits (8 MiB each) reported
//! in-band as an [`OVERFLOW_EVENT`], which no SSE crate offers (and none is in `Cargo.lock`).

use serde_json::Value;

/// One dispatched server-sent event.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SseEvent {
    /// The `event:` field, when the frame had one.
    pub event: Option<String>,
    /// The `data:` lines joined with `\n`.
    pub data: String,
    /// The `id:` field, when present.
    pub id: Option<String>,
}

/// The longest single line the parser buffers.
const MAX_LINE_BYTES: usize = 8 * 1024 * 1024;
/// The most `data:` bytes one event may accumulate.
const MAX_DATA_BYTES: usize = 8 * 1024 * 1024;
/// A line buffer that grew beyond this is freed after its line instead of kept for the next one,
/// so one huge line does not pin its memory for the rest of the stream.
const LINE_REUSE_LIMIT: usize = 64 * 1024;

/// The `event` name of the synthetic event emitted when a limit is exceeded; its `data` is the
/// reason. Stream decoders turn it into a decode error.
pub const OVERFLOW_EVENT: &str = "spanbay-overflow";

/// Incremental parser: feed network chunks, get complete events.
#[derive(Debug, Default)]
pub struct SseParser {
    /// Bytes of the line being read (no terminator yet); never longer than `MAX_LINE_BYTES`.
    line: Vec<u8>,
    /// A `\r` just ended a line, so a directly following `\n` belongs to it.
    after_cr: bool,
    /// The BOM check has been done.
    started: bool,
    /// A limit was exceeded; all further input is ignored.
    overflowed: bool,
    /// Bytes buffered in `data` (each line counts its joining `\n`).
    data_len: usize,
    event: Option<String>,
    /// The `data:` lines so far, joined with `\n`.
    data: String,
    /// At least one `data:` line arrived (it may have been empty).
    has_data: bool,
    id: Option<String>,
}

impl SseParser {
    /// A parser with no buffered input.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Consumes `chunk` and returns every event it completed.
    ///
    /// A line or event larger than the limits yields one [`OVERFLOW_EVENT`] and the parser then
    /// ignores the rest of the stream.
    pub fn feed(&mut self, chunk: &[u8]) -> Vec<SseEvent> {
        let mut events = Vec::new();
        self.feed_frames(chunk, |_, event| {
            if let Some(event) = event {
                events.push(event);
            }
        });
        events
    }

    /// Visits complete frames with their end offset in `chunk`. Comment-only frames have no
    /// event; overflow reports its synthetic event and stops parsing.
    pub fn feed_frames(&mut self, chunk: &[u8], mut frame: impl FnMut(usize, Option<SseEvent>)) {
        let mut remaining = chunk;
        if !self.started {
            self.skip_bom(&mut remaining);
        }
        while !remaining.is_empty() && !self.overflowed {
            if self.after_cr {
                self.after_cr = false;
                if let Some(rest) = remaining.strip_prefix(b"\n") {
                    remaining = rest;
                    if remaining.is_empty() {
                        break;
                    }
                }
            }
            let room = MAX_LINE_BYTES - self.line.len();
            match memchr::memchr2(b'\n', b'\r', remaining) {
                Some(pos) => {
                    if pos > room {
                        frame(
                            chunk.len(),
                            Some(self.overflow("an SSE line exceeds the 8 MiB limit")),
                        );
                        break;
                    }
                    let blank = pos == 0 && self.line.is_empty();
                    // Keep-alives can be released only when no event fields precede them.
                    let standalone_comment = self.line.first().or(remaining.first()) == Some(&b':')
                        && !self.has_data
                        && self.event.is_none()
                        && self.id.is_none();
                    // Whole lines are read in place; only a line split across chunks is copied.
                    let event = if self.line.is_empty() {
                        let line = &remaining[..pos];
                        remaining = self.consume_terminator(remaining, pos);
                        self.read_line(line)
                    } else {
                        self.line.extend_from_slice(&remaining[..pos]);
                        remaining = self.consume_terminator(remaining, pos);
                        self.end_line()
                    };
                    if blank || standalone_comment || event.is_some() {
                        frame(chunk.len() - remaining.len(), event);
                    }
                }
                None => {
                    if remaining.len() > room {
                        frame(
                            chunk.len(),
                            Some(self.overflow("an SSE line exceeds the 8 MiB limit")),
                        );
                    } else {
                        self.line.extend_from_slice(remaining);
                    }
                    break;
                }
            }
        }
    }

    /// Ends the stream: a final unterminated line and a pending event are dispatched.
    pub fn finish(&mut self) -> Vec<SseEvent> {
        let mut events = Vec::new();
        if self.overflowed {
            return events;
        }
        if !self.line.is_empty()
            && let Some(event) = self.end_line()
        {
            events.push(event);
        }
        if !self.overflowed
            && let Some(event) = self.dispatch()
        {
            events.push(event);
        }
        events
    }

    /// Skips a leading UTF-8 BOM, which may arrive split across chunks; its bytes are held in
    /// `line` until the check is done. A partial BOM followed by other bytes stays in the line.
    fn skip_bom(&mut self, remaining: &mut &[u8]) {
        const BOM: &[u8] = b"\xEF\xBB\xBF";
        while let Some((&byte, rest)) = remaining.split_first() {
            if byte != BOM[self.line.len()] {
                self.started = true;
                return;
            }
            self.line.push(byte);
            *remaining = rest;
            if self.line.len() == BOM.len() {
                self.line.clear();
                self.started = true;
                return;
            }
        }
    }

    /// Returns the input after the line terminator at `pos` (`\n`, `\r\n` or `\r`). A `\r` not
    /// followed by `\n` in this chunk sets `after_cr`, so a `\n` opening the next one is skipped.
    fn consume_terminator<'a>(&mut self, remaining: &'a [u8], pos: usize) -> &'a [u8] {
        if remaining[pos] == b'\r' {
            if remaining.get(pos + 1) == Some(&b'\n') {
                return &remaining[pos + 2..];
            }
            self.after_cr = true;
        }
        &remaining[pos + 1..]
    }

    /// Handles the buffered line, retaining only small reusable allocations.
    fn end_line(&mut self) -> Option<SseEvent> {
        let mut line = std::mem::take(&mut self.line);
        let event = self.read_line(&line);
        if !self.overflowed && line.capacity() <= LINE_REUSE_LIMIT {
            line.clear();
            self.line = line;
        }
        event
    }

    fn read_line(&mut self, line: &[u8]) -> Option<SseEvent> {
        if line.is_empty() {
            return self.dispatch();
        }
        if line.first() == Some(&b':') {
            return None;
        }
        let text = String::from_utf8_lossy(line);
        let (field, value) = match text.split_once(':') {
            Some((field, value)) => (field, value.strip_prefix(' ').unwrap_or(value)),
            None => (text.as_ref(), ""),
        };
        match field {
            "event" => self.event = Some(value.to_owned()),
            "data" => {
                self.data_len += value.len() + 1;
                if self.data_len > MAX_DATA_BYTES {
                    return Some(self.overflow("an SSE event's data exceeds the 8 MiB limit"));
                }
                if self.has_data {
                    self.data.push('\n');
                }
                self.data.push_str(value);
                self.has_data = true;
            }
            "id" => self.id = Some(value.to_owned()),
            _ => {}
        }
        None
    }

    /// Dispatches at a blank line. An event-only frame is dispatched with empty data; a frame
    /// with neither data nor event only forgets its id.
    fn dispatch(&mut self) -> Option<SseEvent> {
        self.data_len = 0;
        if !self.has_data && self.event.is_none() {
            self.id = None;
            return None;
        }
        let event = SseEvent {
            event: self.event.take(),
            data: std::mem::take(&mut self.data),
            id: self.id.take(),
        };
        self.has_data = false;
        Some(event)
    }

    /// Drops buffered input, stops parsing, and reports the overflow in band.
    fn overflow(&mut self, reason: &str) -> SseEvent {
        self.line = Vec::new();
        self.data = String::new();
        self.has_data = false;
        self.event = None;
        self.id = None;
        self.data_len = 0;
        self.overflowed = true;
        SseEvent {
            event: Some(OVERFLOW_EVENT.to_owned()),
            data: reason.to_owned(),
            id: None,
        }
    }
}

/// Renders one outgoing frame: an optional `event:` line, the `data:` line(s) and a blank line.
///
/// `data` is split on `\n` only, so it must not contain `\r`; callers pass compact JSON or
/// `[DONE]`. `event` must not contain a line break.
#[must_use]
pub fn frame(event: Option<&str>, data: &str) -> Vec<u8> {
    let mut out = String::with_capacity(data.len() + 32);
    if let Some(event) = event {
        out.push_str("event: ");
        out.push_str(event);
        out.push('\n');
    }
    for line in data.split('\n') {
        out.push_str("data: ");
        out.push_str(line);
        out.push('\n');
    }
    out.push('\n');
    out.into_bytes()
}

/// Appends one outgoing frame whose data is `data` as compact JSON, without building the JSON
/// text first.
///
/// The bytes equal `frame(event, &data.to_string())`: compact serde_json output escapes control
/// characters, so it holds no raw `\n` or `\r` and is a single `data:` line. `event` must not
/// contain a line break.
pub(crate) fn write_json_frame(out: &mut Vec<u8>, event: Option<&str>, data: &Value) {
    let start = out.len();
    if let Some(event) = event {
        out.extend_from_slice(b"event: ");
        out.extend_from_slice(event.as_bytes());
        out.push(b'\n');
    }
    out.extend_from_slice(b"data: ");
    if serde_json::to_writer(&mut *out, data).is_err() {
        // Not reachable: serializing a `Value` into a `Vec` cannot fail. Drop the partial frame.
        out.truncate(start);
        return;
    }
    out.extend_from_slice(b"\n\n");
}

/// [`write_json_frame`] into a new buffer.
#[must_use]
pub(crate) fn frame_json(event: Option<&str>, data: &Value) -> Vec<u8> {
    let mut out = Vec::new();
    write_json_frame(&mut out, event, data);
    out
}

#[cfg(test)]
mod tests;
