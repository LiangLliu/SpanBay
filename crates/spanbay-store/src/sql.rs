//! SQL helpers shared by every repository module: integer saturating casts, `LIKE`
//! escaping, and JSON / enum conversions.

use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::StorageError;

/// `value` serialized as JSON text for a `*_json` column.
///
/// # Errors
/// [`StorageError::Internal`] when `value` cannot be serialized.
pub(crate) fn json_text<T: Serialize>(value: &T) -> Result<String, StorageError> {
    serde_json::to_string(value).map_err(|error| StorageError::internal(error.to_string()))
}

/// Parses a stored JSON column; `what` names it in the error.
///
/// # Errors
/// [`StorageError::InvalidStoredJson`] when `text` does not parse as `T`.
pub(crate) fn from_json<T: DeserializeOwned>(
    text: &str,
    what: &'static str,
) -> Result<T, StorageError> {
    serde_json::from_str(text).map_err(|source| StorageError::InvalidStoredJson { what, source })
}

/// The serde name of a fieldless `rename_all = "snake_case"` enum variant, as stored in a text
/// column.
///
/// Only meant for such enums: serializing them cannot fail and always yields a string, so the
/// `Err` arm is defensive (it reports a struct-like or numeric value it was never given).
pub(crate) fn enum_variant_name<T: Serialize>(value: &T) -> Result<String, String> {
    match serde_json::to_value(value) {
        Ok(serde_json::Value::String(text)) => Ok(text),
        Ok(other) => Err(format!("{other} is not a plain enum value")),
        Err(error) => Err(error.to_string()),
    }
}

/// The text of a unit enum as stored in a column (`snake_case`, no quotes).
///
/// # Errors
/// [`StorageError::Internal`] for a value that is not a fieldless enum variant.
pub(crate) fn enum_text<T: Serialize>(value: &T) -> Result<String, StorageError> {
    enum_variant_name(value).map_err(StorageError::Internal)
}

/// The variant of a fieldless `snake_case` enum stored as `text`; `None` for an unknown name.
pub(crate) fn enum_from_text<T: DeserializeOwned>(text: &str) -> Option<T> {
    serde_json::from_value(serde_json::Value::String(text.to_owned())).ok()
}

/// A boolean as the `0` / `1` SQLite stores.
pub(crate) fn flag(value: bool) -> i64 {
    i64::from(value)
}

/// A count or size as the signed integer SQLite stores; saturates at `i64::MAX` instead of
/// wrapping.
pub(crate) fn to_i64(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

/// A stored integer as an unsigned count; a negative value reads as `0`.
pub(crate) fn to_u64(value: i64) -> u64 {
    u64::try_from(value).unwrap_or(0)
}

/// A stored integer as a `u32` count; a negative or out-of-range value reads as `0`.
pub(crate) fn to_u32(value: i64) -> u32 {
    u32::try_from(value).unwrap_or(0)
}

/// A length or index as the signed integer SQLite stores; saturates at `i64::MAX`.
pub(crate) fn i64_from_usize(value: usize) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

/// A duration in milliseconds as the signed integer SQLite stores; saturates at `i64::MAX`.
pub(crate) fn i64_from_u128(value: u128) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

/// Escapes `\`, `%` and `_` with a backslash so `text` matches literally inside a `LIKE`
/// pattern written with `ESCAPE '\'`.
pub(crate) fn escape_like(text: &str) -> String {
    text.chars()
        .fold(String::with_capacity(text.len()), |mut out, ch| {
            if matches!(ch, '\\' | '%' | '_') {
                out.push('\\');
            }
            out.push(ch);
            out
        })
}

#[cfg(test)]
mod tests;
