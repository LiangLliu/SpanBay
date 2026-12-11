use super::*;

fn tool_result(text: &str) -> HubPart {
    HubPart::ToolResult {
        call_id: "c1".to_owned(),
        name: None,
        content: vec![HubPart::text(text)],
        is_error: false,
    }
}

#[test]
fn a_text_within_the_cap_is_kept_whole() {
    assert_eq!(head_and_tail("abcdef", 6), "abcdef");
    assert_eq!(head_and_tail("", 0), "");
}

#[test]
fn head_and_tail_cut_on_character_boundaries() {
    assert_eq!(head_and_tail("abcdefgh", 4), "ab\n…\ngh");
    // `é` is 2 bytes: the head cut at byte 3 moves down to 2 and the tail cut at byte 7
    // (10 - 3) moves up to 8.
    assert_eq!(head_and_tail("ééééé", 6), "é\n…\né");
    // `中` is 3 bytes: the head cut at byte 4 moves down to 3 and the tail cut at byte 8
    // (12 - 4) moves up to 9.
    assert_eq!(head_and_tail("中中中中", 8), "中\n…\n中");
}

#[test]
fn the_running_placeholder_is_not_indexed() {
    let parts = [
        HubPart::text("question"),
        tool_result(PENDING_RESULT_TEXT),
        tool_result("output"),
    ];
    assert_eq!(search_text(&parts), "question\noutput");
}

#[test]
fn search_text_is_cut_on_a_character_boundary_at_the_limit() {
    let text = format!("{}é", "a".repeat(SEARCH_TEXT_LIMIT - 1));
    let indexed = search_text(&[HubPart::text(text)]);
    assert_eq!(indexed.len(), SEARCH_TEXT_LIMIT - 1);
    assert!(indexed.bytes().all(|byte| byte == b'a'));
}

#[test]
fn attachment_ids_are_the_top_level_references_in_order() {
    let image = |id: &str| HubPart::Image {
        image: HubImage::AttachmentRef {
            attachment_id: id.to_owned(),
            media_type: "image/png".to_owned(),
        },
        detail: None,
    };
    let document = |id: &str| HubPart::Document {
        document: HubDocument {
            media_type: "application/pdf".to_owned(),
            name: None,
            source: HubDocumentSource::AttachmentRef {
                attachment_id: id.to_owned(),
            },
        },
    };
    let nested = HubPart::ToolResult {
        call_id: "c1".to_owned(),
        name: None,
        content: vec![image("inner")],
        is_error: false,
    };
    let parts = [document("d1"), HubPart::text("look"), nested, image("i1")];
    assert_eq!(attachment_ids(&parts), ["d1", "i1"]);
}
