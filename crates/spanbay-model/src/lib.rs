#![forbid(unsafe_code)]

//! The vocabulary every SpanBay crate shares, and the pure rules over it.
//!
//! No I/O, no `tokio`, no `reqwest`, no `rusqlite`: everything here is data plus the
//! functions that transform it. That is what lets the store, the executor, the LLM layer
//! and the app all name the same types without depending on each other.

pub mod agent;
pub mod agent_target;
pub mod ai_request;
pub mod assertion;
pub mod capabilities;
pub mod credentials;
pub mod events;
pub mod factories;
pub mod hierarchy;
pub mod history_filter;
pub mod hub;
pub mod items;
pub mod model_catalog;
pub mod models;
pub mod phase;
pub mod prod_guard;
pub mod runner_item;
pub mod script_result;
pub mod settings;
pub mod stored_setting;
#[cfg(any(test, feature = "test-support"))]
pub mod test_support;
pub mod tokens;
pub mod url_sync;
pub mod validation;
pub mod variables;
pub mod wire;
pub use assertion::{AiResultView, AssertionResult};
pub use events::{EventSink, Sequenced};
pub use hierarchy::{
    CollectionSummary, FolderSummary, RequestSummary, SidebarRequest, URL_SUMMARY_MAX_CHARS,
    WorkspaceTree, effective_auth, folder_chain,
};
pub use history_filter::{HistoryCursor, HistoryFilter, HistoryRunSummary};
pub use items::{Flow, FlowRunResult, FlowRunSummary, MockServer, MockTransactionLog};
pub use models::{
    ApiKeyLocation, Assertion, AuthConfig, Collection, CollectionId, CookieJarEntry,
    CookieJarEntryId, CookieJarExport, CookieJarExportSaveResult, CookieJarImport,
    CookieJarImportOpenFileResult, CookieJarImportResult, EffectiveNetworkConfig, EnvColor,
    Environment, EnvironmentId, EnvironmentVariable, ExecutionHistoryEntry,
    ExecutionHistoryResultKind, Folder, FolderId, FormPart, GlobalProfile, GlobalProfileId,
    HistoryCheckSummary, HistoryEntryId, HistoryOrigin, HistoryOriginRef, HistorySource,
    HttpMethod, KeyValue, NetworkField, NetworkOptions, OAuth2ClientAuth, OAuth2GrantType,
    ProfileProxyMode, ProtocolKind, RawLanguage, Request, RequestBody,
    RequestBodyFileValidationResult, RequestId, TlsCertificate, UnknownHttpMethod, Workspace,
    WorkspaceId,
};
pub use models::{
    HISTORY_BODY_PREVIEW_LIMIT_BYTES, RequestBodyFileValidationStatus, VariableResolutionSource,
};
pub use runner_item::{CollectionRunStatus, CollectionRunSummary, RunnerItem};
pub use script_result::{ConsoleEntry, ConsoleLevel, ScriptError, ScriptTestResult};
pub use settings::{
    Settings, SettingsEvent, SettingsHub, SettingsSection, ToolApproval,
    limits::{
        CAPTURE_MAX_BYTES, CAPTURE_MAX_DAYS, CaptureMode, INLINE_BODY_LIMIT_BYTES,
        LARGE_BODY_PREVIEW_BYTES, LOG_MAX_DAYS, LOG_MAX_ROWS, MAX_STORED_BYTES,
    },
    policy::{SettingsSecret, local_only_fields},
};
pub use stored_setting::StoredSetting;
pub use variables::{
    GLOBAL_NAMESPACE_PREFIX, VariableResolutionError, VariableScopes, contains_global_ref,
    dynamic_variable_names, extract_global_refs, global_scopes, is_single_global_ref,
    resolve_global_template, resolve_global_template_lenient, resolve_template,
    resolve_template_lenient,
};
