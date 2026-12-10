//! The one error type of the store, the placement fault classes it carries, and its single
//! conversion into the shared [`AppError`] (the orphan rule keeps that impl in this crate).

use thiserror::Error;

use spanbay_base::error::{AppError, ErrorCode, io_code};
use spanbay_model::validation::WorkspaceError;

/// Why a folder move or request placement was rejected, so callers can pick an error class.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlacementFault {
    /// The request is malformed (cycle, duplicate id, wrong shape).
    Invalid,
    /// A referenced collection, folder or parent does not exist.
    NotFound,
    /// The target belongs to a different workspace or collection.
    Conflict,
}

/// Failure raised by a store function.
#[derive(Debug, Error)]
pub enum StorageError {
    #[error("sqlite storage error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("workspace data error: {0}")]
    Workspace(#[from] WorkspaceError),
    #[error("json storage error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("storage file error: {0}")]
    Io(#[from] std::io::Error),
    /// A coded domain error passes through untouched (`NameTaken`, `HostChangeNeedsConfirm`,
    /// `KeyStoreUnavailable`, a confirmation request, a domain validation). Boxed so the error
    /// stays small (`clippy::result_large_err`).
    #[error(transparent)]
    App(Box<AppError>),
    /// The input breaks a repository rule (a bad name, a full list, an unknown source).
    #[error("{0}")]
    Validation(String),
    /// A referenced row does not exist.
    #[error("{0}")]
    NotFound(String),
    /// The write conflicts with the stored state (a duplicate id, a version that moved on).
    #[error("{0}")]
    Conflict(String),
    /// A state the store itself should never reach (a row vanished inside its transaction).
    #[error("{0}")]
    Internal(String),
    #[error(
        "the database was created by a different SpanBay build (schema {version}) and this build has no migration for it; keep a copy of the database and its .secrets file, move both out of the data folder (or point SPANBAY_DATA_DIR at an empty folder) and start again"
    )]
    UnsupportedSchemaVersion { version: i64 },
    #[error("invalid stored variable {key} in environment {environment_id}: {reason}")]
    InvalidStoredVariable {
        environment_id: String,
        key: String,
        reason: &'static str,
    },
    #[error("invalid request protocol stored for request {request_id}: {protocol}")]
    InvalidProtocol {
        request_id: String,
        protocol: String,
    },
    #[error("invalid HTTP method stored for request {request_id}: {method}")]
    InvalidHttpMethod { request_id: String, method: String },
    #[error(
        "invalid execution history result kind stored for entry {history_entry_id}: {result_kind}"
    )]
    InvalidExecutionHistoryResultKind {
        history_entry_id: String,
        result_kind: String,
    },
    #[error("invalid folder move: {reason}")]
    InvalidFolderMove {
        reason: String,
        fault: PlacementFault,
    },
    #[error("invalid request placement: {reason}")]
    InvalidRequestPlacement {
        reason: String,
        fault: PlacementFault,
    },
    #[error(
        "tab session for workspace {workspace_id} is {size_bytes} bytes, over the {limit_bytes} byte limit"
    )]
    TabSessionTooLarge {
        workspace_id: String,
        size_bytes: usize,
        limit_bytes: usize,
    },
    #[error("invalid stored value for {table}.{column}: {value}")]
    InvalidStoredValue {
        table: &'static str,
        column: &'static str,
        value: String,
    },
    #[error("stored {what} is invalid: {source}")]
    InvalidStoredJson {
        what: &'static str,
        source: serde_json::Error,
    },
    #[error("{kind} {id} belongs to another workspace")]
    ItemWorkspaceMismatch { kind: &'static str, id: String },
    /// An agent-store call whose arguments cannot be stored (a malformed rule, a tool turn
    /// without tool calls, a message id of another session).
    #[error("invalid agent data: {reason}")]
    InvalidAgentData { reason: String },
    /// A feature that needs the on-disk database ran on an in-memory store.
    #[error("{needs} needs the on-disk database; this store is in memory")]
    MemoryDatabase { needs: &'static str },
    /// This thread borrowed the connection of a single-connection handle while already holding
    /// it: waiting would deadlock, so the second borrow fails.
    #[error("this thread already holds the database connection")]
    NestedBorrow,
    /// A write started inside a read snapshot, which could not be upgraded safely.
    #[error("a write was started inside a read transaction")]
    WriteInReadTransaction,
}

impl From<AppError> for StorageError {
    fn from(error: AppError) -> Self {
        Self::App(Box::new(error))
    }
}

impl StorageError {
    pub(crate) fn validation(message: impl Into<String>) -> Self {
        Self::Validation(message.into())
    }

    pub(crate) fn not_found(message: impl Into<String>) -> Self {
        Self::NotFound(message.into())
    }

    pub(crate) fn conflict(message: impl Into<String>) -> Self {
        Self::Conflict(message.into())
    }

    pub(crate) fn internal(message: impl Into<String>) -> Self {
        Self::Internal(message.into())
    }

    /// Whether SQLite rejected the write with a constraint violation (unique, foreign key, check,
    /// not null), so a caller can report a racing duplicate as its own error.
    #[must_use]
    pub fn is_constraint_violation(&self) -> bool {
        matches!(
            self,
            Self::Sqlite(rusqlite::Error::SqliteFailure(failure, _))
                if failure.code == rusqlite::ErrorCode::ConstraintViolation
        )
    }
}

/// The [`ErrorCode`] of an SQLite failure a UI explains on its own (a busy writer, a full disk,
/// a refused file); the rest stay generic database errors.
fn sqlite_code(error: &rusqlite::Error) -> Option<ErrorCode> {
    use rusqlite::ErrorCode as Sqlite;
    match error.sqlite_error_code()? {
        Sqlite::DatabaseBusy | Sqlite::DatabaseLocked => Some(ErrorCode::DatabaseBusy),
        Sqlite::DiskFull => Some(ErrorCode::DiskFull),
        Sqlite::ReadOnly | Sqlite::PermissionDenied => Some(ErrorCode::PermissionDenied),
        _ => None,
    }
}

impl From<StorageError> for AppError {
    fn from(error: StorageError) -> Self {
        let message = error.to_string();
        // Every variant is listed so a new one has to pick its error class.
        match error {
            StorageError::App(inner) => *inner,
            StorageError::Validation(_)
            | StorageError::TabSessionTooLarge { .. }
            | StorageError::InvalidAgentData { .. } => Self::validation(message),
            StorageError::NotFound(_) => Self::not_found(message),
            StorageError::Conflict(_) | StorageError::ItemWorkspaceMismatch { .. } => {
                Self::conflict(message)
            }
            StorageError::Internal(_)
            | StorageError::NestedBorrow
            | StorageError::WriteInReadTransaction => Self::internal(message),
            StorageError::Workspace(inner) => inner.into(),
            StorageError::Io(inner) => match io_code(inner.kind()) {
                Some(code) => Self::io(message).coded(code, None),
                None => Self::io(message),
            },
            StorageError::Sqlite(inner) => match sqlite_code(&inner) {
                Some(code) => Self::database(message).coded(code, None),
                None => Self::database(message),
            },
            StorageError::UnsupportedSchemaVersion { .. } | StorageError::MemoryDatabase { .. } => {
                Self::unsupported(message)
            }
            StorageError::InvalidFolderMove { fault, .. }
            | StorageError::InvalidRequestPlacement { fault, .. } => match fault {
                PlacementFault::Invalid => Self::validation(message),
                PlacementFault::NotFound => Self::not_found(message),
                PlacementFault::Conflict => Self::conflict(message),
            },
            StorageError::Json(_)
            | StorageError::InvalidStoredJson { .. }
            | StorageError::InvalidStoredVariable { .. }
            | StorageError::InvalidProtocol { .. }
            | StorageError::InvalidHttpMethod { .. }
            | StorageError::InvalidExecutionHistoryResultKind { .. }
            | StorageError::InvalidStoredValue { .. } => Self::database(message),
        }
    }
}

#[cfg(test)]
mod tests;
