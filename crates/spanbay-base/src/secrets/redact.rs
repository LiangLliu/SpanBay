//! Text and JSON credential redaction patterns.

use std::{borrow::Cow, sync::LazyLock};

use regex::Regex;

pub const REDACTED: &str = "••••••";
pub const MIN_REDACTION_CHARS: usize = 8;
/// Placeholder used when masking persisted HTTP header values in execution history.
pub const MASKED_HEADER_VALUE: &str = "[redacted]";

/// How a pattern match is masked.
#[derive(Clone, Copy)]
pub(super) enum Mask {
    /// The whole match.
    Whole,
    /// Everything after capture group 1 (the key and its separator).
    AfterKey,
    /// URL query / form parameter (`prefix`, `eq`, `val`); rejects `==` and bare-line code exprs.
    QueryParam,
    /// Known HTTP credential header ([`REDACT_HEADERS`]): quoted keys only match quoted values;
    /// unquoted `:` headers run to EOL; unquoted `=` assignments reject `==` and code expressions.
    Header,
    /// Custom hyphenated credential header (`x-relay-token`, `Auth-Token`, …): validates the key,
    /// requires quoted values for quoted keys, never swallows past commas/EOL, and skips numbers
    /// and code expressions.
    HyphenHeader,
    /// `key = value` assignment: validates the key, rejects `==`/`===`/`=>`, and skips code
    /// expressions, language keywords, and pure numbers for unquoted values.
    Assignment,
    /// JSON `"key": "value"` member: validates the key via [`key_is_credential`].
    JsonString,
}

/// Identifier words that make a key a credential (`DB_PASSWORD`, `id_token`, `secretKey`), shared
/// by the form (`key=value`), JSON (`"key": "value"`) and header-name rules; the patterns are
/// case-insensitive.
const KEY_CORES: &str = r"password|passwd|secret|token|api[_-]?key|private[_-]?key";

/// The text-pattern form of a credential key: ASCII identifier/hyphen/dot characters around a
/// core word (`DB_PASSWORD`, `spring.datasource.password`, `aws.secret_access_key`). Dotted field
/// accesses on language receivers (`self.token`, `this.secret`) are skipped in the assignment
/// handler.
fn compound_key_pattern() -> String {
    format!(
        r"(?:[A-Za-z0-9_-][A-Za-z0-9_.-]*)?(?:{KEY_CORES})(?:[_-]?(?:access[_-]?key|key|id|value))?"
    )
}

/// R1: header names whose value is always removed, compared case-insensitively. The
/// one list every sink uses (the text patterns below and the header-aware capture redaction);
/// [`is_secret_header_name`] adds the custom `x-…-token` style names.
pub const REDACT_HEADERS: [&str; 10] = [
    "authorization",
    "proxy-authorization",
    "x-api-key",
    "x-goog-api-key",
    "api-key",
    "x-auth-token",
    "x-amz-security-token",
    "private-token",
    "cookie",
    "set-cookie",
];

/// Whether the value of header `name` must never be stored or shown: one of [`REDACT_HEADERS`],
/// or a name that carries a credential word (`x-relay-token`, `X-Client-Secret`,
/// `x-api-key-v2`). The single check for header-aware redaction, whatever the value's length.
#[must_use]
pub fn is_secret_header_name(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    REDACT_HEADERS.contains(&lower.as_str()) || key_is_credential(&lower)
}

/// R2: URL query keys whose value is removed, compared case-insensitively.
pub const REDACT_QUERY_KEYS: [&str; 7] = [
    "key",
    "api_key",
    "apikey",
    "token",
    "access_token",
    "signature",
    "sig",
];

/// R3: JSON object keys (exact, case-sensitive; `max_tokens` is not one) whose value is removed
/// at any depth.
pub const REDACT_JSON_KEYS: [&str; 9] = [
    "api_key",
    "apiKey",
    "authorization",
    "access_token",
    "refresh_token",
    "client_secret",
    "password",
    "secret",
    "token",
];

/// What every minted gateway client token starts with (`pd_<tag>_<32 base62>`). The
/// minting code and R5 both read this constant, so a changed format cannot leave tokens
/// unredacted.
pub const CLIENT_TOKEN_PREFIX: &str = "pd_";

/// The legacy gateway token prefix (`pdk_…`) that older client configs still carry.
const LEGACY_CLIENT_TOKEN_PREFIX: &str = "pdk_";

/// R4 to R7 token shapes, each needing a word boundary before it so
/// `risk-assessment-…` is not an `sk-` key. R5 is generated from [`CLIENT_TOKEN_PREFIX`]: the
/// prefix followed by 16 or more token characters (a full `pd_<tag>_<body>` token included).
pub(super) fn token_shapes() -> String {
    let client = regex::escape(CLIENT_TOKEN_PREFIX);
    let legacy = regex::escape(LEGACY_CLIENT_TOKEN_PREFIX);
    format!(
        r"\b(?:sk-[A-Za-z0-9_-]{{16,}}|AIza[0-9A-Za-z_-]{{35}}|gh[pousr]_[A-Za-z0-9]{{36,}}|github_pat_[A-Za-z0-9_]{{50,}}|xox[abprs]-[A-Za-z0-9-]{{10,}}|AKIA[0-9A-Z]{{16}}|gsk_[A-Za-z0-9]{{20,}}|xai-[A-Za-z0-9]{{20,}}|ya29\.[A-Za-z0-9._-]{{20,}}|glpat-[A-Za-z0-9_-]{{20,}}|npm_[A-Za-z0-9]{{36}}|[sr]k_(?:live|test)_[A-Za-z0-9]{{16,}}|{client}[A-Za-z0-9_]{{16,}}|{legacy}[A-Za-z0-9_]{{16,}}|eyJ[A-Za-z0-9_-]{{8,}}\.[A-Za-z0-9_-]{{8,}}\.[A-Za-z0-9_-]{{8,}})"
    )
}

/// R4 to R7 and `Bearer …` as one pattern, for [`is_token_shaped`].
static TOKEN_SHAPE: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(&format!(
        r"{}|(?i)\bbearer\s+[A-Za-z0-9._~+/-]{{8,}}",
        token_shapes()
    ))
    .ok()
});

/// Whether `value` holds a well-known credential shape: a provider or platform key (`sk-…`,
/// `ghp_…`, `AKIA…`, `pd_…`), a JWT or a `Bearer` credential. For deciding that a value written
/// at run time (a script's `pm.environment.set`) must be stored as a secret.
#[must_use]
pub fn is_token_shaped(value: &str) -> bool {
    TOKEN_SHAPE
        .as_ref()
        .is_some_and(|pattern| pattern.is_match(value))
}

/// A PEM private-key block; a block cut off before its `END` line is masked to the end of text.
const PEM_PRIVATE_KEY: &str = r"(?s)-----BEGIN [A-Z ]*PRIVATE KEY-----.*?-----END [A-Z ]*PRIVATE KEY-----|-----BEGIN [A-Z ]*PRIVATE KEY-----.*";

/// Number of patterns [`compile_patterns`] must produce; a test pins it so a pattern that fails
/// to compile cannot silently switch redaction off.
#[cfg(test)]
pub(super) const PATTERN_COUNT: usize = 9;

/// The corpus beyond the needles, applied in order: PEM private keys (R8), credential
/// headers (R1, known headers and custom hyphenated headers), URL query/form parameters (R2),
/// credential `key = value` assignments, JSON keys (R3), `Bearer` values (R7), token shapes
/// (R4 to R7). Applying it twice changes nothing.
pub(super) static PATTERNS: LazyLock<Vec<(Regex, Mask)>> = LazyLock::new(compile_patterns);

/// Whether `value` is a single `{{variable}}` / `{{secret:name}}` template placeholder.
fn is_template_placeholder(value: &str) -> bool {
    value
        .strip_prefix("{{")
        .and_then(|rest| rest.strip_suffix("}}"))
        .is_some_and(|inner| !inner.is_empty() && !inner.contains('{') && !inner.contains('}'))
}

/// Language keywords / non-secret literals and control-flow keywords that commonly appear on the
/// RHS of assignments in source code (`let secret = true;`, `token = None`, `let secret = match`,
/// `let secret = if let ...`, `const token = await getToken()`).
const NON_SECRET_LITERALS: [&str; 23] = [
    "true",
    "false",
    "null",
    "nil",
    "none",
    "undefined",
    "nan",
    "self",
    "this",
    "super",
    "void",
    "empty",
    "match",
    "if",
    "await",
    "async",
    "new",
    "move",
    "loop",
    "unsafe",
    "fn",
    "function",
    "yield",
];

/// Whether `value` is a plain integer or decimal number (e.g. `1200`, `0.002`, `-1`), never a
/// credential secret in assignment or hyphen-header text.
fn is_pure_number(value: &str) -> bool {
    let trimmed = value
        .strip_prefix(['+', '-'])
        .unwrap_or(value)
        .trim_end_matches([',', ';']);
    if trimmed.is_empty() {
        return false;
    }
    let mut dots = 0usize;
    let mut digits = 0usize;
    for byte in trimmed.bytes() {
        if byte.is_ascii_digit() {
            digits += 1;
        } else if byte == b'.' {
            dots += 1;
            if dots > 1 {
                return false;
            }
        } else if byte == b'_' {
            // Rust numeric literal separator (`1_000`).
        } else {
            return false;
        }
    }
    digits > 0
}

/// Splits off trailing `,`/`;` and unbalanced closing brackets (`)`, `]`, `}`) from an unquoted
/// value so surrounding delimiters (`(token=abc)`, `Password=abc;`) are preserved while balanced
/// punctuation inside a password (`p@ss(word)123`) stays part of the masked value.
fn split_trailing_delims(raw: &str) -> (&str, &str) {
    let mut end = raw.len();
    loop {
        let slice = &raw[..end];
        let Some(last) = slice.as_bytes().last().copied() else {
            break;
        };
        let strip = match last {
            b',' | b';' => true,
            b')' => has_unmatched_closer(slice, b'(', b')'),
            b']' => has_unmatched_closer(slice, b'[', b']'),
            b'}' => has_unmatched_closer(slice, b'{', b'}'),
            _ => false,
        };
        if strip {
            end -= 1;
        } else {
            break;
        }
    }
    raw.split_at(end)
}

fn has_unmatched_closer(slice: &str, open: u8, close: u8) -> bool {
    let mut depth = 0isize;
    for &byte in slice.as_bytes() {
        if byte == open {
            depth += 1;
        } else if byte == close {
            depth -= 1;
        }
    }
    depth < 0
}

/// Whether `s` is a code identifier or dotted/macro path (`getToken`, `req.cookie`, `vec!`).
fn is_ident_path(s: &str) -> bool {
    let bytes = s.as_bytes();
    let Some(&first) = bytes.first() else {
        return false;
    };
    if !(first.is_ascii_alphabetic() || first == b'_' || first == b'$') {
        return false;
    }
    bytes
        .iter()
        .all(|&b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'$' | b'!' | b':'))
}

/// Whether `value` has unbalanced brackets or a call/index/block expression (`req.cookie()`,
/// `getToken()`, `arr[0]`, `{...}`) rather than a password like `p@ss(word)123`.
fn has_code_brackets(value: &str) -> bool {
    let bytes = value.as_bytes();
    let (mut parens, mut brackets, mut braces) = (0isize, 0isize, 0isize);
    for &b in bytes {
        match b {
            b'(' => parens += 1,
            b')' => parens -= 1,
            b'[' => brackets += 1,
            b']' => brackets -= 1,
            b'{' => braces += 1,
            b'}' => braces -= 1,
            _ => {}
        }
        if parens < 0 || brackets < 0 || braces < 0 {
            return true;
        }
    }
    if parens != 0 || brackets != 0 || braces != 0 || value.contains(['{', '}']) {
        return true;
    }
    for (open, close) in [(b'(', b')'), (b'[', b']')] {
        if let Some(open_pos) = bytes.iter().position(|&b| b == open) {
            let prefix = &value[..open_pos];
            if prefix.is_empty() || is_ident_path(prefix) {
                let mut depth = 0usize;
                for (offset, &b) in bytes[open_pos..].iter().enumerate() {
                    if b == open {
                        depth += 1;
                    } else if b == close {
                        depth -= 1;
                        if depth == 0 {
                            let after = &bytes[open_pos + offset + 1..];
                            if after.is_empty()
                                || matches!(after[0], b'.' | b'?' | b'!' | b'(' | b'[')
                            {
                                return true;
                            }
                            break;
                        }
                    }
                }
            }
        }
    }
    false
}

/// Whether an unquoted RHS looks like a source-code expression or keyword literal
/// (`row.get(3)?`, `CancelToken::new()`, `match`, `await`, `true`, `None`) rather than a secret.
fn looks_like_code_expr(value: &str) -> bool {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return true;
    }
    if trimmed.ends_with([';', ',', '?'])
        || trimmed.starts_with(['*', '&', '~', '.', '?'])
        || trimmed.contains("::")
        || has_code_brackets(trimmed)
    {
        return true;
    }
    let lower = trimmed.to_ascii_lowercase();
    NON_SECRET_LITERALS.contains(&lower.as_str())
}

/// Whether a dotted key is a language receiver field access (`self.token`, `this.secret`,
/// `super.password`) rather than a config property like `spring.datasource.password`.
fn is_receiver_field_access(key: &str) -> bool {
    key.split_once('.').is_some_and(|(head, _)| {
        matches!(
            head.to_ascii_lowercase().as_str(),
            "self" | "this" | "super"
        )
    })
}

/// Primitive and standard type names for detecting source-code type annotations (`cookie: String`,
/// `cookie: Option<...>`) in header-style `name: value` matches.
const TYPE_ANNOTATION_NAMES: [&str; 32] = [
    "str", "String", "bool", "char", "usize", "isize", "u8", "u16", "u32", "u64", "u128", "i8",
    "i16", "i32", "i64", "i128", "f32", "f64", "Self", "Option", "Result", "Vec", "Box", "Arc",
    "Rc", "Cow", "string", "number", "boolean", "any", "unknown", "void",
];

fn rest_is_code_context(rest: &str) -> bool {
    let trimmed = rest.trim_start();
    trimmed.is_empty()
        || trimmed.starts_with([',', ')', '}', ';', '{', '|', '='])
        || trimmed.starts_with("->")
        || trimmed.starts_with("//")
        || trimmed.starts_with("/*")
        || trimmed.starts_with("where ")
}

/// Whether a non-hyphenated `name: value` (`cookie: &CookieJarEntry, ...`, `cookie: &T`,
/// `cookie: Option<String>`, `cookie: String`) is a code type annotation rather than an HTTP
/// header (`Cookie: a=b`, `Authorization: Bearer x`).
fn looks_like_type_annotation(key: &str, value: &str) -> bool {
    if key.contains('-') {
        return false;
    }
    let v = value.trim();
    if v.is_empty() {
        return false;
    }
    if v.starts_with('&')
        || v.starts_with("*const ")
        || v.starts_with("*mut ")
        || v.starts_with("impl ")
        || v.starts_with("dyn ")
        || v.starts_with("fn(")
        || v.starts_with("for<")
    {
        return true;
    }
    let ident_len = v
        .bytes()
        .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_')
        .count();
    if ident_len == 0 {
        return false;
    }
    let ident = &v[..ident_len];
    let rest = &v[ident_len..];
    if rest.starts_with("::") || rest.starts_with('<') {
        return true;
    }
    if TYPE_ANNOTATION_NAMES.contains(&ident) && rest_is_code_context(rest) {
        return true;
    }
    if key.bytes().all(|b| b.is_ascii_lowercase() || b == b'_') && !rest.starts_with('=') {
        let starts_upper = ident.as_bytes()[0].is_ascii_uppercase();
        let all_letters = ident.bytes().all(|b| b.is_ascii_alphabetic());
        if starts_upper && all_letters {
            let has_lower = ident.bytes().any(|b| b.is_ascii_lowercase());
            if has_lower && rest_is_code_context(rest) {
                return true;
            }
            if ident.len() == 1 && !rest.trim_start().is_empty() && rest_is_code_context(rest) {
                return true;
            }
        }
    }
    false
}

pub(super) fn compile_patterns() -> Vec<(Regex, Mask)> {
    let headers = REDACT_HEADERS.join("|");
    let query_keys = REDACT_QUERY_KEYS.join("|");
    let key = compound_key_pattern();
    let hyphen_header =
        format!(r"[a-z0-9][a-z0-9-]*-(?:{KEY_CORES})(?:[_-]?(?:access[_-]?key|key|id|value))?");
    [
        (PEM_PRIVATE_KEY.to_owned(), Mask::Whole),
        (
            format!(
                r#"(?i)(?P<lead>^|[^A-Za-z0-9_.-])(?:(?P<qprefix>["'](?:{headers})["']\s*[:=]\s*)(?:(?P<dq>")(?:[^"\\\r\n]|\\.)+"|(?P<sq>')(?:[^'\\\r\n]|\\.)+')|(?P<ukey>(?:{headers}))(?P<colon>[ \t]*:[ \t]*)(?P<cval>[^\s\{{\[:][^\r\n]*)|(?P<akey>(?:{headers}))(?P<eq>[ \t]*=[=>]*[ \t]*)(?:(?P<adq>")(?:[^"\\\r\n]|\\.)+"|(?P<asq>')(?:[^'\\\r\n]|\\.)+'|(?P<aval>[^\s&#"'<>,;]+)))"#
            ),
            Mask::Header,
        ),
        (
            format!(
                r#"(?i)(?P<lead>^|[^A-Za-z0-9_.-])(?:(?P<qprefix>["'](?P<qkey>{hyphen_header})["']\s*[:=]\s*)(?:(?P<dq>")(?:[^"\\\r\n]|\\.)+"|(?P<sq>')(?:[^'\\\r\n]|\\.)+')|(?P<ukey>{hyphen_header})(?P<sep>[ \t]*(?::+|=[=>]*)[ \t]*)(?:(?P<udq>")(?:[^"\\\r\n]|\\.)+"|(?P<usq>')(?:[^'\\\r\n]|\\.)+'|(?P<uval>(?:(?:bearer|basic|token|digest|apikey)[ \t]+)?[^\s,;'"<>]+)))"#
            ),
            Mask::HyphenHeader,
        ),
        (
            format!(
                r#"(?im)(?:(?P<qprefix>[?&](?:{query_keys}|secret))(?P<qeq>=+)(?P<qval>[^&#\s"'<>]+)|(?P<lprefix>^(?:{query_keys}|secret))(?P<leq>=+)(?P<lval>[^&#\s"'<>,;]+))"#
            ),
            Mask::QueryParam,
        ),
        (
            format!(
                r#"(?i)(?P<lead>^|[^A-Za-z0-9_.-])(?P<key>{key})(?P<eq>[ \t]*=[=>]*[ \t]*)(?:(?P<dq>")(?:[^"\\\r\n]|\\.)+"|(?P<sq>')(?:[^'\\\r\n]|\\.)+'|(?P<val>[^\s&#"'<>,;]+))"#
            ),
            Mask::Assignment,
        ),
        (
            format!(r#"(?i)("(?P<key>{key})"\s*:\s*)"(?:[^"\\]|\\.)+""#),
            Mask::JsonString,
        ),
        (
            r"\b(Bearer\s+)[A-Za-z0-9._~+/-]+=*".to_owned(),
            Mask::AfterKey,
        ),
        // Any case, but only a token-length value: "the bearer of bad news" stays text.
        (
            r"(?i)\b(bearer\s+)[A-Za-z0-9._~+/-]{8,}=*".to_owned(),
            Mask::AfterKey,
        ),
        (token_shapes(), Mask::Whole),
    ]
    .into_iter()
    .filter_map(|(pattern, mask)| Regex::new(&pattern).ok().map(|regex| (regex, mask)))
    .collect()
}

/// Replaces every known secret value (plus its URL-encoded and JSON-escaped forms, for needles of
/// at least [`MIN_REDACTION_CHARS`] characters), then masks the rest of the corpus: credential
/// headers and fields (`Authorization`, `x-api-key`, `Cookie`, `X-Auth-Token`, `Private-Token`,
/// …), URL query and form parameters, key=value and JSON credential keys, `Bearer` values and
/// well-known token shapes (provider keys, GitHub/Slack/AWS tokens, `pd_…`/`pdk_…` gateway tokens,
/// JWTs), with [`REDACTED`]. Finally every URL's embedded userinfo password is masked and every
/// opaque URL path segment of at least [`MIN_OPAQUE_SEGMENT_CHARS`] characters becomes [`ELIDED`].
#[must_use]
pub fn redact_secrets(text: &str, needles: &[String]) -> String {
    let mut out = redact_known_values(text, needles).into_owned();
    for (pattern, mask) in PATTERNS.iter() {
        let replaced = match mask {
            Mask::Whole => pattern.replace_all(&out, REDACTED),
            Mask::AfterKey => pattern.replace_all(&out, |caps: &regex::Captures<'_>| {
                let full = &caps[0];
                let prefix = &caps[1];
                let value = &full[prefix.len()..];
                if is_template_placeholder(value) {
                    full.to_owned()
                } else {
                    format!("{prefix}{REDACTED}")
                }
            }),
            Mask::QueryParam => pattern.replace_all(&out, |caps: &regex::Captures<'_>| {
                let full = &caps[0];
                let (prefix, eq, raw_val, is_query) = if let (Some(p), Some(e), Some(v)) =
                    (caps.name("qprefix"), caps.name("qeq"), caps.name("qval"))
                {
                    (p.as_str(), e.as_str(), v.as_str(), true)
                } else if let (Some(p), Some(e), Some(v)) =
                    (caps.name("lprefix"), caps.name("leq"), caps.name("lval"))
                {
                    (p.as_str(), e.as_str(), v.as_str(), false)
                } else {
                    return full.to_owned();
                };
                let (val, trail) = split_trailing_delims(raw_val);
                if eq != "="
                    || val.is_empty()
                    || is_template_placeholder(val)
                    || val.trim() == "<redacted>"
                    || (!is_query && looks_like_code_expr(val))
                {
                    return full.to_owned();
                }
                format!("{prefix}={REDACTED}{trail}")
            }),
            Mask::Header => pattern.replace_all(&out, |caps: &regex::Captures<'_>| {
                let full = &caps[0];
                let lead = &caps["lead"];
                if let Some(qprefix) = caps.name("qprefix") {
                    let quote = caps
                        .name("dq")
                        .or_else(|| caps.name("sq"))
                        .map_or("", |m| m.as_str());
                    return format!("{lead}{}{quote}{REDACTED}{quote}", qprefix.as_str());
                }
                if let (Some(ukey), Some(colon), Some(cval)) =
                    (caps.name("ukey"), caps.name("colon"), caps.name("cval"))
                {
                    let value = cval.as_str();
                    if is_template_placeholder(value)
                        || value.trim() == "<redacted>"
                        || looks_like_type_annotation(ukey.as_str(), value)
                    {
                        return full.to_owned();
                    }
                    return format!("{lead}{}{}{REDACTED}", ukey.as_str(), colon.as_str());
                }
                if let (Some(akey), Some(eq)) = (caps.name("akey"), caps.name("eq")) {
                    if eq.as_str().trim() != "=" {
                        return full.to_owned();
                    }
                    if let Some(quote) = caps.name("adq").or_else(|| caps.name("asq")) {
                        let q = quote.as_str();
                        return format!("{lead}{}{}{q}{REDACTED}{q}", akey.as_str(), eq.as_str());
                    }
                    if let Some(aval) = caps.name("aval") {
                        let (value, trail) = split_trailing_delims(aval.as_str());
                        if value.is_empty()
                            || is_template_placeholder(value)
                            || value.trim() == "<redacted>"
                            || looks_like_code_expr(value)
                        {
                            return full.to_owned();
                        }
                        return format!("{lead}{}{}{REDACTED}{trail}", akey.as_str(), eq.as_str());
                    }
                }
                full.to_owned()
            }),
            Mask::HyphenHeader => pattern.replace_all(&out, |caps: &regex::Captures<'_>| {
                let full = &caps[0];
                let lead = &caps["lead"];
                if let (Some(qprefix), Some(qkey)) = (caps.name("qprefix"), caps.name("qkey")) {
                    if !key_is_credential(qkey.as_str()) {
                        return full.to_owned();
                    }
                    let quote = caps
                        .name("dq")
                        .or_else(|| caps.name("sq"))
                        .map_or("", |m| m.as_str());
                    return format!("{lead}{}{quote}{REDACTED}{quote}", qprefix.as_str());
                }
                if let (Some(ukey), Some(sep)) = (caps.name("ukey"), caps.name("sep")) {
                    let sep_trimmed = sep.as_str().trim();
                    if (sep_trimmed != ":" && sep_trimmed != "=")
                        || !key_is_credential(ukey.as_str())
                    {
                        return full.to_owned();
                    }
                    if let Some(quote) = caps.name("udq").or_else(|| caps.name("usq")) {
                        let q = quote.as_str();
                        return format!("{lead}{}{}{q}{REDACTED}{q}", ukey.as_str(), sep.as_str());
                    }
                    if let Some(uval) = caps.name("uval") {
                        let (value, trail) = split_trailing_delims(uval.as_str());
                        if value.is_empty()
                            || is_template_placeholder(value)
                            || value.trim() == "<redacted>"
                            || is_pure_number(value)
                            || looks_like_code_expr(value)
                        {
                            return full.to_owned();
                        }
                        return format!("{lead}{}{}{REDACTED}{trail}", ukey.as_str(), sep.as_str());
                    }
                }
                full.to_owned()
            }),
            Mask::Assignment => pattern.replace_all(&out, |caps: &regex::Captures<'_>| {
                let full = &caps[0];
                let lead = &caps["lead"];
                let key = &caps["key"];
                let eq = &caps["eq"];
                if eq.trim() != "=" || !key_is_credential(key) {
                    return full.to_owned();
                }
                if let Some(quote) = caps.name("dq").or_else(|| caps.name("sq")) {
                    let q = quote.as_str();
                    return format!("{lead}{key}{eq}{q}{REDACTED}{q}");
                }
                if let Some(val) = caps.name("val") {
                    let (value, trail) = split_trailing_delims(val.as_str());
                    if value.is_empty()
                        || is_receiver_field_access(key)
                        || is_template_placeholder(value)
                        || value.trim() == "<redacted>"
                        || is_pure_number(value)
                        || looks_like_code_expr(value)
                    {
                        return full.to_owned();
                    }
                    return format!("{lead}{key}{eq}{REDACTED}{trail}");
                }
                full.to_owned()
            }),
            Mask::JsonString => pattern.replace_all(&out, |caps: &regex::Captures<'_>| {
                let full = &caps[0];
                if !key_is_credential(&caps["key"]) {
                    return full.to_owned();
                }
                format!("{}\"{REDACTED}\"", &caps[1])
            }),
        };
        if let Cow::Owned(masked) = replaced {
            out = masked;
        }
    }
    if let Some(urls) = URL_PATTERN.as_ref()
        && let Cow::Owned(masked) = urls.replace_all(&out, |found: &regex::Captures<'_>| {
            mask_url_secrets(&found[0])
        })
    {
        out = masked;
    }
    out
}

/// R9 alone: `text` with every needle of at least [`MIN_REDACTION_CHARS`] characters replaced by
/// [`REDACTED`], raw, URL-encoded and JSON-escaped. For rewriting stored text where only values
/// the store knows are secrets (the migration scrub), without the pattern corpus.
#[must_use]
pub fn redact_known_values<'a>(text: &'a str, needles: &[String]) -> Cow<'a, str> {
    let mut forms: Vec<String> = Vec::new();
    for needle in needles
        .iter()
        .filter(|needle| needle.chars().count() >= MIN_REDACTION_CHARS)
    {
        forms.push(needle.clone());
        let encoded: String = url::form_urlencoded::byte_serialize(needle.as_bytes()).collect();
        let escaped = serde_json::to_string(needle)
            .map(|json| json.trim_matches('"').to_owned())
            .unwrap_or_default();
        for form in [encoded, escaped] {
            if form != *needle && form.chars().count() >= MIN_REDACTION_CHARS {
                forms.push(form);
            }
        }
    }
    // Longest first, so a secret that contains a shorter one is replaced whole.
    forms.sort_by_key(|form| std::cmp::Reverse(form.len()));
    forms.dedup();
    let mut out = Cow::Borrowed(text);
    for form in &forms {
        if out.contains(form.as_str()) {
            out = Cow::Owned(out.replace(form.as_str(), REDACTED));
        }
    }
    out
}

/// Replaces every secret value (raw, form-, path- and JSON-encoded) in `input` with the mask.
/// Longer values go first, so a secret that contains another one is masked whole instead of
/// leaving its tail behind.
pub fn mask_secrets(input: &str, secret_values: &[String]) -> String {
    let mut values: Vec<&String> = secret_values
        .iter()
        .filter(|value| !value.is_empty())
        .collect();
    values.sort_by_key(|value| std::cmp::Reverse(value.len()));
    values.into_iter().fold(input.to_owned(), |masked, value| {
        let masked = masked.replace(value.as_str(), REDACTED);
        let form_encoded: String = url::form_urlencoded::byte_serialize(value.as_bytes()).collect();
        let path_encoded = crate::url_encode::encode_path_segment(value);
        // Serialization of a `&str` cannot fail; if it somehow did, fall back
        // to the already masked plain form instead of panicking.
        let json = serde_json::to_string(value).unwrap_or_default();
        let json_escaped = json
            .strip_prefix('"')
            .and_then(|inner| inner.strip_suffix('"'))
            .filter(|inner| !inner.is_empty())
            .unwrap_or(value.as_str());
        masked
            .replace(form_encoded.as_str(), REDACTED)
            .replace(path_encoded.as_str(), REDACTED)
            .replace(json_escaped, REDACTED)
    })
}

/// What an opaque URL path segment or an identity value is replaced with.
pub const ELIDED: &str = "…";

/// Shortest URL path segment of `[A-Za-z0-9_-]` that [`redact_secrets`] elides.
pub const MIN_OPAQUE_SEGMENT_CHARS: usize = 24;

/// A URL: scheme, `://` and everything up to whitespace, a quote or a bracket.
static URL_PATTERN: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r#"[A-Za-z][A-Za-z0-9+.-]*://[^\s"'<>()\[\]{},;]+"#).ok());

/// `url` with any embedded authority password masked to [`REDACTED`] and each opaque path segment
/// elided (see [`redact_url_path`]); scheme, host, query and fragment are kept.
fn mask_url_secrets(url: &str) -> String {
    let Some(scheme_end) = url.find("://") else {
        return url.to_owned();
    };
    let authority_start = scheme_end + 3;
    let authority_end = url[authority_start..]
        .find(['/', '?', '#'])
        .map_or(url.len(), |offset| authority_start + offset);
    let authority = &url[authority_start..authority_end];
    let masked_authority = if let Some(at) = authority.rfind('@')
        && let Some(colon) = authority[..at].find(':')
    {
        let pass = &authority[colon + 1..at];
        if !pass.is_empty()
            && pass != REDACTED
            && pass != crate::proxy_url::MASK
            && !is_template_placeholder(pass)
        {
            Cow::Owned(format!(
                "{}:{REDACTED}{}",
                &authority[..colon],
                &authority[at..]
            ))
        } else {
            Cow::Borrowed(authority)
        }
    } else {
        Cow::Borrowed(authority)
    };

    let tail = &url[authority_end..];
    if !tail.starts_with('/') {
        return match masked_authority {
            Cow::Borrowed(_) => url.to_owned(),
            Cow::Owned(auth) => format!("{}{auth}{tail}", &url[..authority_start]),
        };
    }
    let path_end = tail.find(['?', '#']).unwrap_or(tail.len());
    let path = &tail[..path_end];
    let redacted_path = redact_url_path(path);
    if matches!(masked_authority, Cow::Borrowed(_)) && redacted_path == path {
        return url.to_owned();
    }
    let mut out = String::with_capacity(url.len());
    out.push_str(&url[..authority_start]);
    out.push_str(&masked_authority);
    out.push_str(&redacted_path);
    out.push_str(&tail[path_end..]);
    out
}

/// Whether `text` is non-empty and made only of `[A-Za-z0-9_-]`.
fn is_token_charset(text: &str) -> bool {
    !text.is_empty()
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
}

/// Whether a URL path segment is an embedded credential or account id: at least
/// [`MIN_OPAQUE_SEGMENT_CHARS`] characters of `[A-Za-z0-9_-]`, or the Telegram bot shape
/// `bot<digits>:<20+ token characters>`.
fn segment_is_opaque(segment: &str) -> bool {
    if segment.len() >= MIN_OPAQUE_SEGMENT_CHARS && is_token_charset(segment) {
        return true;
    }
    segment
        .strip_prefix("bot")
        .and_then(|rest| rest.split_once(':'))
        .is_some_and(|(id, token)| {
            !id.is_empty()
                && id.bytes().all(|byte| byte.is_ascii_digit())
                && token.len() >= 20
                && is_token_charset(token)
        })
}

/// `path` (a URL path such as `/t/<token>/v1/models`, without query or fragment) with every
/// opaque segment replaced by [`ELIDED`] (see [`MIN_OPAQUE_SEGMENT_CHARS`]); other segments and
/// the slashes are kept. A trailing sentence period stays outside the elided segment. For URL
/// fields that are stored apart from the text [`redact_secrets`] scans.
#[must_use]
pub fn redact_url_path(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for (index, segment) in path.split('/').enumerate() {
        if index > 0 {
            out.push('/');
        }
        let core = segment.trim_end_matches('.');
        if segment_is_opaque(core) {
            out.push_str(ELIDED);
            out.push_str(&segment[core.len()..]);
        } else {
            out.push_str(segment);
        }
    }
    out
}

/// Exact credential keys for [`redact_json`], compared lower-cased with `-` and `_` removed: the
/// body keys and the credential headers. [`key_is_credential`] adds compound names.
const JSON_CREDENTIAL_KEYS: [&str; 14] = [
    "password",
    "secret",
    "token",
    "apikey",
    "clientsecret",
    "refreshtoken",
    "accesstoken",
    "authorization",
    "proxyauthorization",
    "cookie",
    "setcookie",
    "xapikey",
    "xgoogapikey",
    "xauthtoken",
];

/// Keys whose value identifies a person or account (normalised like [`JSON_CREDENTIAL_KEYS`]).
const JSON_IDENTITY_KEYS: [&str; 6] = [
    "email",
    "userid",
    "username",
    "accountid",
    "nickname",
    "displayname",
];

/// `key` lower-cased with `-` and `_` removed.
fn normalised_key(key: &str) -> String {
    key.chars()
        .filter(|c| *c != '-' && *c != '_')
        .flat_map(char::to_lowercase)
        .collect()
}

/// Whether `key` (lower-cased, `-` and `_` removed) is one of `keys`.
fn key_is_in(key: &str, keys: &[&str]) -> bool {
    keys.contains(&normalised_key(key).as_str())
}

/// Whether `key` names a credential: one of [`JSON_CREDENTIAL_KEYS`], or an identifier whose
/// word segments end in a credential word (optionally followed by `access_key`, `key`, `id`, or
/// `value`) without a non-credential prefix (`DB_PASSWORD`, `id_token`, `secretAccessKey`,
/// `x-relay-token`). `max_tokens`, `token_type`, `is_secret`, and `cancel_token` are not.
#[must_use]
pub fn is_credential_key_name(key: &str) -> bool {
    key_is_credential(key)
}

/// Predicate prefixes that turn any credential core into a boolean flag (`is_secret`,
/// `has_password`, `#is_secret`).
const PREDICATE_PREFIXES: [&str; 2] = ["is", "has"];

/// Narrow prefix list for non-credential `token` control handles and LLM/usage metrics
/// (`cancel_token`, `per-token`, `prompt-token`, `output-token`, `max_token`). Scoped to the
/// `token` core so password/secret/api_key/private_key fields (`current_password`,
/// `previous_password`, `current_secret`, `REDIS_CACHE_PASSWORD`, `NON_PROD_DB_PASSWORD`) and
/// non-metric tokens (`VERIFY_TOKEN`, `cache_token`, `next_token`) stay redacted; numeric metric
/// counts are excluded by value shape instead of broad name prefixes.
const NON_CREDENTIAL_TOKEN_PREFIXES: [&str; 12] = [
    "cancel",
    "cancellation",
    "abort",
    "per",
    "prompt",
    "input",
    "output",
    "completion",
    "reasoning",
    "max",
    "cost",
    "price",
];

/// Splits a key or header name into lowercase word tokens on any non-alphanumeric separator
/// (`_`, `-`, `.`, `#`, `$`, `[`, `]`, …) and camelCase transitions (`refreshToken` ->
/// `["refresh", "token"]`, `AWS_SECRET_ACCESS_KEY` -> `["aws", "secret", "access", "key"]`,
/// `#token` -> `["token"]`).
fn split_key_words(key: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut current = String::new();
    let chars: Vec<char> = key.chars().collect();
    for (index, &ch) in chars.iter().enumerate() {
        if !ch.is_alphanumeric() {
            if !current.is_empty() {
                words.push(std::mem::take(&mut current));
            }
            continue;
        }
        if ch.is_ascii_uppercase() && !current.is_empty() {
            let prev = chars[index - 1];
            let next_lower = chars.get(index + 1).is_some_and(char::is_ascii_lowercase);
            if prev.is_ascii_lowercase()
                || prev.is_ascii_digit()
                || (prev.is_ascii_uppercase() && next_lower)
            {
                words.push(std::mem::take(&mut current));
            }
        }
        current.push(ch.to_ascii_lowercase());
    }
    if !current.is_empty() {
        words.push(current);
    }
    words
}

pub(super) fn key_is_credential(key: &str) -> bool {
    if key_is_in(key, &JSON_CREDENTIAL_KEYS) {
        return true;
    }
    let words = split_key_words(key);
    let mut slice = words.as_slice();
    if slice.len() > 2 && slice[slice.len() - 2] == "access" && slice[slice.len() - 1] == "key" {
        slice = &slice[..slice.len() - 2];
    } else if slice.len() > 1
        && let Some(last) = slice.last().map(String::as_str)
        && matches!(last, "accesskey" | "key" | "id" | "value")
    {
        let prev = slice[slice.len() - 2].as_str();
        if !(last == "key" && matches!(prev, "api" | "private")) {
            slice = &slice[..slice.len() - 1];
        }
    }
    let (prefix, is_token_core) = if slice.len() >= 2
        && matches!(
            (
                slice[slice.len() - 2].as_str(),
                slice[slice.len() - 1].as_str()
            ),
            ("api" | "private", "key")
        ) {
        (&slice[..slice.len() - 2], false)
    } else if let Some(last) = slice.last().map(String::as_str)
        && matches!(
            last,
            "password" | "passwd" | "secret" | "token" | "apikey" | "privatekey"
        )
    {
        (&slice[..slice.len() - 1], last == "token")
    } else {
        return false;
    };
    if prefix
        .iter()
        .any(|word| PREDICATE_PREFIXES.contains(&word.as_str()))
    {
        return false;
    }
    !(is_token_core
        && prefix
            .iter()
            .any(|word| NON_CREDENTIAL_TOKEN_PREFIXES.contains(&word.as_str())))
}

/// A copy of `value` that is safe to store or show: the value of an object member with a
/// credential key ([`JSON_CREDENTIAL_KEYS`]) or an identity key (`email`, `user_id`, `username`,
/// `account_id`, `nickname`, `display_name`, in any case or separator style) becomes
/// [`ELIDED`] unless it is an object or array (those are walked); every other string goes
/// through [`redact_secrets`] with `needles`; numbers, booleans and `null` elsewhere are kept.
#[must_use]
pub fn redact_json(value: &serde_json::Value, needles: &[String]) -> serde_json::Value {
    use serde_json::Value;
    match value {
        Value::String(text) => Value::String(redact_secrets(text, needles)),
        Value::Array(items) => Value::Array(
            items
                .iter()
                .map(|item| redact_json(item, needles))
                .collect(),
        ),
        Value::Object(members) => Value::Object(
            members
                .iter()
                .map(|(key, member)| {
                    let sensitive = key_is_credential(key) || key_is_in(key, &JSON_IDENTITY_KEYS);
                    let redacted = match member {
                        Value::Object(_) | Value::Array(_) => redact_json(member, needles),
                        _ if sensitive => Value::String(ELIDED.to_owned()),
                        _ => redact_json(member, needles),
                    };
                    (key.clone(), redacted)
                })
                .collect(),
        ),
        Value::Null | Value::Bool(_) | Value::Number(_) => value.clone(),
    }
}

/// Masks the value of a credential-bearing header ([`is_secret_header_name`]):
/// `Authorization: Bearer x` keeps its scheme, `Set-Cookie: sid=abc; Path=/` keeps the cookie
/// name and attributes, other sensitive headers become [`MASKED_HEADER_VALUE`]. Any other header
/// is returned unchanged.
#[must_use]
pub fn mask_sensitive_header(name: &str, value: &str) -> String {
    let lower = name.trim().to_ascii_lowercase();
    if lower == "set-cookie" {
        return match value.split_once(';') {
            Some((pair, attributes)) => {
                format!("{};{attributes}", mask_cookie_pair(pair))
            }
            None => mask_cookie_pair(value),
        };
    }
    if !is_secret_header_name(&lower) {
        return value.to_owned();
    }
    match value.trim().split_once(' ') {
        Some((scheme, _)) if lower.ends_with("authorization") => {
            format!("{scheme} {MASKED_HEADER_VALUE}")
        }
        _ => MASKED_HEADER_VALUE.to_owned(),
    }
}

/// `name=value` -> `name=[redacted]`; a pair without `=` is masked whole.
fn mask_cookie_pair(pair: &str) -> String {
    match pair.split_once('=') {
        Some((name, _)) => format!("{name}={MASKED_HEADER_VALUE}"),
        None => MASKED_HEADER_VALUE.to_owned(),
    }
}

/// Captured authorization header values keep only their scheme (`Basic ••••••`); scheme-less or
/// `=`-containing values are fully masked with [`REDACTED`].
#[must_use]
pub fn mask_credential_header(value: &str) -> String {
    match value.split_once(' ') {
        Some((scheme, _)) if !scheme.is_empty() && !scheme.contains('=') => {
            format!("{scheme} {REDACTED}")
        }
        _ => REDACTED.to_owned(),
    }
}

/// A sent `Cookie` header with every value masked using [`REDACTED`] and cookie names kept
/// (`a=••••••; b=••••••`), so sent views show which cookies went out without their values.
#[must_use]
pub fn mask_cookie_header(value: &str) -> String {
    value
        .split(';')
        .map(str::trim)
        .filter(|pair| !pair.is_empty())
        .map(|pair| match pair.split_once('=') {
            Some((name, _)) => format!("{}={REDACTED}", name.trim()),
            None => REDACTED.to_owned(),
        })
        .collect::<Vec<_>>()
        .join("; ")
}
