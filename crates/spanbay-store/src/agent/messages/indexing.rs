//! What a message row puts into the search index (`agent_messages.search_text`) and which
//! attachments its parts link.

use spanbay_model::agent::{AgentMessage, AgentRole};
use spanbay_model::hub::{HubDocument, HubDocumentSource, HubImage, HubPart};

/// Longest searchable text kept per message, in bytes.
const SEARCH_TEXT_LIMIT: usize = 1024 * 1024;

/// Most bytes of one tool result that reach the search index: its head and its tail.
const TOOL_RESULT_SEARCH_BYTES: usize = 4096;

/// Text of the placeholder result stored with a tool turn until its tool finishes; it is what
/// the model sees if the application dies first.
pub(super) const PENDING_RESULT_TEXT: &str = "[interrupted before tool finished]";

/// The first and last half of `cap` bytes of `text` when it is longer than `cap`, joined by an
/// ellipsis line, each cut on a character boundary.
fn head_and_tail(text: &str, cap: usize) -> String {
    if text.len() <= cap {
        return text.to_owned();
    }
    let head = text.floor_char_boundary(cap / 2);
    let tail = text.ceil_char_boundary(text.len() - cap / 2);
    format!("{}\n…\n{}", &text[..head], &text[tail..])
}

/// The searchable text of a message: its text parts in full and each tool result capped at
/// [`TOOL_RESULT_SEARCH_BYTES`] (head and tail), the whole cut on a character boundary. The
/// placeholder of a tool turn still running is not text anyone wrote, and output spilled to disk
/// never gets here.
pub(super) fn search_text(parts: &[HubPart]) -> String {
    let mut text = String::new();
    let mut push = |piece: &str| {
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str(piece);
    };
    for part in parts {
        match part {
            HubPart::Text { text: piece, .. } => push(piece),
            HubPart::ToolResult { content, .. } => {
                for piece in content {
                    if let HubPart::Text { text: piece, .. } = piece
                        && piece != PENDING_RESULT_TEXT
                    {
                        push(&head_and_tail(piece, TOOL_RESULT_SEARCH_BYTES));
                    }
                }
            }
            _ => {}
        }
    }
    text.truncate(text.floor_char_boundary(SEARCH_TEXT_LIMIT));
    text
}

/// The `search_text` a stored row of `message` gets. A summary is not conversation and an
/// unfinished stream is not final text: neither may be found by a search or become the
/// session's preview.
pub(super) fn indexed_text(message: &AgentMessage) -> String {
    if message.role == AgentRole::Summary || message.partial {
        String::new()
    } else {
        search_text(&message.parts)
    }
}

/// The attachment ids a message's top-level parts reference, in order.
pub(super) fn attachment_ids(parts: &[HubPart]) -> Vec<&str> {
    parts
        .iter()
        .filter_map(|part| match part {
            HubPart::Image {
                image: HubImage::AttachmentRef { attachment_id, .. },
                ..
            }
            | HubPart::Document {
                document:
                    HubDocument {
                        source: HubDocumentSource::AttachmentRef { attachment_id },
                        ..
                    },
            } => Some(attachment_id.as_str()),
            _ => None,
        })
        .collect()
}

#[cfg(test)]
mod tests;
