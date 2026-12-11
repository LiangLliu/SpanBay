//! Gemini `groundingMetadata` and hub citations, both directions.
//!
//! Gemini reports a grounded answer as `groundingChunks` (the sources), `groundingSupports`
//! (text spans and the chunks backing them) and `webSearchQueries`; `citationMetadata` adds
//! recitation sources. The hub carries a citation per (span, source) pair and the queries as the
//! input of a web search call.
//!
//! Gemini measures spans in UTF-8 bytes, the hub in UTF-16 code units: every index is converted
//! against the text it points into, so a span over CJK text or emoji stays on the same characters.

use serde_json::{Map, Value, json};

use spanbay_model::hub::HubCitation;

use super::field;
use crate::llm::adapters::object;

/// The id of the synthetic web search call that carries Gemini's search queries.
pub(super) const GROUNDING_CALL_ID: &str = "grounding_1";

/// The citations and search queries of one candidate.
#[derive(Debug, Default)]
pub(super) struct Grounding {
    /// Each citation with the candidate part its span points into (`segment.partIndex`, 0 when
    /// left out); `None` for a recitation source, whose span covers the whole answer text.
    pub(super) citations: Vec<(Option<usize>, HubCitation)>,
    pub(super) queries: Vec<String>,
}

/// The UTF-16 offset of byte `byte` of `text`; a byte inside a character counts from its start
/// and a byte past the end is the end.
pub(super) fn utf16_at_byte(text: &str, byte: u32) -> u32 {
    let mut end = usize::try_from(byte).unwrap_or(usize::MAX).min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    crate::llm::adapters::utf16_len(&text[..end])
}

/// The byte offset of UTF-16 offset `unit` of `text`; the inverse of [`utf16_at_byte`].
pub(super) fn byte_at_utf16(text: &str, unit: u32) -> u32 {
    let mut units = 0_u32;
    for (at, c) in text.char_indices() {
        if units >= unit {
            return u32::try_from(at).unwrap_or(u32::MAX);
        }
        units = units.saturating_add(u32::try_from(c.len_utf16()).unwrap_or(2));
    }
    u32::try_from(text.len()).unwrap_or(u32::MAX)
}

/// The answer text of a stream, kept only as far as offsets need it: the leading ASCII run is a
/// count (its bytes and UTF-16 units agree), the text from the first other character on is kept.
/// An English answer therefore costs no copy.
#[derive(Debug, Default)]
pub(super) struct StreamText {
    ascii: u32,
    tail: String,
}

impl StreamText {
    /// Appends the next text delta.
    pub(super) fn push(&mut self, text: &str) {
        if self.tail.is_empty() {
            let run = text.bytes().take_while(u8::is_ascii).count();
            self.ascii = self
                .ascii
                .saturating_add(u32::try_from(run).unwrap_or(u32::MAX));
            self.tail.push_str(&text[run..]);
        } else {
            self.tail.push_str(text);
        }
    }

    /// The UTF-16 offset of byte `byte` of the text so far.
    pub(super) fn utf16_at_byte(&self, byte: u32) -> u32 {
        match byte.checked_sub(self.ascii) {
            None | Some(0) => byte,
            Some(rest) => self.ascii.saturating_add(utf16_at_byte(&self.tail, rest)),
        }
    }

    /// The byte offset of UTF-16 offset `unit` of the text so far.
    pub(super) fn byte_at_utf16(&self, unit: u32) -> u32 {
        match unit.checked_sub(self.ascii) {
            None | Some(0) => unit,
            Some(rest) => self.ascii.saturating_add(byte_at_utf16(&self.tail, rest)),
        }
    }
}

impl Grounding {
    /// The input of the web search call: `{"queries": [...]}`; `None` without queries.
    pub(super) fn search_input(&self) -> Option<Value> {
        (!self.queries.is_empty()).then(|| json!({"queries": self.queries}))
    }
}

/// A slice of `value[key]` when it is an array; empty otherwise.
fn array<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    field(value, key)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

/// The grounding of a candidate: `groundingMetadata` supports and queries, then the sources of
/// `citationMetadata`. `to_utf16` turns a byte offset into the given part (`None`: the whole
/// answer text) into the hub's UTF-16 offset.
pub(super) fn decode(candidate: &Value, to_utf16: impl Fn(Option<usize>, u32) -> u32) -> Grounding {
    let mut grounding = Grounding::default();
    if let Some(meta) = field(candidate, "groundingMetadata").filter(|m| m.is_object()) {
        grounding.queries = array(meta, "webSearchQueries")
            .iter()
            .filter_map(Value::as_str)
            .filter(|q| !q.is_empty())
            .map(str::to_owned)
            .collect();
        let chunks = array(meta, "groundingChunks");
        for support in array(meta, "groundingSupports") {
            support_citations(support, chunks, &to_utf16, &mut grounding.citations);
        }
    }
    if let Some(meta) = field(candidate, "citationMetadata") {
        let sources = array(meta, "citationSources");
        for source in sources {
            let Some(uri) = str_value(source, "uri") else {
                continue;
            };
            let (start_index, end_index) = span(Some(source), &|byte| to_utf16(None, byte));
            grounding.citations.push((
                None,
                HubCitation {
                    url: uri.to_owned(),
                    title: str_value(source, "title").unwrap_or_default().to_owned(),
                    snippet: None,
                    start_index,
                    end_index,
                },
            ));
        }
    }
    grounding
}

/// The non-empty string at `value[key]`.
fn str_value<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value
        .get(key)
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
}

/// The UTF-16 span of an object's `startIndex`/`endIndex` byte offsets.
///
/// A missing `startIndex` with an `endIndex` present means 0: proto3 JSON leaves out zero
/// values.
fn span(holder: Option<&Value>, to_utf16: &dyn Fn(u32) -> u32) -> (Option<u32>, Option<u32>) {
    let index = |key: &str| {
        holder
            .and_then(|s| field(s, key))
            .and_then(Value::as_u64)
            .map(|v| to_utf16(u32::try_from(v).unwrap_or(u32::MAX)))
    };
    let end_index = index("endIndex");
    (index("startIndex").or(end_index.map(|_| 0)), end_index)
}

/// One citation per web chunk a support points at; chunks without a URI are skipped.
fn support_citations(
    support: &Value,
    chunks: &[Value],
    to_utf16: &impl Fn(Option<usize>, u32) -> u32,
    out: &mut Vec<(Option<usize>, HubCitation)>,
) {
    let segment = support.get("segment");
    let part = segment
        .and_then(|s| field(s, "partIndex"))
        .and_then(Value::as_u64)
        .map_or(0, |v| usize::try_from(v).unwrap_or(usize::MAX));
    let (start_index, end_index) = span(segment, &|byte| to_utf16(Some(part), byte));
    let snippet = segment
        .and_then(|s| s.get("text"))
        .and_then(Value::as_str)
        .filter(|t| !t.is_empty())
        .map(str::to_owned);
    for position in array(support, "groundingChunkIndices")
        .iter()
        .filter_map(Value::as_u64)
    {
        let web = usize::try_from(position)
            .ok()
            .and_then(|pos| chunks.get(pos))
            .and_then(|chunk| chunk.get("web"));
        let Some(uri) = web
            .and_then(|w| w.get("uri"))
            .and_then(Value::as_str)
            .filter(|u| !u.is_empty())
        else {
            continue;
        };
        out.push((
            Some(part),
            HubCitation {
                url: uri.to_owned(),
                title: web
                    .and_then(|w| w.get("title"))
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                snippet: snippet.clone(),
                start_index,
                end_index,
            },
        ));
    }
}

/// The queries of a web search call's input: `queries` (an array) or a single `query`.
pub(super) fn search_queries(input: &Value) -> Vec<String> {
    match (input.get("queries"), input.get("query")) {
        (Some(Value::Array(queries)), _) => queries
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect(),
        (_, Some(Value::String(query))) => vec![query.clone()],
        _ => Vec::new(),
    }
}

/// A support under construction: the part it cites (`None` for a search result), the span and
/// the indices of the chunks backing it.
type Support<'a> = (Option<usize>, &'a HubCitation, Vec<usize>);

/// The `groundingMetadata` of citations and queries; `None` when both are empty.
///
/// Sources are deduplicated by (url, title) into chunks; citations with the same part and span
/// share one support. A citation without a span only adds its chunk. `to_bytes` turns a hub
/// UTF-16 offset into the cited part (`None`: the whole answer text) into Gemini's byte offset.
pub(super) fn encode<'a>(
    sources: impl IntoIterator<Item = (Option<usize>, &'a HubCitation)>,
    queries: &[String],
    to_bytes: impl Fn(Option<usize>, u32) -> u32,
) -> Option<Value> {
    let mut chunks: Vec<(&str, &str)> = Vec::new();
    let mut supports: Vec<Support<'_>> = Vec::new();
    for (part, citation) in sources {
        let chunk = (citation.url.as_str(), citation.title.as_str());
        let position = chunks
            .iter()
            .position(|known| *known == chunk)
            .unwrap_or_else(|| {
                chunks.push(chunk);
                chunks.len() - 1
            });
        if citation.start_index.is_none()
            && citation.end_index.is_none()
            && citation.snippet.is_none()
        {
            continue;
        }
        let same_span = |(known_part, known, _): &Support<'_>| {
            *known_part == part
                && known.start_index == citation.start_index
                && known.end_index == citation.end_index
                && known.snippet == citation.snippet
        };
        match supports.iter_mut().find(|support| same_span(support)) {
            Some((_, _, indices)) if !indices.contains(&position) => indices.push(position),
            Some(_) => {}
            None => supports.push((part, citation, vec![position])),
        }
    }
    let mut meta = Map::new();
    if !queries.is_empty() {
        meta.insert("webSearchQueries".into(), json!(queries));
    }
    if !chunks.is_empty() {
        let chunks: Vec<Value> = chunks
            .iter()
            .map(|(uri, title)| json!({"web": {"uri": uri, "title": title}}))
            .collect();
        meta.insert("groundingChunks".into(), Value::Array(chunks));
    }
    if !supports.is_empty() {
        meta.insert(
            "groundingSupports".into(),
            supports_json(supports, &to_bytes),
        );
    }
    (!meta.is_empty()).then_some(Value::Object(meta))
}

/// The `groundingSupports` array: each support's `segment` and its chunk indices.
fn supports_json(
    supports: Vec<Support<'_>>,
    to_bytes: &impl Fn(Option<usize>, u32) -> u32,
) -> Value {
    supports
        .into_iter()
        .map(|(part, citation, indices)| {
            let mut segment = Map::new();
            if let Some(part) = part {
                segment.insert("partIndex".into(), part.into());
            }
            if let Some(start) = citation.start_index {
                segment.insert("startIndex".into(), to_bytes(part, start).into());
            }
            if let Some(end) = citation.end_index {
                segment.insert("endIndex".into(), to_bytes(part, end).into());
            }
            if let Some(text) = &citation.snippet {
                segment.insert("text".into(), text.as_str().into());
            }
            object([
                ("segment", Value::Object(segment)),
                ("groundingChunkIndices", indices.into()),
            ])
        })
        .collect()
}
