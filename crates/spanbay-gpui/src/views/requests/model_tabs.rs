//! Per-tab state containers (`RequestTabState`, `RunnerTabState`,
//! `ContainerSettingsTabState`, `OpenTab`) and modal specs for `RequestsView`.

use gpui_kit::SharedString;
use spanbay_desktop::core::agent::dto::ContextRef;
use spanbay_desktop::core::app::EffectiveAuth;
use spanbay_desktop::core::executor::ExecutionResult;
use spanbay_desktop::core::llm::ai_run::AiResultDto;
use spanbay_desktop::core::llm::capture_record::CapturedFrame;
use spanbay_desktop::core::model::ai_request::RequestMode;
use spanbay_desktop::core::model::script_result::ConsoleLevel;
use spanbay_desktop::core::model::{AuthConfig, Request, RequestBodyFileValidationResult};
use spanbay_desktop::core::response_viewer::ResponseBodyFormat;
use spanbay_desktop::core::{
    app::{
        AiCompareEstimateDto, AiCompareResultDto, AiCompareRow, EnvironmentVariableDto,
        RunnerResult, SaveRequestInput, TokenInfoDto,
    },
    model::runner_item::RunnerItem,
};
use spanbay_desktop::i18n::Tr;
use spanbay_desktop::state::SettingsSection;
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use super::model::{
    AiEdTab, AiRespTab, HttpEdTab, HttpRespTab, ScriptSubTab, parse_ai_builder_from_request,
};

static NEXT_DRAFT_VERSION: AtomicU64 = AtomicU64::new(1);

/// Structured message card for the AI API request builder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AiMessageDraft {
    pub role: String,
    pub content: String,
}

/// Structured sampling & logging parameters for the AI API request builder.
#[derive(Debug, Clone, PartialEq)]
pub struct AiParamsDraft {
    pub temperature: String,
    pub max_tokens: String,
    pub top_p: String,
    pub stream: bool,
    pub reasoning_effort: String,
    pub keep_exchange: bool,
}

impl Default for AiParamsDraft {
    fn default() -> Self {
        Self {
            temperature: "0.2".into(),
            max_tokens: "1024".into(),
            top_p: String::new(),
            stream: true,
            reasoning_effort: String::new(),
            keep_exchange: true,
        }
    }
}

/// Structured failure card shown inside a request tab when sending fails or stops before response.
#[derive(Debug, Clone)]
pub struct RequestFailureInfo {
    pub kind_label: String,
    pub message: String,
    pub attempt_count: Option<u32>,
    pub connect_phase: Option<bool>,
    pub unresolved_keys: Vec<String>,
    pub history_unsaved: bool,
    pub is_cancelled: bool,
}

/// Complete isolated state of one open request tab (HTTP / GraphQL / AI API).
#[derive(Debug, Clone)]
pub struct RequestTabState {
    pub tab_id: String,
    pub saved_request_id: Option<String>,
    pub draft: Request,
    pub(super) draft_version: u64,
    pub saved_snapshot: Option<Request>,
    pub revision: Option<String>,
    pub dirty: bool,
    pub http_ed_tab: HttpEdTab,
    pub http_resp_tab: HttpRespTab,
    pub ai_ed_tab: AiEdTab,
    pub ai_resp_tab: AiRespTab,
    pub script_sub: ScriptSubTab,
    pub docs_preview: bool,
    pub expanded_example_idx: Option<usize>,
    pub ai_messages: Vec<AiMessageDraft>,
    pub ai_params: AiParamsDraft,
    pub ai_tools_json: String,
    pub effective_auth: Option<EffectiveAuth>,
    pub binary_validation: Option<RequestBodyFileValidationResult>,
    pub oauth_token_info: Option<TokenInfoDto>,
    pub oauth_busy: bool,
    pub sending: bool,
    /// A save for this tab is in flight.
    pub saving: bool,
    /// "Save and close": close once the in-flight save succeeds and leaves nothing unsaved.
    pub close_after_save: bool,
    /// Body/method GraphQL could not carry, restored when switching back to HTTP.
    pub http_body_stash: super::model::HttpBodyStash,
    pub cancel_token: Option<String>,
    pub last_http: Option<ExecutionResult>,
    pub last_http_at_ms: Option<i64>,
    pub http_pretty: bool,
    pub http_soft_wrap: bool,
    pub http_format: ResponseBodyFormat,
    pub http_formatted_text: Option<SharedString>,
    pub http_jsonpath_query: String,
    pub http_jsonpath_result: Option<(bool, SharedString, String)>,
    pub last_ai: Option<AiResultDto>,
    pub ai_live_frames: Vec<CapturedFrame>,
    pub ai_selected_frame: Option<usize>,
    pub ai_reasoning_open: bool,
    pub ai_compare_result: Option<AiCompareResultDto>,
    pub ai_compare_live_rows: Vec<AiCompareRow>,
    pub ai_compare_running: bool,
    pub failure: Option<RequestFailureInfo>,
}

impl RequestTabState {
    #[must_use]
    pub fn from_request(tab_id: String, req: Request, saved: bool) -> Self {
        let (ai_messages, ai_params, ai_tools_json) = parse_ai_builder_from_request(&req);
        let revision = req.revision.clone();
        let saved_request_id = saved.then(|| req.id.as_str().to_owned());
        let saved_snapshot = saved.then(|| req.clone());
        Self {
            tab_id,
            saved_request_id,
            draft: req,
            draft_version: NEXT_DRAFT_VERSION.fetch_add(1, Ordering::Relaxed),
            saved_snapshot,
            revision,
            dirty: !saved,
            http_ed_tab: HttpEdTab::Params,
            http_resp_tab: HttpRespTab::Body,
            ai_ed_tab: AiEdTab::Messages,
            ai_resp_tab: AiRespTab::Merged,
            script_sub: ScriptSubTab::Post,
            docs_preview: false,
            expanded_example_idx: None,
            ai_messages,
            ai_params,
            ai_tools_json,
            effective_auth: None,
            binary_validation: None,
            oauth_token_info: None,
            oauth_busy: false,
            sending: false,
            saving: false,
            close_after_save: false,
            http_body_stash: None,
            cancel_token: None,
            last_http: None,
            last_http_at_ms: None,
            http_pretty: true,
            http_soft_wrap: true,
            http_format: ResponseBodyFormat::Json,
            http_formatted_text: None,
            http_jsonpath_query: String::new(),
            http_jsonpath_result: None,
            last_ai: None,
            ai_live_frames: Vec::new(),
            ai_selected_frame: None,
            ai_reasoning_open: false,
            ai_compare_result: None,
            ai_compare_live_rows: Vec::new(),
            ai_compare_running: false,
            failure: None,
        }
    }

    /// Applies a finished save. Edits made to the draft while the save was in flight (`draft` no
    /// longer equals `sent`) are kept on top of the saved identity instead of being overwritten.
    pub fn apply_saved(&mut self, sent: &Request, saved: &Request) {
        self.saved_request_id = Some(saved.id.as_str().to_owned());
        self.revision = saved.revision.clone();
        self.saved_snapshot = Some(saved.clone());
        if self.draft == *sent {
            self.draft = saved.clone();
        } else {
            self.draft.id = saved.id.clone();
            self.draft.workspace_id = saved.workspace_id.clone();
            self.draft.revision = saved.revision.clone();
        }
        self.recompute_dirty();
    }

    pub(super) fn touch_draft(&mut self) {
        self.draft_version = NEXT_DRAFT_VERSION.fetch_add(1, Ordering::Relaxed);
    }

    /// Recomputes `dirty` against `saved_snapshot`.
    pub fn recompute_dirty(&mut self) {
        self.dirty = match &self.saved_snapshot {
            None => true,
            Some(snap) => {
                snap.method != self.draft.method
                    || snap.protocol != self.draft.protocol
                    || snap.mode != self.draft.mode
                    || snap.name != self.draft.name
                    || snap.url != self.draft.url
                    || snap.query_params.len() != self.draft.query_params.len()
                    || snap.path_variables.len() != self.draft.path_variables.len()
                    || snap.headers.len() != self.draft.headers.len()
                    || snap.assertions.len() != self.draft.assertions.len()
                    || snap.examples.len() != self.draft.examples.len()
                    || snap.description.len() != self.draft.description.len()
                    || snap.pre_request_script.len() != self.draft.pre_request_script.len()
                    || snap.test_script.len() != self.draft.test_script.len()
                    || snap != &self.draft
            }
        };
    }

    #[must_use]
    pub fn is_ai(&self) -> bool {
        self.draft.mode == RequestMode::AiApi
    }

    #[must_use]
    pub fn to_save_input(&self) -> SaveRequestInput {
        let req = &self.draft;
        SaveRequestInput {
            id: req.id.as_str().to_owned(),
            workspace_id: req.workspace_id.as_str().to_owned(),
            collection_id: req.collection_id.as_ref().map(|c| c.as_str().to_owned()),
            folder_id: req.folder_id.as_ref().map(|f| f.as_str().to_owned()),
            name: if req.name.trim().is_empty() {
                if req.url.trim().is_empty() {
                    "Untitled Request".into()
                } else {
                    req.url.trim().to_owned()
                }
            } else {
                req.name.clone()
            },
            protocol: req.protocol,
            method: req.method,
            url: req.url.clone(),
            query_params: req.query_params.clone(),
            path_variables: req.path_variables.clone(),
            headers: req.headers.clone(),
            auth: req.auth.clone(),
            body: req.body.clone(),
            network_options: req.network_options.clone(),
            assertions: req.assertions.clone(),
            description: req.description.clone(),
            pre_request_script: req.pre_request_script.clone(),
            test_script: req.test_script.clone(),
            position: req.position,
            mode: req.mode,
            ai: req.ai.clone(),
            examples: Some(req.examples.clone()),
        }
    }
}

/// Collection / Folder Runner tab hosted inside the Requests module.
#[derive(Debug, Clone)]
pub struct RunnerTabState {
    pub tab_id: String,
    pub collection_id: String,
    pub collection_name: String,
    pub folder_id: Option<String>,
    pub folder_name: Option<String>,
    pub environment_id: Option<String>,
    pub iterations: u32,
    pub delay_ms: u64,
    pub stop_on_error: bool,
    pub selected_request_ids: BTreeSet<String>,
    pub running: bool,
    pub cancel_token: Option<String>,
    pub live_items: Vec<RunnerItem>,
    pub result: Option<RunnerResult>,
    pub results_page: usize,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ContainerSection {
    #[default]
    General,
    Auth,
    Variables,
    Scripts,
}

impl ContainerSection {
    #[must_use]
    pub const fn index(self) -> usize {
        match self {
            Self::General => 0,
            Self::Auth => 1,
            Self::Variables => 2,
            Self::Scripts => 3,
        }
    }

    #[must_use]
    pub const fn from_index(idx: usize) -> Self {
        match idx {
            1 => Self::Auth,
            2 => Self::Variables,
            3 => Self::Scripts,
            _ => Self::General,
        }
    }
}

/// Editable Collection or Folder settings tab (auth, variables, pre/post scripts).
#[derive(Debug, Clone)]
pub struct ContainerSettingsTabState {
    pub tab_id: String,
    pub is_collection: bool,
    pub id: String,
    pub collection_id: String,
    pub parent_folder_id: Option<String>,
    pub name: String,
    pub description: String,
    pub auth: AuthConfig,
    pub variables: Vec<EnvironmentVariableDto>,
    pub pending_var_values: Vec<Option<String>>,
    pub pre_request_script: String,
    pub test_script: String,
    pub position: i64,
    pub revision: Option<String>,
    pub section: ContainerSection,
    pub script_sub: ScriptSubTab,
    pub dirty: bool,
    pub saving: bool,
    pub close_after_save: bool,
}

impl ContainerSettingsTabState {
    #[must_use]
    pub(super) fn matches_editable_fields(&self, other: &Self) -> bool {
        self.name == other.name
            && self.description == other.description
            && self.auth == other.auth
            && self.variables == other.variables
            && self.pending_var_values == other.pending_var_values
            && self.pre_request_script == other.pre_request_script
            && self.test_script == other.test_script
    }
}

/// Any open document tab in the Requests module tab bar.
#[derive(Debug, Clone)]
pub enum OpenTab {
    Request(Box<RequestTabState>),
    Runner(Box<RunnerTabState>),
    Container(Box<ContainerSettingsTabState>),
}

impl OpenTab {
    #[must_use]
    pub fn tab_id(&self) -> &str {
        match self {
            Self::Request(t) => &t.tab_id,
            Self::Runner(t) => &t.tab_id,
            Self::Container(t) => &t.tab_id,
        }
    }

    #[must_use]
    pub fn title(&self, lang: spanbay_desktop::core::model::settings::Language) -> String {
        let r = Tr(lang).requests();
        match self {
            Self::Request(t) => {
                if t.draft.name.trim().is_empty() {
                    r.model_tabs_untitled().into()
                } else {
                    t.draft.name.clone()
                }
            }
            Self::Runner(t) => {
                let target = t.folder_name.as_deref().unwrap_or(&t.collection_name);
                r.model_tabs_run(target)
            }
            Self::Container(t) => r.model_tabs_settings(&t.name),
        }
    }

    #[must_use]
    pub fn is_dirty(&self) -> bool {
        match self {
            Self::Request(t) => t.dirty,
            Self::Runner(_) => false,
            Self::Container(t) => t.dirty,
        }
    }
}

/// Chronological console entry shown in the collapsible `⌘J` drawer.
#[derive(Debug, Clone)]
pub struct ConsoleRecord {
    pub ts_ms: i64,
    pub tag: &'static str,
    pub level: ConsoleLevel,
    pub summary: String,
    pub detail: Option<String>,
}

/// Cross-module navigation or handoff emitted by `RequestsView` and consumed by `AppShell`.
#[derive(Debug, Clone)]
pub enum RequestsHandoff {
    OpenSettings(SettingsSection),
    OpenEnvironments,
    SetActiveEnvironment(Option<String>),
    OpenHistory,
    OpenUsageCall(String),
    /// A saved request living in another workspace; the shell runs its guarded switch first.
    OpenRequestInWorkspace {
        workspace_id: String,
        request_id: String,
    },
    OpenImportExport {
        export_collection_id: Option<String>,
    },
    /// "Ask agent": open a chat with `prompt` and `context` as a context chip.
    AskAgent {
        title: String,
        prompt: &'static str,
        context: ContextRef,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TreeItemKind {
    Collection,
    Folder,
    Request,
}

/// Active modal dialog owned by `RequestsView`.
#[derive(Debug, Clone)]
pub enum ActiveModal {
    CreateCollection,
    CreateFolder {
        target_collection_id: Option<String>,
        target_folder_id: Option<String>,
    },
    CodeSnippets {
        values_mode: bool,
    },
    SaveAs {
        target_collection_id: Option<String>,
        target_folder_id: Option<String>,
    },
    Rename {
        kind: TreeItemKind,
        id: String,
    },
    MoveRequest {
        request_id: String,
        target_collection_id: Option<String>,
        target_folder_id: Option<String>,
    },
    ExtractVariable {
        value: String,
        is_secret: bool,
        use_globals: bool,
    },
    ConfirmCloseDirty {
        tab_id: String,
        name: String,
    },
    ConfirmGuard {
        tab_id: String,
        message: String,
        is_ai: bool,
        is_runner: bool,
        save_to_file: Option<PathBuf>,
    },
    StaleWriteConfirm {
        tab_id: String,
        name: String,
        /// The save was "save and close": the overwrite closes the tab too.
        close_after: bool,
    },
    CompareModels {
        tab_id: String,
        selected: Vec<(String, String)>,
        concurrency: u8,
        estimate: Option<AiCompareEstimateDto>,
        error: Option<String>,
    },
}

#[cfg(test)]
mod apply_saved_tests {
    use spanbay_desktop::core::model::{AuthConfig, Request};

    use super::{ContainerSection, ContainerSettingsTabState, RequestTabState, ScriptSubTab};

    #[test]
    fn finished_save_keeps_edits_made_while_it_was_in_flight() {
        let req = Request::new("req-1", "ws", "A", "https://a.test").unwrap();
        let mut tab = RequestTabState::from_request("t".into(), req, true);

        // Edited while the save was in flight: the edit survives on top of the saved identity.
        let sent = tab.draft.clone();
        tab.draft.url = "https://b.test".into();
        let mut saved = sent.clone();
        saved.revision = Some("r2".into());
        tab.apply_saved(&sent, &saved);
        assert_eq!(tab.draft.url, "https://b.test");
        assert_eq!(tab.revision.as_deref(), Some("r2"));
        assert_eq!(tab.draft.revision.as_deref(), Some("r2"));
        assert!(tab.dirty, "the newer edit is still unsaved");

        // No edits during the save: the tab takes the saved request and is clean.
        let sent = tab.draft.clone();
        let mut saved = sent.clone();
        saved.revision = Some("r3".into());
        tab.apply_saved(&sent, &saved);
        assert_eq!(tab.draft, saved);
        assert!(!tab.dirty);
    }

    #[test]
    fn container_matches_editable_fields_detects_concurrent_edits() {
        let base = ContainerSettingsTabState {
            tab_id: "col-settings-c1".into(),
            is_collection: true,
            id: "c1".into(),
            collection_id: "c1".into(),
            parent_folder_id: None,
            name: "Core".into(),
            description: String::new(),
            auth: AuthConfig::None,
            variables: Vec::new(),
            pending_var_values: Vec::new(),
            pre_request_script: String::new(),
            test_script: String::new(),
            position: 0,
            revision: Some("r1".into()),
            section: ContainerSection::Auth,
            script_sub: ScriptSubTab::Pre,
            dirty: false,
            saving: false,
            close_after_save: false,
        };
        let mut edited = base.clone();
        assert!(edited.matches_editable_fields(&base));

        edited.auth = AuthConfig::Bearer {
            token_ref: "{{tok}}".into(),
        };
        assert!(!edited.matches_editable_fields(&base));
    }
}
