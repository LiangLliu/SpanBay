//! Skill scanning, folder management, import, enable/disable, and removal actions for
//! `AgentSettingsView`.

use super::AgentSettingsView;
use crate::ui::Tone;
use gpui_kit::{Context, PathPromptOptions, SharedString};
use spanbay_desktop::core::app::{
    agent_skill_entries_impl, agent_skill_import_impl, agent_skill_remove_impl,
    agent_skill_set_enabled_impl, reveal_path_impl,
};

impl AgentSettingsView {
    pub(super) fn rescan_skills(&mut self, cx: &mut Context<Self>) {
        self.run_blocking(
            cx,
            |state| agent_skill_entries_impl(state, None),
            move |this, res, cx| match res {
                Ok(entries) => {
                    let count = entries.len();
                    this.skill_entries = entries;
                    this.skills_page = this
                        .skills_page
                        .min(this.skill_entries.len().div_ceil(50).saturating_sub(1));
                    this.flash = Some((
                        Tone::Success,
                        crate::ui::tr(cx)
                            .settings()
                            .actions_records_scan_finished_skill_s_found(count),
                    ));
                    this.reload_all(cx);
                }
                Err(err) => {
                    this.flash = Some((Tone::Danger, err.message().to_owned()));
                    cx.notify();
                }
            },
        );
    }

    pub(super) fn pick_and_add_skill_dir(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(SharedString::from(
                crate::ui::tr(cx).settings().skills_add_title(),
            )),
        });
        let id = self.pending_tasks.alloc_id();
        let task = cx.spawn(async move |weak, cx| {
            if let Ok(Ok(Some(paths))) = rx.await
                && let Some(dir) = paths.into_iter().next()
            {
                let path_str = dir.to_string_lossy().into_owned();
                let _ = weak.update(cx, |this, cx| {
                    this.add_skill_dir(path_str, cx);
                });
            }
            let _ = weak.update(cx, |this, _| {
                this.pending_tasks.complete(id);
            });
        });
        self.pending_tasks.insert(id, task);
    }

    pub(super) fn add_skill_dir(&mut self, path_str: String, cx: &mut Context<Self>) {
        self.mutate_ai_from_store(
            None,
            move |current| {
                let mut dirs = current.ai.agent.skill_dirs.clone();
                if dirs.contains(&path_str) {
                    return Ok(None);
                }
                dirs.push(path_str);
                Ok(Some(serde_json::json!({ "agent": { "skill_dirs": dirs } })))
            },
            |_, _, _| {},
            cx,
        );
    }

    pub(super) fn remove_skill_dir(&mut self, path: &str, cx: &mut Context<Self>) {
        let target = path.to_owned();
        self.mutate_ai_from_store(
            None,
            move |current| {
                let dirs: Vec<String> = current
                    .ai
                    .agent
                    .skill_dirs
                    .iter()
                    .filter(|d| d.as_str() != target)
                    .cloned()
                    .collect();
                if dirs.len() == current.ai.agent.skill_dirs.len() {
                    return Ok(None);
                }
                Ok(Some(serde_json::json!({ "agent": { "skill_dirs": dirs } })))
            },
            |_, _, _| {},
            cx,
        );
    }

    pub(super) fn reveal_folder(&mut self, path: String, cx: &mut Context<Self>) {
        let expanded = spanbay_desktop::core::agent::skills::expand_home(&path);
        let abs = expanded.to_string_lossy().into_owned();
        self.run_blocking(
            cx,
            move |state| reveal_path_impl(state, &abs),
            |this, res, cx| {
                if let Err(err) = res {
                    this.flash = Some((Tone::Danger, err.message().to_owned()));
                    cx.notify();
                }
            },
        );
    }

    pub(super) fn pick_and_import_skill(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(SharedString::from(
                crate::ui::tr(cx)
                    .settings()
                    .actions_records_choose_a_folder_containing_skill(),
            )),
        });
        let id = self.pending_tasks.alloc_id();
        let task = cx.spawn(async move |weak, cx| {
            if let Ok(Ok(Some(paths))) = rx.await
                && let Some(dir) = paths.into_iter().next()
            {
                let path_str = dir.to_string_lossy().into_owned();
                let _ = weak.update(cx, |this, cx| {
                    this.run_blocking(
                        cx,
                        move |state| agent_skill_import_impl(state, &path_str),
                        move |this, res, cx| match res {
                            Ok(sk) => {
                                this.flash = Some((
                                    Tone::Success,
                                    crate::ui::tr(cx)
                                        .settings()
                                        .actions_records_imported_skill(sk.name),
                                ));
                                this.reload_all(cx);
                            }
                            Err(err) => {
                                this.flash = Some((Tone::Danger, err.message().to_owned()));
                                cx.notify();
                            }
                        },
                    );
                });
            }
            let _ = weak.update(cx, |this, _| {
                this.pending_tasks.complete(id);
            });
        });
        self.pending_tasks.insert(id, task);
    }

    pub(super) fn toggle_skill(&mut self, name: String, enabled: bool, cx: &mut Context<Self>) {
        self.run_blocking(
            cx,
            move |state| agent_skill_set_enabled_impl(state, &name, enabled, None),
            |this, res, cx| match res {
                Ok(()) => this.reload_all(cx),
                Err(err) => {
                    this.flash = Some((Tone::Danger, err.message().to_owned()));
                    cx.notify();
                }
            },
        );
    }

    pub(super) fn remove_imported_skill(&mut self, name: String, cx: &mut Context<Self>) {
        let label = name.clone();
        self.run_blocking(
            cx,
            move |state| agent_skill_remove_impl(state, &name),
            move |this, res, cx| match res {
                Ok(()) => {
                    this.skill_confirm_delete_name = None;
                    this.flash = Some((
                        Tone::Warning,
                        crate::ui::tr(cx)
                            .settings()
                            .actions_records_removed_imported_skill(label),
                    ));
                    this.reload_all(cx);
                }
                Err(err) => {
                    this.flash = Some((Tone::Danger, err.message().to_owned()));
                    cx.notify();
                }
            },
        );
    }
}
