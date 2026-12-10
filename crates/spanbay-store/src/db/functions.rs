//! SQL functions every connection registers: the Unicode case folding history search uses
//! (decisions §73).

use rusqlite::Connection;

use crate::StorageError;

/// Registers Unicode folding for history metadata that is not already handled by SQLite LIKE.
/// ASCII and `NULL` return `NULL`, avoiding a temporary lowercase allocation for common rows.
///
/// # Errors
/// [`StorageError::Sqlite`] when SQLite refuses the registration.
pub(super) fn register(connection: &Connection) -> Result<(), StorageError> {
    use rusqlite::functions::FunctionFlags;
    use rusqlite::types::ValueRef;
    connection.create_scalar_function(
        "pd_unicode_casefold",
        1,
        FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
        |context| {
            Ok(match context.get_raw(0) {
                ValueRef::Text(text) if !text.is_ascii() => {
                    Some(std::str::from_utf8(text).map_or_else(
                        |_| String::from_utf8_lossy(text).to_lowercase(),
                        str::to_lowercase,
                    ))
                }
                _ => None,
            })
        },
    )?;
    Ok(())
}
