//! Content block readers shared by the Anthropic response, request and stream decoders.

use serde_json::{Value, json};

use spanbay_base::error::AppError;
use spanbay_model::hub::{HubCitation, HubDocument, HubDocumentSource, HubImage, HubPart};

use super::OWN;
use crate::llm::adapters::{str_of, str_or_empty};

/// Decodes the blocks that may also appear inside a `tool_result`: text (`None` when empty),
/// image, document and search result (a text document). Any other type is unsupported.
pub(super) fn decode_simple_part(block: &Value) -> Result<Option<HubPart>, AppError> {
    match str_of(block, "type") {
        Some("text") => {
            Ok(str_of(block, "text")
                .filter(|t| !t.is_empty())
                .map(|text| HubPart::Text {
                    text: text.to_owned(),
                    signature: None,
                    origin: None,
                    citations: block
                        .get("citations")
                        .and_then(Value::as_array)
                        .map(|items| items.iter().filter_map(citation).collect())
                        .unwrap_or_default(),
                }))
        }
        Some("image") => decode_image(block).map(Some),
        Some("document") => decode_document(block).map(Some),
        Some("search_result") => Ok(Some(search_result(block))),
        other => Err(AppError::unsupported(format!(
            "anthropic: content block type `{}` is not supported",
            other.unwrap_or("missing")
        ))),
    }
}

fn decode_image(block: &Value) -> Result<HubPart, AppError> {
    let source = block.get("source").unwrap_or(&Value::Null);
    let image = match str_of(source, "type") {
        Some("base64") => HubImage::Base64 {
            media_type: str_of(source, "media_type")
                .unwrap_or("image/png")
                .to_owned(),
            data: str_or_empty(source, "data"),
        },
        Some("url") => HubImage::Url {
            url: str_or_empty(source, "url"),
        },
        // A Files API id names bytes only that Anthropic workspace holds.
        Some("file") => {
            return Err(AppError::unsupported(
                "anthropic: an image `file` source (Files API) is not supported",
            ));
        }
        other => {
            return Err(AppError::validation(format!(
                "unsupported image source `{}`",
                other.unwrap_or("missing")
            )));
        }
    };
    Ok(HubPart::Image {
        image,
        detail: None,
    })
}

fn decode_document(block: &Value) -> Result<HubPart, AppError> {
    let source = block.get("source").unwrap_or(&Value::Null);
    let (media_type, source) = match str_of(source, "type") {
        Some("base64") => (
            str_of(source, "media_type").unwrap_or("application/pdf"),
            HubDocumentSource::Base64 {
                data: str_or_empty(source, "data"),
            },
        ),
        Some("text") => (
            str_of(source, "media_type").unwrap_or("text/plain"),
            HubDocumentSource::Text {
                text: str_or_empty(source, "data"),
            },
        ),
        // Anthropic's URL documents are PDFs, and the source carries no media type.
        Some("url") => (
            "application/pdf",
            HubDocumentSource::Url {
                url: str_or_empty(source, "url"),
            },
        ),
        Some("content") => ("text/plain", content_source(source)?),
        other => {
            return Err(AppError::unsupported(format!(
                "anthropic: document source `{}` is not supported",
                other.unwrap_or("missing")
            )));
        }
    };
    Ok(HubPart::Document {
        document: HubDocument {
            media_type: media_type.to_owned(),
            name: str_of(block, "title")
                .filter(|title| !title.is_empty())
                .map(str::to_owned),
            source,
        },
    })
}

pub(super) fn server_tool_use(block: &Value) -> HubPart {
    HubPart::ServerToolUse {
        id: str_or_empty(block, "id"),
        name: str_or_empty(block, "name"),
        input: block.get("input").cloned().unwrap_or_else(|| json!({})),
        origin: Some(OWN),
    }
}

/// Whether a block type is a server tool result (`web_search_tool_result`,
/// `code_execution_tool_result`, `web_fetch_tool_result`...): every one is `<tool>_tool_result`.
pub(super) fn is_server_tool_result(kind: &str) -> bool {
    kind.ends_with("_tool_result")
}

/// A server tool result block of any tool; its name is the type without `_tool_result`, so the
/// encoder rebuilds the same type.
pub(super) fn server_tool_result(block: &Value) -> HubPart {
    let payload = block.get("content").cloned().unwrap_or_else(|| json!([]));
    let citations = search_hits(&payload);
    let name = str_of(block, "type")
        .and_then(|kind| kind.strip_suffix("_tool_result"))
        .unwrap_or_default()
        .to_owned();
    HubPart::ServerToolResult {
        call_id: str_or_empty(block, "tool_use_id"),
        name,
        payload,
        citations,
        origin: Some(OWN),
    }
}

/// A `search_result` block as a plain-text document titled like the result; its text blocks are
/// joined by blank lines.
fn search_result(block: &Value) -> HubPart {
    HubPart::Document {
        document: HubDocument {
            media_type: "text/plain".to_owned(),
            name: str_of(block, "title")
                .filter(|title| !title.is_empty())
                .map(str::to_owned),
            source: HubDocumentSource::Text {
                text: joined_text(block.get("content").and_then(Value::as_array)),
            },
        },
    }
}

/// A `content` document source (a string, or text blocks) as text; an image inside one has no
/// hub equivalent.
fn content_source(source: &Value) -> Result<HubDocumentSource, AppError> {
    let text = match source.get("content") {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Array(blocks)) => {
            if blocks.iter().any(|b| str_of(b, "type") != Some("text")) {
                return Err(AppError::unsupported(
                    "anthropic: a `content` document source with images is not supported",
                ));
            }
            joined_text(Some(blocks))
        }
        _ => String::new(),
    };
    Ok(HubDocumentSource::Text { text })
}

/// The `text` of the text blocks among `blocks`, joined by blank lines.
fn joined_text(blocks: Option<&Vec<Value>>) -> String {
    blocks
        .into_iter()
        .flatten()
        .filter_map(|block| str_of(block, "text"))
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// The sources of a server tool payload as citations: the `web_search_result` items of a search,
/// the page of a `web_fetch_result`.
pub(super) fn search_hits(payload: &Value) -> Vec<HubCitation> {
    let hit = |url: String, title: String| HubCitation {
        url,
        title,
        snippet: None,
        start_index: None,
        end_index: None,
    };
    if str_of(payload, "type") == Some("web_fetch_result") {
        let title = payload
            .pointer("/content/title")
            .and_then(Value::as_str)
            .unwrap_or_default();
        return vec![hit(str_or_empty(payload, "url"), title.to_owned())];
    }
    payload
        .as_array()
        .into_iter()
        .flatten()
        .filter(|item| str_of(item, "type") == Some("web_search_result"))
        .map(|item| hit(str_or_empty(item, "url"), str_or_empty(item, "title")))
        .collect()
}

/// A text citation; `None` for a location type the hub does not model.
pub(super) fn citation(value: &Value) -> Option<HubCitation> {
    let (url, title) = match str_of(value, "type")? {
        "web_search_result_location" => (str_of(value, "url"), str_of(value, "title")),
        "search_result_location" => (str_of(value, "source"), str_of(value, "title")),
        "char_location" | "page_location" | "content_block_location" => {
            (None, str_of(value, "document_title"))
        }
        _ => return None,
    };
    Some(HubCitation {
        url: url.unwrap_or_default().to_owned(),
        title: title.unwrap_or_default().to_owned(),
        snippet: str_of(value, "cited_text")
            .filter(|t| !t.is_empty())
            .map(str::to_owned),
        start_index: None,
        end_index: None,
    })
}
