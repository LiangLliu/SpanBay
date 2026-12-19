//! State container, resource tabs, environment sub-tabs, and modals for `EnvironmentsView`.

use std::cell::Cell;
use std::collections::HashSet;

use gpui_kit::{Context, Entity, Subscription, Task, Window};
use spanbay_desktop::core::app::{
    AppGlobalsDto, CompareRowDto, DeclaredHostDto, EnvironmentDto, EnvironmentVariableDto,
    GlobalProfileDto, GlobalsDto, ResolvedVariable, TlsCertificateDto, UndoToken,
    UnresolvedVariableDto,
};
use spanbay_desktop::core::model::models::TlsCertificateKind;
use spanbay_desktop::core::model::settings::Language;
use spanbay_desktop::core::model::{CookieJarEntry, EnvColor, ProfileProxyMode};
use spanbay_desktop::i18n::Tr;

use crate::ui::{EditorState, InputState, Tone};

/// Top-level resource tabs inside the Environments module (App Global + Current Workspace).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnvResourceTab {
    GlobalProfiles,
    GlobalVault,
    Environments,
    Globals,
    Cookies,
    Certificates,
}

impl EnvResourceTab {
    pub const ALL: [Self; 6] = [
        Self::GlobalProfiles,
        Self::GlobalVault,
        Self::Environments,
        Self::Globals,
        Self::Cookies,
        Self::Certificates,
    ];

    #[must_use]
    pub const fn index(self) -> usize {
        match self {
            Self::GlobalProfiles => 0,
            Self::GlobalVault => 1,
            Self::Environments => 2,
            Self::Globals => 3,
            Self::Cookies => 4,
            Self::Certificates => 5,
        }
    }

    #[must_use]
    pub const fn label(self, lang: Language) -> &'static str {
        let e = Tr(lang).environments();
        match self {
            Self::GlobalProfiles => e.resource_global_profiles(),
            Self::GlobalVault => e.resource_global_vault(),
            Self::Environments => e.resource_environments(),
            Self::Globals => e.resource_globals(),
            Self::Cookies => e.resource_cookies(),
            Self::Certificates => e.resource_certificates(),
        }
    }
}

/// Which variable collection an inline edit, modal edit, or bulk `.env` edit targets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VarEditTarget {
    WorkspaceEnv,
    WorkspaceGlobals,
    GlobalProfile,
    AppGlobals,
}

impl VarEditTarget {
    #[must_use]
    pub const fn slug(self) -> &'static str {
        match self {
            Self::WorkspaceEnv => "env",
            Self::WorkspaceGlobals => "wsglob",
            Self::GlobalProfile => "prof",
            Self::AppGlobals => "appglob",
        }
    }
}

/// Pending navigation transition paused by the 3-way unsaved guard modal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PendingNavTransition {
    ResourceTab(EnvResourceTab),
    SelectEnv(String),
    SelectProfile(String),
}

/// Sub-tabs inside a selected Environment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnvDetailTab {
    Variables,
    Resolved,
    Compare,
    Protection,
}

impl EnvDetailTab {
    pub const ALL: [Self; 4] = [
        Self::Variables,
        Self::Resolved,
        Self::Compare,
        Self::Protection,
    ];

    #[must_use]
    pub const fn index(self) -> usize {
        match self {
            Self::Variables => 0,
            Self::Resolved => 1,
            Self::Compare => 2,
            Self::Protection => 3,
        }
    }

    #[must_use]
    pub const fn from_index(idx: usize) -> Self {
        match idx {
            1 => Self::Resolved,
            2 => Self::Compare,
            3 => Self::Protection,
            _ => Self::Variables,
        }
    }

    #[must_use]
    pub const fn label(self, lang: Language) -> &'static str {
        let e = Tr(lang).environments();
        match self {
            Self::Variables => e.detail_variables(),
            Self::Resolved => e.detail_resolved(),
            Self::Compare => e.detail_compare(),
            Self::Protection => e.detail_protection(),
        }
    }
}

/// Editable variable draft row (supports secret values without echoing stored secrets back,
/// plus optional machine-local `local_value` overrides).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditableVarRow {
    pub id: Option<String>,
    pub key: String,
    /// Plain value, or newly entered secret value; `None` keeps an already stored secret intact.
    pub value: Option<String>,
    /// Machine-local override (plain variables only, never exported or synced).
    pub local_value: Option<String>,
    pub is_secret: bool,
    pub has_secret: bool,
    pub secret_hint: Option<String>,
    pub enabled: bool,
    pub note: String,
}

impl From<&EnvironmentVariableDto> for EditableVarRow {
    fn from(v: &EnvironmentVariableDto) -> Self {
        Self {
            id: Some(v.id.clone()),
            key: v.key.clone(),
            value: if v.is_secret { None } else { v.value.clone() },
            local_value: if v.is_secret {
                None
            } else {
                v.local_value.clone()
            },
            is_secret: v.is_secret,
            has_secret: v.has_secret,
            secret_hint: v.secret_hint.clone(),
            enabled: v.enabled,
            note: v.note.clone(),
        }
    }
}

/// Modal dialogs owned by `EnvironmentsView`.
#[derive(Debug, Clone)]
pub enum EnvModal {
    CreateEnv,
    ImportEnv,
    ExportEnv {
        id: String,
        name: String,
        include_secrets: bool,
        ack_secrets: bool,
    },
    EditVar {
        target: VarEditTarget,
        index: usize,
        is_secret: bool,
    },
    CreateProfile,
    DeleteProfile {
        id: String,
        name: String,
    },
    ConfirmGlobalHostChange {
        for_profile: bool,
    },
    UnsavedGuard {
        target_label: String,
        next: PendingNavTransition,
    },
    AddCookie {
        secure: bool,
        http_only: bool,
    },
    AddCert {
        kind: TlsCertificateKind,
    },
    DeleteCert {
        id: String,
        label: String,
    },
}

/// Full stateful Global Profiles, Global Vault, Workspace Environments, Globals, Cookies, and
/// TLS Certificates module (`NavModule::Environments`).
pub struct EnvironmentsView {
    pub workspace_id: Option<String>,
    pub lang: Language,
    pub resource_tab: EnvResourceTab,
    pub detail_tab: EnvDetailTab,

    // App-Global Profiles
    pub global_profiles: Vec<GlobalProfileDto>,
    pub selected_profile_id: Option<String>,
    pub profile_draft_name: String,
    pub profile_draft_color: EnvColor,
    pub profile_draft_active: bool,
    pub profile_draft_proxy_mode: ProfileProxyMode,
    pub profile_draft_proxy_url: String,
    pub profile_draft_no_proxy: String,
    pub profile_draft_ca_bundle: String,
    pub profile_draft_verify_tls: Option<bool>,
    pub profile_draft_vars: Vec<EditableVarRow>,
    pub profile_draft_revision: Option<String>,
    pub profile_dirty: bool,

    // App-Global Vault
    pub app_globals_dto: Option<AppGlobalsDto>,
    pub app_globals_draft: Vec<EditableVarRow>,
    pub app_globals_dirty: bool,

    // Workspace Environments
    pub environments: Vec<EnvironmentDto>,
    pub active_env_id: Option<String>,
    pub pending_active_env: Cell<Option<Option<String>>>,
    pub selected_env_id: Option<String>,
    pub env_draft_name: String,
    pub env_draft_color: EnvColor,
    pub env_draft_proxy_url: String,
    pub env_draft_vars: Vec<EditableVarRow>,
    pub env_draft_confirm: bool,
    pub env_draft_confirm_safe: bool,
    pub env_draft_hosts: Vec<String>,
    pub env_draft_revision: Option<String>,
    pub env_dirty: bool,
    pub env_undo: Option<(UndoToken, String)>,
    pub(super) env_undo_timer: Option<Task<()>>,
    pub(super) pending_transition: Option<PendingNavTransition>,

    // Analysis caches
    pub resolved_vars: Vec<ResolvedVariable>,
    pub unresolved_vars: Vec<UnresolvedVariableDto>,
    pub declared_hosts: Vec<DeclaredHostDto>,
    pub compare_target_id: Option<String>,
    pub compare_include_globals: bool,
    pub compare_rows: Vec<CompareRowDto>,

    // Workspace Globals
    pub globals_dto: Option<GlobalsDto>,
    pub globals_draft: Vec<EditableVarRow>,
    pub globals_dirty: bool,

    // Inline table edit & Bulk `.env` editor mode
    pub inline_edit_row: Option<(VarEditTarget, usize)>,
    pub inline_key_input: Entity<InputState>,
    pub inline_val_input: Entity<InputState>,
    pub inline_local_input: Entity<InputState>,
    pub inline_note_input: Entity<InputState>,
    pub dotenv_mode: bool,
    pub(super) dotenv_target: Option<VarEditTarget>,
    pub dotenv_editor: Entity<EditorState>,
    pub dotenv_secret_keys: HashSet<String>,

    // Cookies
    pub cookies: Vec<CookieJarEntry>,
    pub selected_cookie_id: Option<String>,
    pub deleted_cookies_undo: Option<Vec<CookieJarEntry>>,
    pub cookies_page: usize,
    pub vars_page: usize,

    // Certificates
    pub certificates: Vec<TlsCertificateDto>,

    // Shared inputs
    pub env_search_input: Entity<InputState>,
    pub new_env_name_input: Entity<InputState>,
    pub env_name_input: Entity<InputState>,
    pub env_proxy_input: Entity<InputState>,
    pub new_profile_name_input: Entity<InputState>,
    pub profile_name_input: Entity<InputState>,
    pub profile_proxy_input: Entity<InputState>,
    pub profile_no_proxy_input: Entity<InputState>,
    pub profile_ca_input: Entity<InputState>,
    pub var_filter_input: Entity<InputState>,
    pub new_var_key: Entity<InputState>,
    pub new_var_val: Entity<InputState>,
    pub new_var_note: Entity<InputState>,
    pub new_var_secret: bool,
    pub edit_var_key: Entity<InputState>,
    pub edit_var_val: Entity<InputState>,
    pub edit_var_local: Entity<InputState>,
    pub edit_var_note: Entity<InputState>,
    pub host_input: Entity<InputState>,
    pub import_editor: Entity<EditorState>,
    pub cookie_search_input: Entity<InputState>,
    pub cookie_edit_val: Entity<InputState>,
    pub ck_domain_input: Entity<InputState>,
    pub ck_name_input: Entity<InputState>,
    pub ck_value_input: Entity<InputState>,
    pub ck_path_input: Entity<InputState>,
    pub cert_host_input: Entity<InputState>,
    pub cert_path_input: Entity<InputState>,
    pub cert_key_input: Entity<InputState>,
    pub cert_pass_input: Entity<InputState>,

    // Modals, feedback, sync
    pub active_modal: Option<EnvModal>,
    pub status_msg: Option<(Tone, String)>,
    pub load: crate::views::load_state::LoadState,
    pub pending_sync: bool,
    pub syncing: bool,
    pub(super) dotenv_preview: Option<super::bulk_dotenv::DotenvPreview>,
    pub(super) dotenv_generation: u64,
    pub(super) dotenv_timer: Option<Task<()>>,
    pub(super) dotenv_task: Option<Task<()>>,
    pub(super) envs_task: Option<Task<()>>,
    pub(super) analysis_task: Option<Task<()>>,
    pub(super) globals_task: Option<Task<()>>,
    pub(super) cookies_task: Option<Task<()>>,
    pub(super) certs_task: Option<Task<()>>,
    pub(super) global_ctx_task: Option<Task<()>>,
    pub(super) _subscriptions: Vec<Subscription>,
    pub(super) pending_tasks: crate::bridge::TaskBag,
}

impl EnvironmentsView {
    pub fn vars_for(&self, target: VarEditTarget) -> &[EditableVarRow] {
        match target {
            VarEditTarget::WorkspaceEnv => &self.env_draft_vars,
            VarEditTarget::WorkspaceGlobals => &self.globals_draft,
            VarEditTarget::GlobalProfile => &self.profile_draft_vars,
            VarEditTarget::AppGlobals => &self.app_globals_draft,
        }
    }

    pub fn vars_for_mut(&mut self, target: VarEditTarget) -> &mut Vec<EditableVarRow> {
        match target {
            VarEditTarget::WorkspaceEnv => &mut self.env_draft_vars,
            VarEditTarget::WorkspaceGlobals => &mut self.globals_draft,
            VarEditTarget::GlobalProfile => &mut self.profile_draft_vars,
            VarEditTarget::AppGlobals => &mut self.app_globals_draft,
        }
    }

    pub fn mark_target_dirty(&mut self, target: VarEditTarget) {
        match target {
            VarEditTarget::WorkspaceEnv => self.env_dirty = true,
            VarEditTarget::WorkspaceGlobals => self.globals_dirty = true,
            VarEditTarget::GlobalProfile => self.profile_dirty = true,
            VarEditTarget::AppGlobals => self.app_globals_dirty = true,
        }
    }

    #[must_use]
    pub fn is_target_dirty(&self, target: VarEditTarget) -> bool {
        match target {
            VarEditTarget::WorkspaceEnv => self.env_dirty,
            VarEditTarget::WorkspaceGlobals => self.globals_dirty,
            VarEditTarget::GlobalProfile => self.profile_dirty,
            VarEditTarget::AppGlobals => self.app_globals_dirty,
        }
    }

    pub(super) fn env_draft_snapshot(
        &self,
        cx: &Context<Self>,
    ) -> (
        String,
        String,
        String,
        EnvColor,
        String,
        Vec<EditableVarRow>,
        bool,
        bool,
        Vec<String>,
    ) {
        let (name, proxy) = if self.pending_sync {
            (
                self.env_draft_name.trim().to_owned(),
                self.env_draft_proxy_url.trim().to_owned(),
            )
        } else {
            (
                self.env_name_input.read(cx).value().trim().to_owned(),
                self.env_proxy_input.read(cx).value().trim().to_owned(),
            )
        };
        (
            name,
            proxy,
            self.env_draft_name.clone(),
            self.env_draft_color,
            self.env_draft_proxy_url.clone(),
            self.env_draft_vars.clone(),
            self.env_draft_confirm,
            self.env_draft_confirm_safe,
            self.env_draft_hosts.clone(),
        )
    }

    pub fn load_env_into_draft(&mut self, env: &EnvironmentDto) {
        self.selected_env_id = Some(env.id.clone());
        self.env_draft_name = env.name.clone();
        self.env_draft_color = env.color;
        self.env_draft_proxy_url = env.proxy_url.clone();
        self.env_draft_vars = env.variables.iter().map(EditableVarRow::from).collect();
        self.env_draft_confirm = env.confirm_before_send;
        self.env_draft_confirm_safe = env.confirm_safe_methods;
        self.env_draft_hosts = env.declared_hosts.clone();
        self.env_draft_revision = Some(env.revision.clone());
        self.env_dirty = false;
        self.inline_edit_row = None;
        self.dotenv_mode = false;
        self.vars_page = 0;
        self.pending_sync = true;
    }

    pub fn load_profile_into_draft(&mut self, profile: &GlobalProfileDto) {
        self.selected_profile_id = Some(profile.id.clone());
        self.profile_draft_name = profile.name.clone();
        self.profile_draft_color = profile.color;
        self.profile_draft_active = profile.is_active;
        self.profile_draft_proxy_mode = profile.proxy_mode;
        self.profile_draft_proxy_url = profile.proxy_url.clone();
        self.profile_draft_no_proxy = profile
            .no_proxy
            .as_ref()
            .map(|list| list.join(", "))
            .unwrap_or_default();
        self.profile_draft_ca_bundle = profile.ca_bundle_path.clone().unwrap_or_default();
        self.profile_draft_verify_tls = profile.verify_tls;
        self.profile_draft_vars = profile.variables.iter().map(EditableVarRow::from).collect();
        self.profile_draft_revision = Some(profile.revision.clone());
        self.profile_dirty = false;
        self.inline_edit_row = None;
        self.dotenv_mode = false;
        self.vars_page = 0;
        self.pending_sync = true;
    }

    pub fn sync_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pending_sync = false;
        self.syncing = true;
        self.env_name_input.update(cx, |s, cx| {
            s.set_value(self.env_draft_name.clone(), window, cx)
        });
        self.env_proxy_input.update(cx, |s, cx| {
            s.set_value(self.env_draft_proxy_url.clone(), window, cx)
        });
        self.profile_name_input.update(cx, |s, cx| {
            s.set_value(self.profile_draft_name.clone(), window, cx)
        });
        self.profile_proxy_input.update(cx, |s, cx| {
            s.set_value(self.profile_draft_proxy_url.clone(), window, cx)
        });
        self.profile_no_proxy_input.update(cx, |s, cx| {
            s.set_value(self.profile_draft_no_proxy.clone(), window, cx)
        });
        self.profile_ca_input.update(cx, |s, cx| {
            s.set_value(self.profile_draft_ca_bundle.clone(), window, cx)
        });
        if let Some(cid) = &self.selected_cookie_id
            && let Some(ck) = self.cookies.iter().find(|c| c.id.as_str() == cid.as_str())
        {
            self.cookie_edit_val
                .update(cx, |s, cx| s.set_value(ck.value.clone(), window, cx));
        }
        self.syncing = false;
    }

    pub(super) fn run_blocking<T, Work, Done>(
        &mut self,
        cx: &mut Context<Self>,
        work: Work,
        done: Done,
    ) where
        T: Send + 'static,
        Work: FnOnce(&spanbay_desktop::core::app::AppState) -> T + Send + 'static,
        Done: FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    {
        self.pending_tasks.spawn_blocking(cx, work, done);
    }

    /// Runs a workspace-scoped blocking task and drops stale callbacks if the workspace changed.
    pub(super) fn run_blocking_for_ws<T, Work, Done>(
        &mut self,
        cx: &mut Context<Self>,
        work: Work,
        done: Done,
    ) where
        T: Send + 'static,
        Work: FnOnce(&spanbay_desktop::core::app::AppState) -> T + Send + 'static,
        Done: FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    {
        let expected_ws = self.workspace_id.clone();
        self.pending_tasks
            .spawn_blocking(cx, work, move |this, res, cx| {
                if this.workspace_id != expected_ws {
                    return;
                }
                done(this, res, cx);
            });
    }

    pub(super) fn reset_workspace_state(&mut self, workspace_id: Option<String>) {
        self.envs_task = None;
        self.load.reset();
        self.analysis_task = None;
        self.globals_task = None;
        self.cookies_task = None;
        self.certs_task = None;
        self.dotenv_timer = None;
        self.dotenv_task = None;
        self.dotenv_target = None;
        self.dotenv_preview = None;
        self.dotenv_generation = self.dotenv_generation.wrapping_add(1);
        self.workspace_id = workspace_id;
        self.environments.clear();
        self.selected_env_id = None;
        self.env_draft_vars.clear();
        self.env_dirty = false;
        self.env_undo = None;
        self.env_undo_timer = None;
        self.pending_transition = None;
        self.resolved_vars.clear();
        self.unresolved_vars.clear();
        self.declared_hosts.clear();
        self.compare_rows.clear();
        self.globals_dto = None;
        self.globals_draft.clear();
        self.globals_dirty = false;
        self.inline_edit_row = None;
        self.dotenv_mode = false;
        self.cookies.clear();
        self.selected_cookie_id = None;
        self.deleted_cookies_undo = None;
        self.cookies_page = 0;
        self.vars_page = 0;
        self.certificates.clear();
        self.active_modal = None;
    }
}

pub fn var_source_label(
    src: spanbay_desktop::core::model::VariableResolutionSource,
) -> &'static str {
    use spanbay_desktop::core::model::VariableResolutionSource as S;
    match src {
        S::Runtime => "Runtime",
        S::Environment => "Environment",
        S::Collection => "Collection",
        S::Global => "Global",
        S::GlobalProfile => "Profile",
        S::AppGlobal => "App Global",
        S::BuiltIn => "Built-in",
        S::Unresolved => "Unresolved",
    }
}

pub fn host_source_label(src: spanbay_desktop::core::app::HostSource) -> &'static str {
    use spanbay_desktop::core::app::HostSource as H;
    match src {
        H::Variable => "Variable",
        H::SavedRequest => "Request",
        H::MockServer => "Mock",
        H::Gateway => "Gateway",
        H::Explicit => "Explicit",
    }
}
