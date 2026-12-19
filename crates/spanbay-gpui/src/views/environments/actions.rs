//! Core environment CRUD, secret clipboard copy, resolved/compare/scan/hosts analysis, and import/export actions.

use std::path::PathBuf;

use gpui_kit::{Context, Window};

use spanbay_desktop::core::app::{
    EnvironmentVariableInput, ImportConflict, SaveEnvironmentInput, environment_compare,
    environment_declared_hosts, environment_delete, environment_duplicate, environment_export,
    environment_import_text, environment_list, environment_resolved_list, environment_restore,
    environment_save, environment_secret_copy, environment_unresolved_scan, settings_get,
};
use spanbay_desktop::core::error::AppError;
use spanbay_desktop::core::model::factories::environment_new;
use spanbay_desktop::i18n::Tr;
use spanbay_desktop::i18n::resolve_language;
use spanbay_desktop::services::clipboard;
use spanbay_desktop::services::{FileFilter, FilePickerSpec, SaveFileSpec};

use super::state::{EnvModal, EnvironmentsView};
use super::var_row::row_to_input;
use crate::bridge::{runtime, spawn_blocking_into, spawn_undo_timer};
use crate::ui::Tone;

impl EnvironmentsView {
    pub fn sync_settings(
        &mut self,
        settings: &spanbay_desktop::core::model::settings::Settings,
        cx: &mut Context<Self>,
    ) {
        self.lang = resolve_language(settings.general.language);
        crate::ui::sync_editors_tab_size(
            &[&self.dotenv_editor, &self.import_editor],
            settings.editor.tab_size,
            cx,
        );
        cx.notify();
    }

    pub fn reload_all(&mut self, ws_id: String, cx: &mut Context<Self>) {
        self.lang = resolve_language(settings_get(runtime(cx).state()).general.language);
        self.reload_environments(ws_id.clone(), cx);
        self.reload_globals(ws_id.clone(), cx);
        self.reload_cookies(ws_id.clone(), cx);
        self.reload_certificates(ws_id, cx);
    }

    pub fn reload_environments(&mut self, ws_id: String, cx: &mut Context<Self>) {
        let expected_ws = ws_id.clone();
        let task = spawn_blocking_into(
            cx,
            move |state| environment_list(state, ws_id),
            move |this, res, cx| {
                this.envs_task = None;
                if this.workspace_id.as_deref() != Some(expected_ws.as_str()) {
                    return;
                }
                match res {
                    Ok(envs) => {
                        this.sync_env_inputs(cx);
                        this.environments = envs;
                        let sel_valid = this
                            .selected_env_id
                            .as_deref()
                            .is_some_and(|id| this.environments.iter().any(|e| e.id == id));
                        if !sel_valid {
                            if let Some(first) = this.environments.first().cloned() {
                                this.load_env_into_draft(&first);
                            } else {
                                this.selected_env_id = None;
                                this.env_draft_vars.clear();
                                this.env_dirty = false;
                            }
                        } else if !this.env_dirty
                            && let Some(id) = this.selected_env_id.as_deref()
                            && let Some(cur) =
                                this.environments.iter().find(|e| e.id == id).cloned()
                            && this.env_draft_revision.as_deref() != Some(cur.revision.as_str())
                        {
                            this.load_env_into_draft(&cur);
                        }
                        this.refresh_env_analysis(cx);
                        this.load.succeeded();
                    }
                    Err(e) => this.load.failed(e.message()),
                }
                cx.notify();
            },
        );
        self.envs_task = Some(task);
    }

    pub fn select_env(&mut self, id: String, cx: &mut Context<Self>) {
        if let Some(env) = self.environments.iter().find(|e| e.id == id).cloned() {
            self.load_env_into_draft(&env);
            if self.compare_target_id.as_deref() == Some(id.as_str()) {
                self.compare_target_id = None;
                self.compare_rows.clear();
            }
            self.refresh_env_analysis(cx);
            cx.notify();
        }
    }

    pub fn refresh_env_analysis(&mut self, cx: &mut Context<Self>) {
        let (Some(ws_id), Some(env_id)) = (self.workspace_id.clone(), self.selected_env_id.clone())
        else {
            return;
        };
        let target = self
            .compare_target_id
            .clone()
            .filter(|t| t != &env_id && self.environments.iter().any(|e| &e.id == t))
            .or_else(|| {
                self.environments
                    .iter()
                    .find(|e| e.id != env_id)
                    .map(|e| e.id.clone())
            });
        self.compare_target_id = target.clone();
        let include_globals = self.compare_include_globals;
        let expected_ws = ws_id.clone();
        let eid_match = env_id.clone();

        let task = spawn_blocking_into(
            cx,
            move |state| {
                let resolved =
                    environment_resolved_list(state, ws_id.clone(), Some(env_id.clone()), None)
                        .unwrap_or_default();
                let unresolved =
                    environment_unresolved_scan(state, ws_id.clone(), Some(env_id.clone()))
                        .unwrap_or_default();
                let hosts = environment_declared_hosts(state, ws_id.clone(), env_id.clone())
                    .unwrap_or_default();
                let compare = if let Some(rhs) = target {
                    environment_compare(state, ws_id, env_id, rhs, Some(include_globals))
                        .unwrap_or_default()
                } else {
                    Vec::new()
                };
                Ok::<_, AppError>((resolved, unresolved, hosts, compare))
            },
            move |this, res, cx| {
                this.analysis_task = None;
                if this.workspace_id.as_deref() != Some(expected_ws.as_str())
                    || this.selected_env_id.as_deref() != Some(eid_match.as_str())
                {
                    return;
                }
                if let Ok((resolved, unresolved, hosts, compare)) = res {
                    this.resolved_vars = resolved;
                    this.unresolved_vars = unresolved;
                    this.declared_hosts = hosts;
                    this.compare_rows = compare;
                    cx.notify();
                }
            },
        );
        self.analysis_task = Some(task);
    }

    pub fn open_create_env_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.workspace_id.is_none() {
            return;
        }
        let n = self.environments.len() + 1;
        let default_name = Tr(self.lang).environments().actions_environment(n);
        self.new_env_name_input.update(cx, |s, cx| {
            s.set_value(default_name, window, cx);
            s.focus(window, cx);
            s.select_all(window, cx);
        });
        self.active_modal = Some(EnvModal::CreateEnv);
        cx.notify();
    }

    pub fn create_env_from_modal(&mut self, cx: &mut Context<Self>) {
        let name = self.new_env_name_input.read(cx).value().trim().to_owned();
        if name.is_empty() {
            self.status_msg = Some((
                Tone::Warning,
                Tr(self.lang)
                    .environments()
                    .actions_environment_name_cannot_be_blank()
                    .to_owned(),
            ));
            cx.notify();
            return;
        }
        self.active_modal = None;
        self.create_env_with_name(Some(name), cx);
    }

    pub fn activate_env(&mut self, env_id: Option<String>, cx: &mut Context<Self>) {
        self.active_env_id = env_id.clone();
        self.pending_active_env.set(Some(env_id.clone()));
        self.status_msg = Some((
            Tone::Success,
            if env_id.is_some() {
                Tr(self.lang)
                    .environments()
                    .actions_set_as_active_workspace_environment()
            } else {
                Tr(self.lang)
                    .environments()
                    .actions_cleared_active_workspace_environment()
            }
            .to_owned(),
        ));
        cx.notify();
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn create_env(&mut self, cx: &mut Context<Self>) {
        self.create_env_with_name(None, cx);
    }

    fn create_env_with_name(&mut self, custom_name: Option<String>, cx: &mut Context<Self>) {
        let Some(ws_id) = self.workspace_id.clone() else {
            return;
        };
        let ws_reload = ws_id.clone();
        let n = self.environments.len() + 1;
        let name = custom_name.unwrap_or_else(|| format!("Environment {n}"));
        self.run_blocking_for_ws(
            cx,
            move |state| {
                let mut env = environment_new(&ws_id)?;
                env.name = name;
                environment_save(
                    state,
                    SaveEnvironmentInput {
                        id: env.id.as_str().to_owned(),
                        workspace_id: ws_id,
                        name: env.name,
                        color: None,
                        proxy_url: None,
                        variables: Vec::new(),
                        confirm_before_send: Some(false),
                        confirm_safe_methods: Some(false),
                        declared_hosts: Some(Vec::new()),
                        base_revision: None,
                    },
                )
            },
            move |this, res, cx| {
                match res {
                    Ok(saved) => {
                        this.load_env_into_draft(&saved);
                        this.status_msg = Some((
                            Tone::Success,
                            Tr(this.lang)
                                .environments()
                                .actions_created_environment()
                                .to_owned(),
                        ));
                        this.reload_environments(ws_reload, cx);
                    }
                    Err(e) => this.status_msg = Some((Tone::Danger, e.message().to_owned())),
                }
                cx.notify();
            },
        );
    }

    pub fn save_env(&mut self, cx: &mut Context<Self>) {
        let (Some(ws_id), Some(env_id)) = (self.workspace_id.clone(), self.selected_env_id.clone())
        else {
            self.pending_transition = None;
            return;
        };
        let (name, proxy_url, ..) = self.env_draft_snapshot(cx);
        if name.is_empty() {
            self.pending_transition = None;
            self.status_msg = Some((
                Tone::Warning,
                Tr(self.lang)
                    .environments()
                    .actions_environment_name_cannot_be_blank()
                    .to_owned(),
            ));
            cx.notify();
            return;
        }
        self.env_draft_name.clone_from(&name);
        self.env_draft_proxy_url.clone_from(&proxy_url);
        let sent_snapshot = self.env_draft_snapshot(cx);
        let sent_vars = self.env_draft_vars.clone();
        let vars: Vec<EnvironmentVariableInput> =
            self.env_draft_vars.iter().map(row_to_input).collect();
        let input = SaveEnvironmentInput {
            id: env_id,
            workspace_id: ws_id.clone(),
            name,
            color: Some(self.env_draft_color),
            proxy_url: Some(proxy_url),
            variables: vars,
            confirm_before_send: Some(self.env_draft_confirm),
            confirm_safe_methods: Some(self.env_draft_confirm_safe),
            declared_hosts: Some(self.env_draft_hosts.clone()),
            base_revision: self.env_draft_revision.clone(),
        };
        self.envs_task = None;
        self.run_blocking_for_ws(
            cx,
            move |state| environment_save(state, input),
            move |this, res, cx| {
                match res {
                    Ok(saved) => {
                        if let Some(slot) = this.environments.iter_mut().find(|e| e.id == saved.id)
                        {
                            *slot = saved.clone();
                        }
                        if this.selected_env_id.as_deref() == Some(saved.id.as_str()) {
                            if this.env_draft_snapshot(cx) == sent_snapshot {
                                this.load_env_into_draft(&saved);
                            } else {
                                this.sync_env_inputs(cx);
                                super::global_context::reconcile_saved_vars(
                                    &mut this.env_draft_vars,
                                    &sent_vars,
                                    &saved.variables,
                                );
                                this.env_draft_revision = Some(saved.revision.clone());
                                this.env_dirty = true;
                            }
                        } else {
                            this.sync_env_inputs(cx);
                        }
                        this.status_msg = Some((
                            Tone::Success,
                            Tr(this.lang)
                                .environments()
                                .actions_saved_environment()
                                .to_owned(),
                        ));
                        this.reload_environments(ws_id, cx);
                        this.complete_pending_transition(this.env_dirty, cx);
                    }
                    Err(e) => {
                        this.pending_transition = None;
                        this.status_msg = Some((Tone::Danger, e.message().to_owned()));
                    }
                }
                cx.notify();
            },
        );
    }

    pub fn duplicate_selected_env(&mut self, cx: &mut Context<Self>) {
        let (Some(ws_id), Some(env_id)) = (self.workspace_id.clone(), self.selected_env_id.clone())
        else {
            return;
        };
        let ws_reload = ws_id.clone();
        self.run_blocking_for_ws(
            cx,
            move |state| environment_duplicate(state, ws_id, env_id),
            move |this, res, cx| {
                match res {
                    Ok(copy) => {
                        this.load_env_into_draft(&copy);
                        this.status_msg = Some((
                            Tone::Success,
                            Tr(this.lang)
                                .environments()
                                .actions_duplicated_environment()
                                .to_owned(),
                        ));
                        this.reload_environments(ws_reload, cx);
                    }
                    Err(e) => this.status_msg = Some((Tone::Danger, e.message().to_owned())),
                }
                cx.notify();
            },
        );
    }

    pub fn delete_env(&mut self, id: String, name: String, cx: &mut Context<Self>) {
        let Some(ws_id) = self.workspace_id.clone() else {
            return;
        };
        let ws_reload = ws_id.clone();
        let deleted_id = id.clone();
        self.run_blocking_for_ws(
            cx,
            move |state| environment_delete(state, ws_id, id),
            move |this, res, cx| {
                this.active_modal = None;
                match res {
                    Ok(token) => {
                        if this.selected_env_id.as_deref() == Some(deleted_id.as_str()) {
                            this.selected_env_id = None;
                            this.env_dirty = false;
                        }
                        this.env_undo = Some((token, name));
                        this.env_undo_timer = Some(spawn_undo_timer(cx, |this, cx| {
                            this.env_undo = None;
                            this.env_undo_timer = None;
                            cx.notify();
                        }));
                        this.reload_environments(ws_reload, cx);
                    }
                    Err(e) => this.status_msg = Some((Tone::Danger, e.message().to_owned())),
                }
                cx.notify();
            },
        );
    }

    pub fn undo_delete_env(&mut self, cx: &mut Context<Self>) {
        let (Some(ws_id), Some((token, _))) = (self.workspace_id.clone(), self.env_undo.take())
        else {
            return;
        };
        self.env_undo_timer = None;
        let ws_reload = ws_id.clone();
        self.run_blocking_for_ws(
            cx,
            move |state| environment_restore(state, ws_id, token),
            move |this, res, cx| {
                match res {
                    Ok(restored) => {
                        this.load_env_into_draft(&restored);
                        this.status_msg = Some((
                            Tone::Success,
                            Tr(this.lang)
                                .environments()
                                .actions_restored_deleted_environment()
                                .to_owned(),
                        ));
                        this.reload_environments(ws_reload, cx);
                    }
                    Err(e) => this.status_msg = Some((Tone::Danger, e.message().to_owned())),
                }
                cx.notify();
            },
        );
    }

    pub fn copy_secret_variable(
        &mut self,
        env_id: Option<String>,
        var_id: String,
        cx: &mut Context<Self>,
    ) {
        let Some(ws_id) = self.workspace_id.clone() else {
            return;
        };
        self.run_blocking_for_ws(
            cx,
            move |state| {
                environment_secret_copy(state, &ws_id, env_id.as_deref(), &var_id, |secret| {
                    clipboard::set_secret_text(secret)
                })
            },
            |this, res, cx| {
                match res {
                    Ok(()) => {
                        this.status_msg = Some((
                            Tone::Success,
                            Tr(this.lang)
                                .environments()
                                .actions_copied_secret_directly_to_clipboard()
                                .to_owned(),
                        ));
                    }
                    Err(e) => this.status_msg = Some((Tone::Danger, e.message().to_owned())),
                }
                cx.notify();
            },
        );
    }

    pub fn export_env(
        &mut self,
        id: String,
        name: String,
        include_secrets: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(ws_id) = self.workspace_id.clone() else {
            return;
        };
        let spec = SaveFileSpec {
            title: None,
            file_name: Some(format!("{name}.postman_environment.json")),
            filters: vec![FileFilter {
                name: "JSON".to_owned(),
                extensions: vec!["json".to_owned()],
            }],
            starting_dir: None,
        };
        crate::ui::prompt_save_file(cx, spec, move |this, path: PathBuf, cx| {
            this.run_blocking_for_ws(
                cx,
                move |state| {
                    let json = environment_export(state, ws_id, id, include_secrets)?;
                    spanbay_desktop::core::platform::write_private_file(&path, json)
                        .map_err(|e| spanbay_desktop::core::error::AppError::io(e.to_string()))?;
                    Ok::<_, AppError>(())
                },
                |this, res, cx| {
                    this.active_modal = None;
                    match res {
                        Ok(()) => {
                            this.status_msg = Some((
                                Tone::Success,
                                Tr(this.lang)
                                    .environments()
                                    .actions_exported_environment_file()
                                    .to_owned(),
                            ));
                        }
                        Err(e) => this.status_msg = Some((Tone::Danger, e.message().to_owned())),
                    }
                    cx.notify();
                },
            );
        });
    }

    pub fn import_env_from_editor(&mut self, cx: &mut Context<Self>) {
        let Some(ws_id) = self.workspace_id.clone() else {
            return;
        };
        let payload = self.import_editor.read(cx).value().to_string();
        if payload.trim().is_empty() {
            return;
        }
        let ws_reload = ws_id.clone();
        self.run_blocking_for_ws(
            cx,
            move |state| environment_import_text(state, ws_id, payload, ImportConflict::KeepBoth),
            move |this, res, cx| {
                match res {
                    Ok(env) => {
                        this.active_modal = None;
                        this.load_env_into_draft(&env);
                        this.status_msg = Some((
                            Tone::Success,
                            Tr(this.lang)
                                .environments()
                                .actions_imported_environment()
                                .to_owned(),
                        ));
                        this.reload_environments(ws_reload, cx);
                    }
                    Err(e) => this.status_msg = Some((Tone::Danger, e.message().to_owned())),
                }
                cx.notify();
            },
        );
    }

    pub fn load_import_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let spec = FilePickerSpec {
            title: None,
            filters: vec![FileFilter {
                name: "JSON / .env".to_owned(),
                extensions: vec!["json".to_owned(), "env".to_owned(), "txt".to_owned()],
            }],
            starting_dir: None,
        };
        let win = window.window_handle();
        crate::ui::prompt_pick_file(cx, spec, move |this, path, cx| {
            this.run_blocking_for_ws(
                cx,
                move |_| {
                    spanbay_desktop::core::app::read_capped(
                        &path,
                        spanbay_desktop::core::app::MAX_IMPORT_FILE_BYTES,
                        "environment import file",
                    )
                },
                move |this, res, cx| match res {
                    Ok(text) => {
                        let _ = win.update(cx, |_, window, cx| {
                            this.import_editor
                                .update(cx, |s, cx| s.set_value(text, window, cx));
                        });
                        cx.notify();
                    }
                    Err(e) => {
                        this.status_msg = Some((Tone::Danger, e.to_string()));
                        cx.notify();
                    }
                },
            );
        });
    }
}
