//! Keeping secret values out of what the model controls.
//!
//! Recognise a resolved secret value in text the model wrote (a `fetch_url`
//! URL, a `web_search` query) and widen the redaction needles for model-bound results to the
//! forms a value takes on the wire. A value of [`MIN_SECRET_CHARS`] or more is found raw,
//! URL-encoded (form and percent style, either hex case), JSON-escaped and base64 (standard and
//! URL-safe, at any of the three byte alignments, so a value inside a longer base64 text is found
//! too). The tools call [`refusal_if_secret`] before any network use, in every permission mode;
//! `app::agent_service::run` passes the needles through [`expand_needles`] before redaction.

use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD_NO_PAD, URL_SAFE_NO_PAD};

/// What the tool returns when its input carries a secret value.
pub const SECRET_REFUSAL: &str = "Blocked: the input contains a secret value.";

/// Shortest value treated as a secret: a shorter one would match ordinary text.
pub const MIN_SECRET_CHARS: usize = 4;

/// `%xx` escapes of `text` with their hex digits in upper case, so `%2f` and `%2F` compare equal.
fn upper_percent(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut index = 0;
    while index < bytes.len() {
        let escape = bytes[index] == b'%'
            && bytes.get(index + 1).is_some_and(u8::is_ascii_hexdigit)
            && bytes.get(index + 2).is_some_and(u8::is_ascii_hexdigit);
        if escape {
            out.push('%');
            out.push(char::from(bytes[index + 1].to_ascii_uppercase()));
            out.push(char::from(bytes[index + 2].to_ascii_uppercase()));
            index += 3;
        } else {
            // `index` sits on a char boundary: escapes are ASCII and skipped whole.
            let ch = text[index..].chars().next().unwrap_or('\u{fffd}');
            out.push(ch);
            index += ch.len_utf8();
        }
    }
    out
}

/// The base64 text a value contributes to any longer base64 text it is embedded in: the encoding
/// at byte alignment `shift` (0 to 2), without the characters that also depend on the bytes next
/// to the value. Empty when the value is too short to leave a stable middle.
fn base64_core(value: &[u8], shift: usize, encode: impl Fn(&[u8]) -> String) -> String {
    let mut padded = vec![0_u8; shift];
    padded.extend_from_slice(value);
    let full = encode(&padded);
    // Characters holding bits of the `shift` bytes in front are skipped; so is the last, partly
    // filled one (it also carries bits of whatever follows).
    let skip = (shift * 8).div_ceil(6);
    let end = padded.len() * 8 / 6;
    full.get(skip..end).unwrap_or_default().to_owned()
}

/// Every form `secret` may take: raw, URL-encoded (form and percent), JSON-escaped, base64.
#[must_use]
pub fn variants(secret: &str) -> Vec<String> {
    if secret.chars().count() < MIN_SECRET_CHARS {
        return Vec::new();
    }
    let form: String = url::form_urlencoded::byte_serialize(secret.as_bytes()).collect();
    let percent = form.replace('+', "%20");
    let json = serde_json::to_string(secret)
        .map(|json| json.trim_matches('"').to_owned())
        .unwrap_or_default();
    let mut forms = vec![secret.to_owned(), form, percent, json];
    for shift in 0..3 {
        forms.push(base64_core(secret.as_bytes(), shift, |bytes| {
            STANDARD_NO_PAD.encode(bytes)
        }));
        forms.push(base64_core(secret.as_bytes(), shift, |bytes| {
            URL_SAFE_NO_PAD.encode(bytes)
        }));
    }
    forms.retain(|form| form.chars().count() >= MIN_SECRET_CHARS);
    forms.sort();
    forms.dedup();
    forms
}

/// `needles` plus the base64 forms of each; `redact_secrets` adds the URL and JSON forms itself.
#[must_use]
pub fn expand_needles(needles: Vec<String>) -> Vec<String> {
    let mut all = Vec::with_capacity(needles.len() * 4);
    for needle in needles {
        for shift in 0..3 {
            for form in [
                base64_core(needle.as_bytes(), shift, |bytes| {
                    STANDARD_NO_PAD.encode(bytes)
                }),
                base64_core(needle.as_bytes(), shift, |bytes| {
                    URL_SAFE_NO_PAD.encode(bytes)
                }),
            ] {
                if needle.chars().count() >= MIN_SECRET_CHARS
                    && form.chars().count() >= MIN_SECRET_CHARS
                {
                    all.push(form);
                }
            }
        }
        all.push(needle);
    }
    all.sort();
    all.dedup();
    all
}

/// Whether `text` holds any of `needles` in any of the forms of [`variants`].
#[must_use]
pub fn contains_secret(text: &str, needles: &[String]) -> bool {
    let haystack = upper_percent(text);
    needles.iter().any(|needle| {
        variants(needle)
            .iter()
            .any(|form| haystack.contains(&upper_percent(form)))
    })
}

/// [`SECRET_REFUSAL`] when `text` carries a secret value, else `None`. Never echoes the value.
#[must_use]
pub fn refusal_if_secret(text: &str, needles: &[String]) -> Option<&'static str> {
    contains_secret(text, needles).then_some(SECRET_REFUSAL)
}

/// Shortest tail of an unfinished line a [`StreamRedactor`] holds back, in bytes.
const MIN_HOLD: usize = 1024;
/// How far an unfinished line may outgrow the hold-back window before a piece is released.
const MAX_HOLD_SLACK: usize = 8 * 1024;

/// Byte offset of the last `"-----BEGIN "` in `text` that has no subsequent closing
/// `"-----END ...-----"` in `text`, so a multi-line PEM block is held back until its `END` line
/// arrives (or the bounded hold window overflows).
fn unclosed_pem_start(text: &str) -> Option<usize> {
    let start = text.rfind("-----BEGIN ")?;
    let after_begin = &text[start + "-----BEGIN ".len()..];
    let closed = after_begin
        .find("-----END ")
        .is_some_and(|end_idx| after_begin[end_idx + "-----END ".len()..].contains("-----"));
    (!closed).then_some(start)
}

/// Maximum byte length a needle may span after URL or JSON escaping (`\u00XX` is 6 bytes per
/// byte), minus one byte, so any incomplete prefix stays inside the held-back tail.
fn needle_overlap_bytes(needles: &[String]) -> usize {
    needles
        .iter()
        .filter(|needle| needle.chars().count() >= spanbay_base::secrets::MIN_REDACTION_CHARS)
        .map(|needle| needle.len().saturating_mul(6))
        .max()
        .unwrap_or(0)
        .saturating_sub(1)
}

/// Every literal form `spanbay_base::secrets::redact_known_values` matches for `needles`:
/// raw, URL-encoded (`form_urlencoded`), and JSON-escaped (`serde_json`).
fn known_needle_forms(needles: &[String]) -> Vec<String> {
    let mut forms = Vec::new();
    for needle in needles
        .iter()
        .filter(|needle| needle.chars().count() >= spanbay_base::secrets::MIN_REDACTION_CHARS)
    {
        forms.push(needle.clone());
        let encoded: String = url::form_urlencoded::byte_serialize(needle.as_bytes()).collect();
        let escaped = serde_json::to_string(needle)
            .map(|json| json.trim_matches('"').to_owned())
            .unwrap_or_default();
        for form in [encoded, escaped] {
            if form != *needle && form.chars().count() >= spanbay_base::secrets::MIN_REDACTION_CHARS
            {
                forms.push(form);
            }
        }
    }
    forms
}

/// Redacts a text that arrives in arbitrary chunks (a command's output): releases up to a line
/// break (`\n` or `\r`) while holding back at least `6 * longest_needle - 1` bytes and pulling
/// `cut` back before any known needle (or its URL/JSON form) that straddles `cut`, so secrets
/// split across chunks, across newlines, or across forced long-line cuts are never released raw.
///
/// shortcut: a line with no break that grows past the hold-back window (at least 1 KiB) plus
/// 8 KiB is released in pieces (still never slicing a known needle), so a pattern-based match
/// (a very long header value) that starts before a forced cut is masked only up to it.
#[derive(Debug, Default)]
pub struct StreamRedactor {
    carry: String,
    /// Cached needles, deduplicated encoded forms, and overlap window so repeated `push` calls
    /// with the same needles reuse the encoded forms without reallocating on every chunk.
    cached_needles: Vec<String>,
    cached_forms: Vec<String>,
    cached_overlap: usize,
}

impl StreamRedactor {
    fn ensure_forms(&mut self, needles: &[String]) {
        if self.cached_needles.as_slice() == needles {
            return;
        }
        self.cached_needles.clear();
        self.cached_needles.extend_from_slice(needles);
        let mut forms = known_needle_forms(needles);
        forms.sort();
        forms.dedup();
        self.cached_forms = forms;
        self.cached_overlap = needle_overlap_bytes(needles);
    }

    /// Adds `text`; returns the redacted text that can be released now (possibly empty).
    pub fn push(&mut self, text: &str, needles: &[String]) -> String {
        self.carry.push_str(text);
        self.ensure_forms(needles);
        let overlap = self.cached_overlap;
        let hold = overlap.saturating_add(1).max(MIN_HOLD);
        let max_hold = hold.saturating_add(MAX_HOLD_SLACK);
        let max_cut = self
            .carry
            .floor_char_boundary(self.carry.len().saturating_sub(overlap));
        let mut cut = self.carry[..max_cut]
            .rfind(['\n', '\r'])
            .map_or(0, |at| at + 1);
        if let Some(pem_start) = unclosed_pem_start(&self.carry[..cut])
            && self.carry.len() - pem_start <= max_hold
        {
            cut = pem_start;
        }
        if self.carry.len() - cut > max_hold {
            cut = self
                .carry
                .floor_char_boundary(self.carry.len().saturating_sub(hold));
        }
        if cut == 0 {
            return String::new();
        }
        // Never slice across a known needle (raw, URL-encoded or JSON-escaped) that is already
        // complete in `carry` and straddles `cut` (e.g. a multiline secret's internal `\n` or a
        // secret sitting on a forced long-line cut): pull `cut` back to the match's start.
        while cut > 0 {
            let mut earliest: Option<usize> = None;
            for form in &self.cached_forms {
                let fl = form.len();
                if fl < 2 {
                    continue;
                }
                let win_start = self
                    .carry
                    .floor_char_boundary(cut.saturating_sub(fl.saturating_sub(1)));
                let win_end = self.carry.ceil_char_boundary(
                    cut.saturating_add(fl.saturating_sub(1))
                        .min(self.carry.len()),
                );
                let mut search_from = win_start;
                while search_from < cut {
                    let Some(rel) = self.carry[search_from..win_end].find(form.as_str()) else {
                        break;
                    };
                    let start = search_from + rel;
                    let end = start + fl;
                    if start >= cut {
                        break;
                    }
                    if end > cut {
                        earliest = Some(earliest.map_or(start, |prev| prev.min(start)));
                        break;
                    }
                    search_from = self.carry.ceil_char_boundary(start + 1);
                }
            }
            let Some(start) = earliest else {
                break;
            };
            cut = start;
        }
        // If pulling `cut` back left `carry` over the bounded window (e.g. a self-overlapping
        // secret like `"00000000"` in a long run of `'0'` that pulls `cut` all the way to 0),
        // fold every complete match in `carry` once so memory stays bounded and work stays O(N).
        if self.carry.len() - cut > hold.saturating_add(MAX_HOLD_SLACK) {
            self.carry = spanbay_base::secrets::redact_secrets(&self.carry, needles);
            if self.carry.len() <= hold {
                return String::new();
            }
            let safe = self
                .carry
                .floor_char_boundary(self.carry.len().saturating_sub(hold));
            if safe == 0 {
                return String::new();
            }
            let released = self.carry[..safe].to_owned();
            self.carry.drain(..safe);
            return released;
        }
        if cut == 0 {
            return String::new();
        }
        let released = spanbay_base::secrets::redact_secrets(&self.carry[..cut], needles);
        self.carry.drain(..cut);
        released
    }

    /// Ends the stream: the held-back remainder, redacted.
    pub fn finish(&mut self, needles: &[String]) -> String {
        let rest = spanbay_base::secrets::redact_secrets(&self.carry, needles);
        self.carry.clear();
        rest
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn needles() -> Vec<String> {
        vec!["tok_Live/4+x9=Zq".to_owned(), "ab".to_owned()]
    }

    #[test]
    fn a_raw_url_encoded_json_escaped_and_base64_value_is_found() {
        let secret = "tok_Live/4+x9=Zq";
        let encoded: String = url::form_urlencoded::byte_serialize(secret.as_bytes()).collect();
        for text in [
            format!("https://x.test/?k={secret}"),
            format!("https://x.test/?k={encoded}"),
            format!(
                "https://x.test/?k={}",
                secret
                    .replace('/', "%2f")
                    .replace('+', "%2b")
                    .replace('=', "%3d")
            ),
            format!("Basic {}", STANDARD_NO_PAD.encode(secret)),
            format!("Basic {}", STANDARD_NO_PAD.encode(format!("user:{secret}"))),
            format!("Basic {}", STANDARD_NO_PAD.encode(format!("us:{secret}"))),
            format!("Basic {}", STANDARD_NO_PAD.encode(format!("u:{secret}!"))),
            format!("Basic {}", URL_SAFE_NO_PAD.encode(format!("{secret}:pw"))),
        ] {
            assert!(contains_secret(&text, &needles()), "{text}");
        }
        let quoted = vec!["pa\"ss\\word".to_owned()];
        assert!(contains_secret(r#"{"p":"pa\"ss\\word"}"#, &quoted));
    }

    #[test]
    fn ordinary_text_and_short_values_are_not_secrets() {
        assert!(!contains_secret("https://x.test/?q=weather", &needles()));
        assert!(!contains_secret("a b ab abab", &needles()));
        assert_eq!(refusal_if_secret("hello", &needles()), None);
    }

    #[test]
    fn the_refusal_never_echoes_the_value() {
        let text = format!("https://x.test/?k={}", needles()[0]);
        let refusal = refusal_if_secret(&text, &needles());
        assert_eq!(refusal, Some(SECRET_REFUSAL));
        assert!(!SECRET_REFUSAL.contains("tok_"));
    }

    #[test]
    fn expanded_needles_redact_base64_forms_too() {
        let secret = "tok_Live/4+x9=Zq";
        let expanded = expand_needles(vec![secret.to_owned()]);
        let text = format!("auth {}", STANDARD_NO_PAD.encode(format!("user:{secret}")));
        let masked = spanbay_base::secrets::redact_secrets(&text, &expanded);
        assert!(!masked.contains(&STANDARD_NO_PAD.encode(secret)));
        assert!(masked.contains(spanbay_base::secrets::REDACTED), "{masked}");
    }

    /// A needle split over two chunks, at every possible cut, is redacted like the whole text.
    #[test]
    fn a_stream_redactor_matches_a_secret_split_across_chunks() {
        let needles = expand_needles(vec!["tok_Live/4+x9=Zq".to_owned()]);
        let text =
            "start\nusing tok_Live/4+x9=Zq here\r\nprogress tok_Live/4+x9=Zq\nend tok_Live/4+x9=Zq";
        let whole = spanbay_base::secrets::redact_secrets(text, &needles);
        for cut in (0..text.len()).filter(|cut| text.is_char_boundary(*cut)) {
            let mut stream = StreamRedactor::default();
            let mut out = stream.push(&text[..cut], &needles);
            out.push_str(&stream.push(&text[cut..], &needles));
            out.push_str(&stream.finish(&needles));
            assert_eq!(out, whole, "cut at {cut}");
            assert!(!out.contains("tok_Live"), "cut at {cut}: {out}");
        }
    }

    #[test]
    fn a_stream_redactor_holds_back_only_a_bounded_unfinished_line() {
        let needles = vec!["tok_Live/4+x9=Zq".to_owned()];
        let mut stream = StreamRedactor::default();
        let tail = "p".repeat(100);
        assert_eq!(
            stream.push(&format!("done line\n{tail}"), &needles),
            "done line\n"
        );
        assert_eq!(stream.finish(&needles), tail);
        // keeping the tail that could still be the start of a secret.
        let long = "x".repeat(MIN_HOLD + MAX_HOLD_SLACK + 100);
        let released = stream.push(&long, &needles);
        assert!(!released.is_empty() && released.len() < long.len());
        assert_eq!(released.len() + stream.finish(&needles).len(), long.len());
        // Multi-byte characters are never cut.
        let wide = "é".repeat(MIN_HOLD + MAX_HOLD_SLACK);
        let mut stream = StreamRedactor::default();
        let part = stream.push(&wide, &needles);
        assert_eq!(part.len() + stream.finish(&needles).len(), wide.len());
    }

    #[test]
    fn a_stream_redactor_redacts_a_multiline_secret_split_across_lines_and_chunks() {
        let secret = "firstSecretLine\nsecondSecretLine";
        let needles = expand_needles(vec![secret.to_owned()]);
        let text = format!("header\n{secret}\ntrailer\n");
        let whole = spanbay_base::secrets::redact_secrets(&text, &needles);
        assert!(!whole.contains("firstSecretLine"), "{whole}");
        assert!(!whole.contains("secondSecretLine"), "{whole}");
        for cut in (0..text.len()).filter(|cut| text.is_char_boundary(*cut)) {
            let mut stream = StreamRedactor::default();
            let mut out = stream.push(&text[..cut], &needles);
            out.push_str(&stream.push(&text[cut..], &needles));
            out.push_str(&stream.finish(&needles));
            assert_eq!(out, whole, "cut at {cut}");
            assert!(!out.contains("firstSecretLine"), "cut at {cut}: {out}");
            assert!(!out.contains("secondSecretLine"), "cut at {cut}: {out}");
        }
    }

    #[test]
    fn a_stream_redactor_redacts_multiline_secret_during_push_with_long_trailing_output() {
        let secret = "firstSecretLine\nsecondSecretLine";
        let needles = expand_needles(vec![secret.to_owned()]);
        let overlap = needle_overlap_bytes(&needles);
        // Sweep trailing lengths around `overlap` so `max_cut` lands directly inside `secret`
        // (on its internal `\n`) as well as past it, exercising `push()` release directly.
        for pad in [
            overlap - 20,
            overlap - 10,
            overlap,
            overlap + 32,
            overlap + 128,
        ] {
            let text = format!("header\n{secret}\n{}\n", "x".repeat(pad));
            let whole = spanbay_base::secrets::redact_secrets(&text, &needles);
            let mut stream = StreamRedactor::default();
            let released1 = stream.push(&text, &needles);
            assert!(
                !released1.is_empty(),
                "pad={pad}: push() must actually release output"
            );
            assert!(
                !released1.contains("firstSecretLine") && !released1.contains("secondSecretLine"),
                "pad={pad}: push() leaked part of multiline secret: {released1}"
            );
            // Follow with another large push so the secret itself is released by `push()`, not `finish()`.
            let more = format!("{}\n", "y".repeat(overlap + 64));
            let released2 = stream.push(&more, &needles);
            assert!(
                !released2.contains("firstSecretLine") && !released2.contains("secondSecretLine"),
                "pad={pad}: second push() leaked secret: {released2}"
            );
            let combined_pushed = format!("{released1}{released2}");
            assert!(
                combined_pushed.contains(spanbay_base::secrets::REDACTED),
                "pad={pad}: redacted multiline secret should be released by push()"
            );
            let full = format!("{combined_pushed}{}", stream.finish(&needles));
            let expected =
                spanbay_base::secrets::redact_secrets(&format!("{text}{more}"), &needles);
            assert_eq!(full, expected, "pad={pad}");
            assert!(!whole.contains("firstSecretLine"));
        }
    }

    #[test]
    fn a_stream_redactor_never_splits_a_secret_straddling_a_forced_long_line_cut() {
        let secret = "tok_Live/4+x9=Zq";
        let needles = expand_needles(vec![secret.to_owned()]);
        let hold = (needle_overlap_bytes(&needles) + 1).max(MIN_HOLD);
        // Total length = hold + MAX_HOLD_SLACK + 100; forced cut lands at `len - hold = MAX_HOLD_SLACK + 100`.
        // Place `secret` directly across that exact forced cut point (8 bytes before, 8 bytes after).
        let forced_cut = MAX_HOLD_SLACK + 100;
        let prefix_len = forced_cut - 8;
        let suffix_len = hold - 8;
        let line = format!(
            "{}{secret}{}",
            "a".repeat(prefix_len),
            "b".repeat(suffix_len)
        );
        assert_eq!(line.len(), hold + MAX_HOLD_SLACK + 100);

        let mut stream = StreamRedactor::default();
        let pushed1 = stream.push(&line, &needles);
        assert!(!pushed1.is_empty(), "forced cut must release via push()");
        assert!(
            !pushed1.contains("tok_Live") && !pushed1.contains("/4+x9=Zq"),
            "forced cut leaked secret prefix: {pushed1}"
        );
        // Push another long chunk without newlines so the secret is flushed by `push()` itself.
        let tail_chunk = "c".repeat(hold + MAX_HOLD_SLACK + 200);
        let pushed2 = stream.push(&tail_chunk, &needles);
        assert!(
            pushed2.contains(spanbay_base::secrets::REDACTED),
            "secret straddling forced cut must be redacted and released by push()"
        );
        assert!(
            !pushed2.contains("tok_Live") && !pushed2.contains("/4+x9=Zq"),
            "second push leaked secret: {pushed2}"
        );
        let all = format!("{pushed1}{pushed2}{}", stream.finish(&needles));
        let expected =
            spanbay_base::secrets::redact_secrets(&format!("{line}{tail_chunk}"), &needles);
        assert_eq!(all, expected);
    }

    #[test]
    fn a_stream_redactor_stays_bounded_and_redacts_self_overlapping_repeated_secrets() {
        let needles = expand_needles(vec!["00000000".to_owned()]);
        let hold = (needle_overlap_bytes(&needles) + 1).max(MIN_HOLD);
        let mut stream = StreamRedactor::default();
        let chunk = "0".repeat(1024);
        let mut out = String::new();
        let mut pushed_non_empty = false;
        for _ in 0..32 {
            let piece = stream.push(&chunk, &needles);
            if !piece.is_empty() {
                pushed_non_empty = true;
            }
            assert!(
                !piece.contains("00000000"),
                "self-overlapping secret leaked during push()"
            );
            assert!(
                stream.carry.len() <= hold + MAX_HOLD_SLACK,
                "carry grew past bounded window: {}",
                stream.carry.len()
            );
            out.push_str(&piece);
        }
        assert!(
            pushed_non_empty,
            "long repeated self-overlapping stream must flush during push(), not buffer unboundedly"
        );
        out.push_str(&stream.finish(&needles));
        assert!(!out.contains("00000000"));
        assert!(
            !out.contains('0'),
            "all 32768 zeroes should fold into masks"
        );
        assert!(out.contains(spanbay_base::secrets::REDACTED));

        // Also check a non-multiple-of-8 length so trailing leftovers combine across chunks.
        let mut stream2 = StreamRedactor::default();
        let mut out2 = String::new();
        for _ in 0..20 {
            out2.push_str(&stream2.push(&"0".repeat(1000), &needles));
        }
        out2.push_str(&stream2.push("000", &needles));
        out2.push_str(&stream2.finish(&needles));
        assert!(!out2.contains("00000000"));
        assert!(out2.ends_with("000"));
    }

    #[test]
    fn a_stream_redactor_redacts_multiline_pem_private_key_streamed_line_by_line() {
        let begin = format!("-----BEGIN {}-----\n", "RSA PRIVATE KEY");
        let end = format!("-----END {}-----\n", "RSA PRIVATE KEY");
        let lines = [
            "before key\n",
            begin.as_str(),
            "MIIEpAIBAAKCAQEA0Z3VS5JJcds3xfn/ygWyF8PbnGy0AHB7Mhg5\n",
            "QvW8J9s2Z1tK4wXyL0mNpQrStUvWxYz0123456789abcdef==\n",
            end.as_str(),
            "after key\n",
        ];
        let full_input = lines.concat();
        let needles = expand_needles(vec!["tok_Live/4+x9=Zq".to_owned()]);
        let expected = spanbay_base::secrets::redact_secrets(&full_input, &needles);

        let mut stream = StreamRedactor::default();
        let mut emitted = String::new();
        for line in lines {
            let chunk = stream.push(line, &needles);
            assert!(
                !chunk.contains("MIIEpAIBAAKCAQEA") && !chunk.contains("QvW8J9s2Z1tK4wXy"),
                "PEM body leaked during line-by-line push: {chunk}"
            );
            emitted.push_str(&chunk);
        }
        emitted.push_str(&stream.finish(&needles));
        assert_eq!(emitted, expected);
        assert!(!emitted.contains("MIIEpAIBAAKCAQEA"));
        assert!(emitted.contains(spanbay_base::secrets::REDACTED));
    }
}
