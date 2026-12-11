//! The System One request body as the gateway reads and forwards it.
//!
//! Single responsibility: TypeSafe's SDKs send `POST /v1/systemone` compressed (`zstd`, or
//! `gzip`) from 1 KiB on, and as `multipart/form-data` (the JSON `request` part, then one part
//! per image) when the request has image assets. [`read`] undoes one compression layer within the
//! body limit and finds the JSON request; [`forwarded`] sets the target's model inside it and keeps
//! every other byte, image parts included; [`client_headers`] picks the client headers the upstream
//! needs as well: the multipart content type (it names the boundary) and the
//! `TypeSafe-Danger-Zone-*` switches. The upstream gets the body uncompressed: setting the model
//! inside a compressed body means decoding it anyway (docs/decisions.md D-390).

use std::io::Read;
use std::ops::Range;

use bytes::Bytes;
use hyper::header::{CONTENT_ENCODING, CONTENT_TYPE, HeaderMap};

use crate::llm::adapters::decision::DANGER_ZONE_PREFIX;
use crate::llm::wire::{Protocol, rewrite_model};

use super::chat::Inbound;
use super::multipart;
use super::passthrough::with_model;

/// The largest zstd window TypeSafe accepts: 2^23 bytes (8 MiB).
const ZSTD_WINDOW_LOG_MAX: u32 = 23;

/// Why a System One body could not be read.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum BodyError {
    /// More than one compression layer, or a coding the gateway does not decode (415).
    Unsupported(String),
    /// A compressed body that does not decode, or a malformed multipart body (400).
    Malformed(String),
    /// The decoded body is over the body limit (413).
    TooLarge,
}

impl BodyError {
    /// The HTTP status TypeSafe answers the same fault with.
    pub(super) const fn status(&self) -> u16 {
        match self {
            Self::Unsupported(_) => 415,
            Self::Malformed(_) => 400,
            Self::TooLarge => 413,
        }
    }

    /// The client-facing text.
    pub(super) fn message(&self) -> &str {
        match self {
            Self::Unsupported(text) | Self::Malformed(text) => text,
            Self::TooLarge => "the decompressed request body is over the size limit",
        }
    }
}

/// The body with its `Content-Encoding` undone (at most `limit` decoded bytes), and the byte range
/// of the JSON request inside it.
///
/// # Errors
/// [`BodyError`] for an unsupported or stacked coding, a body that does not decode, a decoded body
/// over `limit`, or a multipart body without a leading `request` part.
pub(super) fn read(
    headers: &HeaderMap,
    raw: Bytes,
    limit: usize,
) -> Result<(Bytes, Range<usize>), BodyError> {
    let body = decoded(headers, raw, limit)?;
    let content_type = headers
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok());
    let span = request_span(&body, content_type)?;
    Ok((body, span))
}

/// `raw` with its single `Content-Encoding` layer (`gzip`, `x-gzip`, `zstd`; `identity` is none)
/// undone.
fn decoded(headers: &HeaderMap, raw: Bytes, limit: usize) -> Result<Bytes, BodyError> {
    let unsupported = |text: &str| BodyError::Unsupported(text.to_owned());
    let mut codings = Vec::new();
    for value in headers.get_all(CONTENT_ENCODING) {
        let value = value
            .to_str()
            .map_err(|_| unsupported("the Content-Encoding header is not ASCII"))?;
        codings.extend(
            value
                .split(',')
                .map(str::trim)
                .filter(|coding| !coding.is_empty() && !coding.eq_ignore_ascii_case("identity")),
        );
    }
    let coding = match codings.as_slice() {
        [] => return Ok(raw),
        [coding] => *coding,
        _ => return Err(unsupported("more than one Content-Encoding layer")),
    };
    // One byte over the limit is enough to know the body is too large.
    let cap = u64::try_from(limit).unwrap_or(u64::MAX).saturating_add(1);
    let mut out = Vec::new();
    let result = if coding.eq_ignore_ascii_case("gzip") || coding.eq_ignore_ascii_case("x-gzip") {
        flate2::bufread::MultiGzDecoder::new(&raw[..])
            .take(cap)
            .read_to_end(&mut out)
    } else if coding.eq_ignore_ascii_case("zstd") {
        zstd::stream::read::Decoder::with_buffer(&raw[..]).and_then(|mut decoder| {
            decoder.window_log_max(ZSTD_WINDOW_LOG_MAX)?;
            decoder.take(cap).read_to_end(&mut out)
        })
    } else {
        return Err(BodyError::Unsupported(format!(
            "unsupported Content-Encoding `{coding}`"
        )));
    };
    match result {
        Ok(_) if out.len() > limit => Err(BodyError::TooLarge),
        Ok(_) => Ok(Bytes::from(out)),
        Err(error) => Err(BodyError::Malformed(format!(
            "the {coding} request body does not decode: {error}"
        ))),
    }
}

/// The byte range of the JSON request: the whole body unless it is `multipart/form-data`, then
/// the content of the leading part, which must be named `request` (the image parts follow it).
fn request_span(body: &[u8], content_type: Option<&str>) -> Result<Range<usize>, BodyError> {
    let Some(boundary) = content_type.and_then(multipart::boundary) else {
        return Ok(0..body.len());
    };
    let invalid = |what: &str| BodyError::Malformed(format!("multipart System One body: {what}"));
    let boundary = boundary.map_err(|()| invalid("the content type has no boundary"))?;
    match multipart::parts(body, boundary).next() {
        Some(part) if part.name == Some("request") => Ok(part.content),
        Some(_) => Err(invalid("the first part is not named `request`")),
        None => Err(invalid("no complete part")),
    }
}

/// The client's body with `model` set to the target's inside the JSON request, every other byte
/// (the multipart framing and the image parts) as received.
pub(super) fn forwarded(inbound: &Inbound, model: &str) -> Bytes {
    let body = &inbound.bytes;
    // The handler already refused a body whose request part cannot be found.
    let span = request_span(body, inbound.header("content-type")).unwrap_or(0..body.len());
    let request = with_model(&body[span.clone()], model).unwrap_or_else(|| {
        let mut json = inbound.json.clone();
        rewrite_model(Protocol::DecisionSystemone, &mut json, model);
        serde_json::to_vec(&json).unwrap_or_default()
    });
    if span == (0..body.len()) {
        return Bytes::from(request);
    }
    Bytes::from([&body[..span.start], &request, &body[span.end..]].concat())
}

/// The client headers a System One upstream needs too: a multipart `Content-Type` and the
/// `TypeSafe-Danger-Zone-*` switches (names arrive lower-case from hyper).
pub(super) fn client_headers(inbound: &Inbound) -> Vec<(String, String)> {
    inbound
        .headers
        .iter()
        .filter(|(name, value)| {
            name.starts_with(DANGER_ZONE_PREFIX)
                || (name == "content-type"
                    && value
                        .trim_start()
                        .get(..10)
                        .is_some_and(|essence| essence.eq_ignore_ascii_case("multipart/")))
        })
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use hyper::header::HeaderValue;

    use super::*;

    const LIMIT: usize = 64 * 1024;

    fn headers(pairs: &[(&'static str, &'static str)]) -> HeaderMap {
        let mut map = HeaderMap::new();
        for (name, value) in pairs {
            map.append(*name, HeaderValue::from_static(value));
        }
        map
    }

    fn gzip(data: &[u8]) -> Vec<u8> {
        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        encoder.write_all(data).unwrap();
        encoder.finish().unwrap()
    }

    #[test]
    fn one_compression_layer_is_undone() {
        let json = br#"{"model":"jev-latest","state":"s","questions":{"q":{"type":"noul"}}}"#;
        let zstd = zstd::stream::encode_all(&json[..], 3).unwrap();
        for (coding, body) in [
            ("zstd", zstd),
            ("gzip", gzip(json)),
            ("x-gzip", gzip(json)),
            ("identity", json.to_vec()),
        ] {
            let map = headers(&[("content-encoding", coding)]);
            let (body, span) = read(&map, Bytes::from(body), LIMIT).unwrap();
            assert_eq!(&body[span], json, "{coding}");
        }
    }

    #[test]
    fn unsupported_stacked_broken_and_oversized_bodies_are_refused() {
        let big = gzip(&vec![b' '; LIMIT + 1]);
        let cases = [
            (headers(&[("content-encoding", "br")]), b"x".to_vec(), 415),
            (
                headers(&[("content-encoding", "gzip, zstd")]),
                b"x".to_vec(),
                415,
            ),
            (
                headers(&[("content-encoding", "gzip"), ("content-encoding", "zstd")]),
                b"x".to_vec(),
                415,
            ),
            (
                headers(&[("content-encoding", "zstd")]),
                b"not zstd".to_vec(),
                400,
            ),
            (headers(&[("content-encoding", "gzip")]), big, 413),
            (
                headers(&[("content-type", "multipart/form-data; boundary=x")]),
                b"{}".to_vec(),
                400,
            ),
            (
                headers(&[("content-type", "multipart/form-data")]),
                b"{}".to_vec(),
                400,
            ),
            (
                headers(&[("content-type", "multipart/form-data; boundary=x")]),
                b"--x\r\nContent-Disposition: form-data; name=\"image\"\r\n\r\n.\r\n--x--".to_vec(),
                400,
            ),
        ];
        for (map, body, status) in cases {
            let error = read(&map, Bytes::from(body), LIMIT).unwrap_err();
            assert_eq!(error.status(), status, "{error:?}");
        }
    }

    #[test]
    fn a_zstd_window_over_8_mib_is_refused() {
        let data = vec![7_u8; 1024];
        let mut encoder = zstd::stream::write::Encoder::new(Vec::new(), 3).unwrap();
        encoder.window_log(24).unwrap();
        encoder.include_contentsize(false).unwrap();
        encoder.write_all(&data).unwrap();
        let body = encoder.finish().unwrap();
        let map = headers(&[("content-encoding", "zstd")]);
        assert_eq!(
            read(&map, Bytes::from(body), LIMIT).unwrap_err().status(),
            400
        );
    }
}
