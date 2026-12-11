//! The few `multipart/form-data` facts the gateway reads of a body it forwards as it is: the
//! boundary of the content type and, per part, its form `name` and the byte range of its content.
//!
//! Single responsibility: a bounded `memchr` scan (RFC 7578 / RFC 2046 §5.1.1) with no copy of
//! the body; the callers (OpenAI image and audio uploads, System One image requests) change one
//! part's bytes and keep every other byte.

use std::ops::Range;

/// The boundary of a `multipart/form-data` content type: `None` for any other type, `Err` when
/// the boundary is missing or empty.
pub(super) fn boundary(content_type: &str) -> Option<Result<&str, ()>> {
    let (essence, params) = content_type.split_once(';').unwrap_or((content_type, ""));
    essence
        .trim()
        .eq_ignore_ascii_case("multipart/form-data")
        .then(|| {
            parameter(params, "boundary")
                .filter(|boundary| !boundary.is_empty())
                .ok_or(())
        })
}

/// The value of the `;`-separated parameter `wanted` (case-insensitive name, quotes removed).
fn parameter<'a>(params: &'a str, wanted: &str) -> Option<&'a str> {
    params.split(';').find_map(|param| {
        let (name, value) = param.split_once('=')?;
        name.trim()
            .eq_ignore_ascii_case(wanted)
            .then(|| value.trim().trim_matches('"'))
    })
}

/// One part of a multipart body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Part<'a> {
    /// The `name` of its `Content-Disposition: form-data` header, if it has one.
    pub(super) name: Option<&'a str>,
    /// Where its content sits in the body.
    pub(super) content: Range<usize>,
}

/// The parts of `body` in order. The first delimiter opens the body or follows a CRLF-terminated
/// preamble; iteration ends at the closing delimiter or at the first malformed part.
pub(super) fn parts<'a>(body: &'a [u8], boundary: &str) -> Parts<'a> {
    let delimiter = [b"--".as_slice(), boundary.as_bytes()].concat();
    let at = if body.starts_with(&delimiter) {
        Some(delimiter.len())
    } else {
        let opening = [b"\r\n".as_slice(), &delimiter].concat();
        memchr::memmem::find(body, &opening).map(|found| found + opening.len())
    };
    Parts {
        body,
        delimiter,
        at,
    }
}

/// The iterator of [`parts`].
pub(super) struct Parts<'a> {
    body: &'a [u8],
    delimiter: Vec<u8>,
    /// Just past the delimiter that opens the next part; `None` once done.
    at: Option<usize>,
}

impl<'a> Iterator for Parts<'a> {
    type Item = Part<'a>;

    fn next(&mut self) -> Option<Part<'a>> {
        let at = self.at.take()?;
        let body = self.body;
        // `--` after a delimiter closes the body; a part opens with CRLF.
        if !body.get(at..)?.starts_with(b"\r\n") {
            return None;
        }
        let head_start = at + 2;
        let head_len = memchr::memmem::find(body.get(head_start..)?, b"\r\n\r\n")?;
        let head = &body[head_start..head_start + head_len];
        let start = head_start + head_len + 4;
        let closing = [b"\r\n".as_slice(), &self.delimiter].concat();
        let len = memchr::memmem::find(body.get(start..)?, &closing)?;
        self.at = Some(start + len + closing.len());
        Some(Part {
            name: form_name(head),
            content: start..start + len,
        })
    }
}

/// The `name` of a part's `Content-Disposition` header.
fn form_name(head: &[u8]) -> Option<&str> {
    std::str::from_utf8(head)
        .ok()?
        .split("\r\n")
        .find_map(|line| {
            let (header, value) = line.split_once(':')?;
            header
                .trim()
                .eq_ignore_ascii_case("content-disposition")
                .then(|| parameter(value, "name"))
                .flatten()
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parts_are_found_after_a_preamble_with_any_boundary_quoting() {
        let body = b"preamble\r\n--b0\r\nContent-Disposition: form-data; name=\"request\"\r\n\
                     Content-Type: application/json\r\n\r\n{\"a\":1}\r\n--b0\r\n\
                     content-disposition: form-data; name=\"img\"; filename=\"x.png\"\r\n\r\n\
                     \x89PNG\r\n--b0--\r\n";
        let found: Vec<Part<'_>> = parts(body, "b0").collect();
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].name, Some("request"));
        assert_eq!(&body[found[0].content.clone()], b"{\"a\":1}");
        assert_eq!(found[1].name, Some("img"));
        assert_eq!(&body[found[1].content.clone()], b"\x89PNG");
        assert_eq!(
            boundary("Multipart/Form-Data; boundary=\"b0\""),
            Some(Ok("b0"))
        );
        assert_eq!(boundary("multipart/form-data"), Some(Err(())));
        assert_eq!(boundary("application/json"), None);
    }

    #[test]
    fn a_truncated_part_ends_the_scan() {
        let body = b"--b0\r\nContent-Disposition: form-data; name=\"a\"\r\n\r\nno closing";
        assert_eq!(parts(body, "b0").count(), 0);
        assert_eq!(parts(b"no delimiter at all", "b0").count(), 0);
    }
}
