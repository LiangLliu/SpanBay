//! Structured response assertions.

use std::borrow::Cow;
use std::cell::OnceCell;
use std::collections::VecDeque;
use std::sync::{Mutex, PoisonError};

use serde_json::Value;
use spanbay_model::assertion::{AiResultView, AssertionResult};
use spanbay_model::models::{Assertion, AssertionOp, AssertionTarget, json_number};

use crate::executor::{ExecutionHeader, ExecutionResult};
use crate::json_schema;

static REGEX_CHECK_CACHE: Mutex<VecDeque<(String, Option<String>)>> = Mutex::new(VecDeque::new());

fn cached_regex_check(pattern: &str) -> Option<String> {
    {
        let mut cache = REGEX_CHECK_CACHE
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(idx) = cache.iter().position(|(p, _)| p == pattern)
            && let Some(entry) = cache.remove(idx)
        {
            let res = entry.1.clone();
            cache.push_back(entry);
            return res;
        }
    }
    let res = spanbay_base::regex::regex_check(pattern);
    let mut cache = REGEX_CHECK_CACHE
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    if cache.len() >= 64 {
        cache.pop_front();
    }
    cache.push_back((pattern.to_owned(), res.clone()));
    res
}

/// Evaluates each assertion against an HTTP execution result, in order. AI kinds fail: they
/// need [`evaluate_assertions_with_ai`].
#[must_use]
pub fn evaluate_assertions(
    assertions: &[Assertion],
    result: &ExecutionResult,
) -> Vec<AssertionResult> {
    evaluate_assertions_with_ai(assertions, result, None)
}

/// Evaluates each assertion in order: HTTP kinds on the raw `result`, AI kinds on `ai`. An AI
/// kind without a view fails with a message that says why; it never passes silently.
#[must_use]
pub fn evaluate_assertions_with_ai(
    assertions: &[Assertion],
    result: &ExecutionResult,
    ai: Option<&AiResultView<'_>>,
) -> Vec<AssertionResult> {
    let parsed_body: OnceCell<Result<Value, String>> = OnceCell::new();
    assertions
        .iter()
        .enumerate()
        .map(|(index, assertion)| {
            let checked = check_assertion(assertion, result, ai, &parsed_body);
            AssertionResult {
                index,
                label: assertion_label(assertion),
                passed: checked.passed,
                message: checked.message,
                expected: checked.expected,
                actual: checked.actual,
            }
        })
        .collect()
}

/// One assertion's outcome. `expected` and `actual` are the two values the step drawer shows
/// side by side; both stay `None` for a check without a value pair (an existence,
/// containment or schema check says what it looked for in `message`).
#[derive(Debug, Default)]
struct Checked {
    passed: bool,
    message: String,
    expected: Option<String>,
    actual: Option<String>,
}

impl Checked {
    /// `passed` with `message`.
    fn of(passed: bool, message: impl Into<String>) -> Self {
        Self {
            passed,
            message: message.into(),
            ..Self::default()
        }
    }

    /// `passed` with `message` and the two values compared.
    fn compared(
        passed: bool,
        message: impl Into<String>,
        expected: impl Into<String>,
        actual: impl Into<String>,
    ) -> Self {
        Self {
            expected: Some(expected.into()),
            actual: Some(actual.into()),
            ..Self::of(passed, message)
        }
    }
}

fn check_assertion(
    assertion: &Assertion,
    result: &ExecutionResult,
    ai: Option<&AiResultView<'_>>,
    parsed_body: &OnceCell<Result<Value, String>>,
) -> Checked {
    match assertion {
        Assertion::StatusEquals { value } => {
            let passed = result.status_code == *value;
            let message = if passed {
                format!("Response status is {value}")
            } else {
                format!("Expected status {value}, got {}", result.status_code)
            };

            Checked::compared(
                passed,
                message,
                value.to_string(),
                result.status_code.to_string(),
            )
        }
        Assertion::StatusIn { values } => {
            let passed = values.contains(&result.status_code);
            let expected = status_list(values);
            let message = if passed {
                format!("Response status {} is in [{expected}]", result.status_code)
            } else {
                format!(
                    "Expected status in [{expected}], got {}",
                    result.status_code
                )
            };

            Checked::compared(
                passed,
                message,
                format!("[{expected}]"),
                result.status_code.to_string(),
            )
        }
        Assertion::HeaderExists { key } => match header_value(&result.headers, key) {
            Some(value) => Checked::of(true, format!("Header {key} is {value}")),
            None => Checked::of(false, format!("Header {key} is missing")),
        },
        Assertion::HeaderEquals { key, value } => {
            match header_value(&result.headers, key).as_deref().map(str::trim) {
                Some(actual) if actual == value.trim() => Checked::compared(
                    true,
                    format!("Header {key} is {actual}"),
                    value.trim(),
                    actual,
                ),
                Some(actual) => Checked::compared(
                    false,
                    format!("Expected header {key} to be {}, got {actual}", value.trim()),
                    value.trim(),
                    actual,
                ),
                None => Checked::of(false, format!("Header {key} is missing")),
            }
        }
        Assertion::JsonPathExists { path } => match lookup_body_json(result, parsed_body, path) {
            Ok(Some(_)) => Checked::of(true, format!("Found JSON path {path}")),
            Ok(None) => Checked::of(false, format!("JSON path {path} was not found")),
            Err(message) => Checked::of(false, message),
        },
        Assertion::JsonPathEquals { path, value } => {
            match lookup_body_json(result, parsed_body, path) {
                Ok(Some(actual)) if actual.as_ref() == value => Checked::compared(
                    true,
                    format!("{path} is {}", display_json(&actual)),
                    display_json(value),
                    display_json(&actual),
                ),
                Ok(Some(actual)) => Checked::compared(
                    false,
                    format!(
                        "Expected {path} to be {}, got {}",
                        display_json(value),
                        display_json(&actual)
                    ),
                    display_json(value),
                    display_json(&actual),
                ),
                Ok(None) => Checked::of(false, format!("JSON path {path} was not found")),
                Err(message) => Checked::of(false, message),
            }
        }
        Assertion::BodyContains { value } => {
            let passed = result.body_text.contains(value.as_str());
            let message = if passed {
                format!("Body contains {value:?}")
            } else {
                format!("Body does not contain {value:?}")
            };

            Checked::of(passed, message)
        }
        Assertion::ResponseTimeLessThanMs { value } => {
            let passed = result.elapsed_ms < u128::from(*value);
            let message = if passed {
                format!("Response completed in {} ms", result.elapsed_ms)
            } else {
                format!("Expected under {value} ms, took {} ms", result.elapsed_ms)
            };

            Checked::compared(
                passed,
                message,
                format!("< {value} ms"),
                format!("{} ms", result.elapsed_ms),
            )
        }
        Assertion::BodySizeLessThanBytes { value } => {
            let size = body_size(result);
            let passed = size < *value;
            let message = if passed {
                format!("Response body is {size} bytes")
            } else {
                format!("Expected under {value} bytes, got {size} bytes")
            };

            Checked::compared(
                passed,
                message,
                format!("< {value} bytes"),
                format!("{size} bytes"),
            )
        }
        Assertion::Check { target, op, value } => {
            check_target(target, *op, value, result, parsed_body)
        }
        Assertion::JsonSchemaValid { schema, path } => {
            let instance: Cow<'_, Value> = match path {
                Some(path) => match lookup_body_json(result, parsed_body, path) {
                    Ok(Some(found)) => found,
                    Ok(None) => {
                        return Checked::of(false, format!("JSON path {path} was not found"));
                    }
                    Err(message) => return Checked::of(false, message),
                },
                None => match parse_body_json(result, parsed_body) {
                    Ok(body) => Cow::Borrowed(body),
                    Err(message) => return Checked::of(false, message.clone()),
                },
            };
            match json_schema::validate_document(schema, &instance) {
                Ok(()) => Checked::of(true, "The JSON matches the schema"),
                Err(message) => Checked::of(false, message),
            }
        }
        Assertion::AiReplyContains { value } => with_view(ai, |view| {
            if view.reply.contains(value.as_str()) {
                Checked::of(true, format!("Reply contains {value:?}"))
            } else {
                Checked::of(
                    false,
                    format!(
                        "Reply does not contain {value:?}; reply was {}",
                        preview(view.reply)
                    ),
                )
            }
        }),
        Assertion::AiReplyMatches { pattern } => with_view(ai, |view| {
            if let Some(problem) = cached_regex_check(pattern) {
                Checked::of(
                    false,
                    format!("Pattern {pattern:?} cannot be used: {problem}"),
                )
            } else if spanbay_base::regex::is_match(pattern, view.reply, false) {
                Checked::of(true, format!("Reply matches {pattern:?}"))
            } else {
                Checked::of(
                    false,
                    format!(
                        "Reply does not match {pattern:?}; reply was {}",
                        preview(view.reply)
                    ),
                )
            }
        }),
        Assertion::AiJsonSchemaValid { schema } => {
            with_view(ai, |view| {
                match serde_json::from_str::<serde_json::Value>(view.reply.trim()) {
                    Err(error) => Checked::of(
                        false,
                        format!(
                            "Reply is not valid JSON ({error}); reply was {}",
                            preview(view.reply)
                        ),
                    ),
                    Ok(reply) => match json_schema::validate(schema, &reply) {
                        Ok(()) => Checked::of(true, "Reply is valid JSON and matches the schema"),
                        Err(message) => Checked::of(false, message),
                    },
                }
            })
        }
        Assertion::AiTtftLessThanMs { value } => with_view(ai, |view| match view.ttft_ms {
            Some(ttft) if ttft < *value => Checked::compared(
                true,
                format!("First token after {ttft} ms"),
                format!("< {value} ms"),
                format!("{ttft} ms"),
            ),
            Some(ttft) => Checked::compared(
                false,
                format!("Expected first token under {value} ms, took {ttft} ms"),
                format!("< {value} ms"),
                format!("{ttft} ms"),
            ),
            None => Checked::of(
                false,
                "No first token was received, so TTFT is unknown".to_owned(),
            ),
        }),
        Assertion::AiTokensLessThan { value } => with_view(ai, |view| {
            if view.input_tokens.is_none() && view.output_tokens.is_none() {
                return Checked::of(false, "The response reported no token usage".to_owned());
            }
            let total = view.input_tokens.unwrap_or(0) + view.output_tokens.unwrap_or(0);
            if total < *value {
                Checked::compared(
                    true,
                    format!("Used {total} tokens"),
                    format!("< {value}"),
                    total.to_string(),
                )
            } else {
                Checked::compared(
                    false,
                    format!("Expected under {value} tokens, used {total}"),
                    format!("< {value}"),
                    total.to_string(),
                )
            }
        }),
        Assertion::AiNoError {} => with_view(ai, |view| {
            if view.status >= 400 {
                Checked::of(false, format!("Response status is {}", view.status))
            } else if let Some(error) = view.error {
                Checked::of(false, format!("The stream reported an error: {error}"))
            } else if view.finish_reason == Some("error") {
                Checked::of(false, "The finish reason is \"error\"".to_owned())
            } else {
                Checked::of(true, "No error".to_owned())
            }
        }),
    }
}

/// Runs an AI check, or fails when the request produced no AI result (an HTTP request).
fn with_view(
    ai: Option<&AiResultView<'_>>,
    check: impl FnOnce(&AiResultView<'_>) -> Checked,
) -> Checked {
    ai.map_or_else(
        || {
            Checked::of(
                false,
                "This assertion needs an AI API request; there is no AI response to check"
                    .to_owned(),
            )
        },
        check,
    )
}

/// The first 200 characters of `text`, quoted.
fn preview(text: &str) -> String {
    match text.char_indices().nth(200) {
        Some((end, _)) => format!("{:?}", format!("{}…", &text[..end])),
        None => format!("{text:?}"),
    }
}

fn assertion_label(assertion: &Assertion) -> String {
    match assertion {
        Assertion::StatusEquals { value } => format!("Status is {value}"),
        Assertion::StatusIn { values } => format!("Status in [{}]", status_list(values)),
        Assertion::HeaderExists { key } => format!("Header {key} exists"),
        Assertion::HeaderEquals { key, value } => format!("Header {key} equals {value}"),
        Assertion::JsonPathExists { path } => format!("JSON {path} exists"),
        Assertion::JsonPathEquals { path, value } => {
            format!("JSON {path} equals {}", display_json(value))
        }
        Assertion::BodyContains { value } => format!("Body contains {value:?}"),
        Assertion::ResponseTimeLessThanMs { value } => {
            format!("Response time under {value} ms")
        }
        Assertion::BodySizeLessThanBytes { value } => {
            format!("Body size under {value} bytes")
        }
        Assertion::AiReplyContains { value } => format!("Reply contains {value:?}"),
        Assertion::AiReplyMatches { pattern } => format!("Reply matches {pattern:?}"),
        Assertion::AiJsonSchemaValid { .. } => "Reply is valid JSON for the schema".to_owned(),
        Assertion::AiTtftLessThanMs { value } => format!("TTFT under {value} ms"),
        Assertion::AiTokensLessThan { value } => format!("Tokens under {value}"),
        Assertion::AiNoError {} => "No error".to_owned(),
        Assertion::Check { target, op, value } => match op {
            AssertionOp::Exists | AssertionOp::NotExists => {
                format!("{} {}", target_label(target), op_phrase(*op))
            }
            op => format!(
                "{} {} {}",
                target_label(target),
                op_phrase(*op),
                display_json(value)
            ),
        },
        Assertion::JsonSchemaValid {
            path: Some(path), ..
        } => {
            format!("JSON {path} matches the schema")
        }
        Assertion::JsonSchemaValid { path: None, .. } => "Body matches the JSON schema".to_owned(),
    }
}

/// The body size an assertion reads: the full size when the result knows it (a save-to-file
/// send, a declared length the cap cut), else the captured size.
fn body_size(result: &ExecutionResult) -> u64 {
    result
        .body_total_bytes
        .unwrap_or(result.body_size_bytes as u64)
}

fn target_label(target: &AssertionTarget) -> String {
    match target {
        AssertionTarget::Status => "Status".to_owned(),
        AssertionTarget::Header { name } => format!("Header {name}"),
        AssertionTarget::JsonPath { path } => format!("JSON {path}"),
        AssertionTarget::Body => "Body".to_owned(),
        AssertionTarget::ResponseTimeMs => "Response time (ms)".to_owned(),
        AssertionTarget::BodySizeBytes => "Body size (bytes)".to_owned(),
    }
}

const fn op_phrase(op: AssertionOp) -> &'static str {
    match op {
        AssertionOp::Equals => "equals",
        AssertionOp::NotEquals => "does not equal",
        AssertionOp::Exists => "exists",
        AssertionOp::NotExists => "does not exist",
        AssertionOp::Contains => "contains",
        AssertionOp::NotContains => "does not contain",
        AssertionOp::GreaterThan => "is greater than",
        AssertionOp::GreaterOrEqual => "is at least",
        AssertionOp::LessThan => "is less than",
        AssertionOp::LessOrEqual => "is at most",
        AssertionOp::Matches => "matches",
        AssertionOp::NotMatches => "does not match",
        AssertionOp::IsType => "is of type",
    }
}

enum TargetValue<'a> {
    Body(&'a str),
    Json(Cow<'a, Value>),
}

impl TargetValue<'_> {
    fn display(&self) -> Cow<'_, str> {
        match self {
            Self::Body(text) => Cow::Borrowed(text),
            Self::Json(value) => match value.as_ref() {
                Value::String(text) => Cow::Borrowed(text),
                other => Cow::Owned(other.to_string()),
            },
        }
    }

    fn compare(&self, op: AssertionOp, expected: &Value) -> Result<bool, String> {
        match self {
            Self::Body(text) => compare_body(op, text, expected),
            Self::Json(value) => compare(op, value, expected),
        }
    }
}

/// The value `target` reads from `result`: `None` when it is absent (a missing header or JSON
/// path), `Err` when it cannot be read (the body is not JSON, the path is malformed).
fn target_value<'a>(
    target: &AssertionTarget,
    result: &'a ExecutionResult,
    parsed_body: &'a OnceCell<Result<Value, String>>,
) -> Result<Option<TargetValue<'a>>, String> {
    Ok(match target {
        AssertionTarget::Status => Some(TargetValue::Json(Cow::Owned(Value::from(
            result.status_code,
        )))),
        AssertionTarget::Header { name } => header_value(&result.headers, name)
            .map(|v| TargetValue::Json(Cow::Owned(Value::String(v)))),
        AssertionTarget::JsonPath { path } => {
            lookup_body_json(result, parsed_body, path)?.map(TargetValue::Json)
        }
        AssertionTarget::Body => Some(TargetValue::Body(&result.body_text)),
        AssertionTarget::ResponseTimeMs => Some(TargetValue::Json(Cow::Owned(Value::from(
            u64::try_from(result.elapsed_ms).unwrap_or(u64::MAX),
        )))),
        AssertionTarget::BodySizeBytes => Some(TargetValue::Json(Cow::Owned(Value::from(
            body_size(result),
        )))),
    })
}

/// Evaluates one `Check`: presence on its own, every other operator on a present value.
fn check_target(
    target: &AssertionTarget,
    op: AssertionOp,
    expected: &Value,
    result: &ExecutionResult,
    parsed_body: &OnceCell<Result<Value, String>>,
) -> Checked {
    let label = target_label(target);
    let actual = match target_value(target, result, parsed_body) {
        Ok(actual) => actual,
        Err(message) => return Checked::of(false, message),
    };
    match (op, actual) {
        (AssertionOp::Exists, Some(actual)) => {
            Checked::of(true, format!("{label} is {}", actual.display()))
        }
        (AssertionOp::Exists, None) => Checked::of(false, format!("{label} is missing")),
        (AssertionOp::NotExists, None) => Checked::of(true, format!("{label} is absent")),
        (AssertionOp::NotExists, Some(actual)) => Checked::of(
            false,
            format!("Expected {label} to be absent, got {}", actual.display()),
        ),
        (_, None) => Checked::of(false, format!("{label} is missing")),
        (op, Some(actual)) => match actual.compare(op, expected) {
            Ok(passed) => {
                let (expected, actual) = (display_json(expected), actual.display().into_owned());
                let phrase = op_phrase(op);
                let message = if passed {
                    format!("{label} {phrase} {expected}")
                } else {
                    format!("Expected {label} {phrase} {expected}, got {actual}")
                };
                Checked::compared(passed, message, format!("{phrase} {expected}"), actual)
            }
            Err(message) => Checked::of(false, message),
        },
    }
}

fn compare_body(op: AssertionOp, actual: &str, expected: &Value) -> Result<bool, String> {
    let numeric = || actual.trim().parse::<f64>().ok().filter(|n| n.is_finite());
    Ok(match op {
        AssertionOp::Equals | AssertionOp::NotEquals => {
            let equal = match expected {
                Value::String(text) => actual == text,
                Value::Number(_) => {
                    matches!((numeric(), json_number(expected)), (Some(a), Some(b)) if a == b)
                }
                Value::Bool(flag) => actual.trim() == if *flag { "true" } else { "false" },
                _ => false,
            };
            equal == (op == AssertionOp::Equals)
        }
        AssertionOp::Contains | AssertionOp::NotContains => {
            let found = actual.contains(&display_json(expected));
            found == (op == AssertionOp::Contains)
        }
        AssertionOp::GreaterThan
        | AssertionOp::GreaterOrEqual
        | AssertionOp::LessThan
        | AssertionOp::LessOrEqual => {
            let left = numeric().ok_or_else(|| format!("{actual} is not a number"))?;
            let right = json_number(expected).ok_or_else(|| {
                format!(
                    "The expected value {} is not a number",
                    display_json(expected)
                )
            })?;
            match op {
                AssertionOp::GreaterThan => left > right,
                AssertionOp::GreaterOrEqual => left >= right,
                AssertionOp::LessThan => left < right,
                _ => left <= right,
            }
        }
        AssertionOp::Matches | AssertionOp::NotMatches => {
            let pattern = expected
                .as_str()
                .ok_or_else(|| "The pattern must be text".to_owned())?;
            if let Some(problem) = cached_regex_check(pattern) {
                return Err(format!("Pattern {pattern:?} cannot be used: {problem}"));
            }
            spanbay_base::regex::is_match(pattern, actual, false) == (op == AssertionOp::Matches)
        }
        AssertionOp::IsType => expected
            .as_str()
            .map(|name| name == "string")
            .ok_or_else(|| "The type name must be text".to_owned())?,
        AssertionOp::Exists => true,
        AssertionOp::NotExists => false,
    })
}

/// Whether `actual` satisfies `op` against `expected`; `Err` when the two cannot be compared
/// that way (a non-number under an ordering, an unusable pattern).
fn compare(op: AssertionOp, actual: &Value, expected: &Value) -> Result<bool, String> {
    Ok(match op {
        AssertionOp::Equals => loose_equals(actual, expected),
        AssertionOp::NotEquals => !loose_equals(actual, expected),
        AssertionOp::Contains => contains(actual, expected),
        AssertionOp::NotContains => !contains(actual, expected),
        AssertionOp::GreaterThan
        | AssertionOp::GreaterOrEqual
        | AssertionOp::LessThan
        | AssertionOp::LessOrEqual => {
            let Some(left) = json_number(actual) else {
                return Err(format!("{} is not a number", display_json(actual)));
            };
            let Some(right) = json_number(expected) else {
                return Err(format!(
                    "The expected value {} is not a number",
                    display_json(expected)
                ));
            };
            match op {
                AssertionOp::GreaterThan => left > right,
                AssertionOp::GreaterOrEqual => left >= right,
                AssertionOp::LessThan => left < right,
                _ => left <= right,
            }
        }
        AssertionOp::Matches | AssertionOp::NotMatches => {
            let Some(pattern) = expected.as_str() else {
                return Err("The pattern must be text".to_owned());
            };
            if let Some(problem) = cached_regex_check(pattern) {
                return Err(format!("Pattern {pattern:?} cannot be used: {problem}"));
            }
            let found = match actual {
                Value::String(text) => spanbay_base::regex::is_match(pattern, text, false),
                other => spanbay_base::regex::is_match(pattern, &other.to_string(), false),
            };
            found == (op == AssertionOp::Matches)
        }
        AssertionOp::IsType => match expected.as_str() {
            Some(name) => is_type(actual, name),
            None => return Err("The type name must be text".to_owned()),
        },
        AssertionOp::Exists => true,
        AssertionOp::NotExists => false,
    })
}

/// JSON equality that also reads a number written as text (`"200"` equals `200`, `1` equals
/// `1.0`) and a boolean written as text; header and body values are always text.
fn loose_equals(actual: &Value, expected: &Value) -> bool {
    if actual == expected {
        return true;
    }
    match (actual, expected) {
        (Value::Number(_), _) | (_, Value::Number(_)) => {
            matches!((json_number(actual), json_number(expected)), (Some(a), Some(b)) if a == b)
        }
        (Value::String(text), Value::Bool(flag)) | (Value::Bool(flag), Value::String(text)) => {
            text.trim() == flag.to_string()
        }
        _ => false,
    }
}

/// Text contains the expected text, an array holds an equal element, an object has the key.
fn contains(actual: &Value, expected: &Value) -> bool {
    match actual {
        Value::String(text) => text.contains(display_json(expected).as_str()),
        Value::Array(items) => items.iter().any(|item| loose_equals(item, expected)),
        Value::Object(members) => expected
            .as_str()
            .is_some_and(|key| members.contains_key(key)),
        other => display_json(other).contains(display_json(expected).as_str()),
    }
}

/// Whether `value` is of the JSON type `name` (`integer`: a number without a fraction).
fn is_type(value: &Value, name: &str) -> bool {
    match name {
        "string" => value.is_string(),
        "number" => value.is_number(),
        "integer" => {
            value.is_i64() || value.is_u64() || value.as_f64().is_some_and(|n| n.fract() == 0.0)
        }
        "boolean" => value.is_boolean(),
        "array" => value.is_array(),
        "object" => value.is_object(),
        "null" => value.is_null(),
        _ => false,
    }
}

fn status_list(values: &[u16]) -> String {
    values
        .iter()
        .map(u16::to_string)
        .collect::<Vec<_>>()
        .join(", ")
}

fn display_json(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

fn header_value(headers: &[ExecutionHeader], key: &str) -> Option<String> {
    let values = headers
        .iter()
        .filter(|header| header.key.eq_ignore_ascii_case(key))
        .map(|header| header.value.trim())
        .collect::<Vec<_>>();

    if values.is_empty() {
        None
    } else {
        Some(values.join(", "))
    }
}

fn parse_body_json<'a>(
    result: &ExecutionResult,
    parsed_body: &'a OnceCell<Result<Value, String>>,
) -> &'a Result<Value, String> {
    parsed_body.get_or_init(|| {
        serde_json::from_str::<serde_json::Value>(&result.body_text)
            .map_err(|error| format!("Response body is not valid JSON: {error}"))
    })
}

fn lookup_body_json<'a>(
    result: &ExecutionResult,
    parsed_body: &'a OnceCell<Result<Value, String>>,
    path: &str,
) -> Result<Option<Cow<'a, serde_json::Value>>, String> {
    let body = match parse_body_json(result, parsed_body) {
        Ok(body) => body,
        Err(message) => return Err(message.clone()),
    };

    spanbay_response::response_viewer::json_path_value(body, path)
        .map_err(|message| format!("JSON path {path} is not valid: {message}"))
}

#[cfg(test)]
mod tests;
