use spanbay_model::{HttpMethod, RawLanguage, Request, RequestBody};

use super::{SnippetLanguage, request_code_snippet};

#[test]
fn raw_text_body_uses_raw_language_content_type() {
    for (language, expected_ct) in [
        (Some(RawLanguage::Xml), "application/xml"),
        (Some(RawLanguage::Html), "text/html; charset=utf-8"),
        (Some(RawLanguage::Javascript), "application/javascript"),
        (Some(RawLanguage::Text), "text/plain; charset=utf-8"),
        (None, "text/plain; charset=utf-8"),
    ] {
        let mut req =
            Request::new("r", "ws", "Raw", "https://api.example.com/raw").expect("request");
        req.method = HttpMethod::Post;
        req.body = RequestBody::RawText {
            content: "<hello/>".to_owned(),
            language,
        };
        let curl = request_code_snippet(&req, SnippetLanguage::Curl).expect("snippet renders");
        assert!(
            curl.contains(&format!("Content-Type: {expected_ct}")),
            "{language:?}: {curl}"
        );
    }
}
