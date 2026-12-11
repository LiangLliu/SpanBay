//! Bulk `.env` Editor / Paste mode with live parse warnings, diff summary, and auto-secret
//! key suggestions for `EnvironmentsView`.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use gpui_kit::{
    AnyElement, Context, IntoElement, ParentElement as _, SharedString, Styled as _, Window, div,
    px,
};

use spanbay_desktop::core::model::EnvironmentVariable;
use spanbay_desktop::dotenv::{diff_dotenv, format_dotenv, parse_dotenv};
use spanbay_desktop::i18n::Tr;

use super::state::{EditableVarRow, EnvironmentsView, VarEditTarget};
use crate::ui::{
    Tone, UiIcon, alert_banner, badge, btn_primary, btn_secondary, card, choice_chip, code_editor,
    h_row, icon_xs, palette, section_header, to_hsla,
};

#[derive(Default)]
pub(super) struct DotenvPreview {
    warnings: Vec<String>,
    added: usize,
    updated: usize,
    unchanged: usize,
    suggested: Vec<String>,
}

impl DotenvPreview {
    fn new(text: &str, vars: &[EnvironmentVariable]) -> Self {
        let parsed = parse_dotenv(text);
        let diff = diff_dotenv(vars, &parsed.entries, false);
        let suggested = parsed
            .entries
            .iter()
            .filter(|entry| entry.likely_secret)
            .map(|entry| entry.key.clone())
            .collect();
        Self {
            warnings: parsed.warnings,
            added: diff.added.len(),
            updated: diff.updated.len(),
            unchanged: diff.unchanged.len(),
            suggested,
        }
    }
}

fn rows_to_model_vars(rows: &[EditableVarRow]) -> Vec<EnvironmentVariable> {
    rows.iter()
        .map(|row| EnvironmentVariable {
            id: row.id.clone().unwrap_or_default(),
            key: row.key.clone(),
            value: row.value.clone(),
            local_value: row.local_value.clone(),
            is_secret: row.is_secret,
            enabled: row.enabled,
            note: row.note.clone(),
        })
        .collect()
}

impl EnvironmentsView {
    pub(super) fn schedule_dotenv_preview(&mut self, cx: &mut Context<Self>) {
        let Some(target) = self.dotenv_target.filter(|_| self.dotenv_mode) else {
            return;
        };
        self.dotenv_generation = self.dotenv_generation.wrapping_add(1);
        let generation = self.dotenv_generation;
        self.dotenv_task = None;
        self.dotenv_timer = Some(cx.spawn(async move |this: gpui_kit::WeakEntity<Self>, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(150))
                .await;
            let _ = this.update(cx, |view, cx| {
                if !view.dotenv_mode
                    || view.dotenv_target != Some(target)
                    || view.dotenv_generation != generation
                {
                    return;
                }
                let text = view.dotenv_editor.read(cx).text().clone();
                let vars = rows_to_model_vars(view.vars_for(target));
                let task = crate::bridge::spawn_blocking_into(
                    cx,
                    move |_| DotenvPreview::new(&text.to_string(), &vars),
                    move |view, preview: DotenvPreview, cx| {
                        if view.dotenv_mode
                            && view.dotenv_target == Some(target)
                            && view.dotenv_generation == generation
                        {
                            view.dotenv_preview = Some(preview);
                            cx.notify();
                        }
                    },
                );
                view.dotenv_task = Some(task);
            });
        }));
    }

    pub(super) fn refresh_dotenv_preview(&mut self, target: VarEditTarget, cx: &mut Context<Self>) {
        if self.dotenv_mode && self.dotenv_target == Some(target) {
            self.schedule_dotenv_preview(cx);
        }
    }

    /// Enters Bulk `.env` mode populated from `target`'s current non-secret draft rows.
    pub fn enter_dotenv_mode(
        &mut self,
        target: VarEditTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let vars = rows_to_model_vars(self.vars_for(target));
        let text = format_dotenv(&vars, false);
        self.dotenv_secret_keys.clear();
        self.dotenv_mode = true;
        self.dotenv_target = Some(target);
        self.dotenv_preview = None;
        self.dotenv_editor
            .update(cx, |ed, cx| ed.set_value(text, window, cx));
        self.schedule_dotenv_preview(cx);
        self.inline_edit_row = None;
        cx.notify();
    }

    /// Applies the parsed `.env` text onto `target`'s draft rows (preserving omitted secrets and
    /// existing local overrides).
    pub fn apply_dotenv_to_draft(&mut self, target: VarEditTarget, cx: &mut Context<Self>) {
        let text = self.dotenv_editor.read(cx).value().to_string();
        let parsed = parse_dotenv(&text);
        let secret_overrides = self.dotenv_secret_keys.clone();
        let existing_rows = self.vars_for(target).to_vec();
        let mut by_key: HashMap<String, EditableVarRow> = existing_rows
            .into_iter()
            .map(|r| (r.key.clone(), r))
            .collect();

        let mut next_rows: Vec<EditableVarRow> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();

        for entry in parsed.entries {
            seen.insert(entry.key.clone());
            let mark_secret = secret_overrides.contains(&entry.key)
                || by_key.get(&entry.key).is_some_and(|prev| prev.is_secret);
            if let Some(mut prev) = by_key.remove(&entry.key) {
                prev.is_secret = mark_secret;
                prev.enabled = true;
                if mark_secret {
                    if !entry.value.is_empty() {
                        prev.value = Some(entry.value);
                        prev.has_secret = true;
                    }
                    prev.local_value = None;
                } else {
                    prev.value = Some(entry.value);
                    prev.has_secret = false;
                    prev.secret_hint = None;
                }
                next_rows.push(prev);
            } else {
                let is_secret = mark_secret;
                next_rows.push(EditableVarRow {
                    id: None,
                    key: entry.key,
                    value: Some(entry.value.clone()),
                    local_value: None,
                    is_secret,
                    has_secret: is_secret && !entry.value.is_empty(),
                    secret_hint: None,
                    enabled: true,
                    note: entry.note,
                });
            }
        }

        // Preserve existing secrets and disabled rows that weren't in the plain `.env` text.
        for prev in self.vars_for(target).iter() {
            if !seen.contains(&prev.key) && (prev.is_secret || !prev.enabled) {
                next_rows.push(prev.clone());
            }
        }

        *self.vars_for_mut(target) = next_rows;
        self.mark_target_dirty(target);
        self.dotenv_mode = false;
        self.status_msg = Some((
            Tone::Success,
            Tr(self.lang)
                .environments()
                .vars_dotenv_applied()
                .to_owned(),
        ));
        cx.notify();
    }
}

pub fn render_bulk_dotenv_editor(
    view: &EnvironmentsView,
    target: VarEditTarget,
    cx: &mut Context<EnvironmentsView>,
) -> AnyElement {
    let p = palette(cx);
    let ev = Tr(view.lang).environments();
    let empty = DotenvPreview::default();
    let preview = view
        .dotenv_preview
        .as_ref()
        .filter(|_| view.dotenv_target == Some(target))
        .unwrap_or(&empty);

    let mut box_card = card(cx)
        .p(px(14.0))
        .gap(px(10.0))
        .child(section_header(
            ev.vars_mode_dotenv(),
            Some(
                badge(
                    ev.vars_dotenv_diff(preview.added, preview.updated, preview.unchanged),
                    Tone::Accent,
                    cx,
                )
                .into_any_element(),
            ),
            cx,
        ))
        .child(
            div()
                .text_xs()
                .text_color(to_hsla(p.muted))
                .child(ev.vars_dotenv_hint()),
        )
        .child(
            div()
                .w_full()
                .h(px(240.0))
                .child(code_editor(&view.dotenv_editor)),
        );

    if !preview.warnings.is_empty() {
        let warn_summary = format!(
            "{}: {}",
            ev.vars_dotenv_warnings(preview.warnings.len()),
            preview
                .warnings
                .iter()
                .take(3)
                .map(String::as_str)
                .collect::<Vec<_>>()
                .join(" · ")
        );
        box_card = box_card.child(alert_banner(Tone::Warning, warn_summary, None, cx));
    }

    if !preview.suggested.is_empty() {
        let mut chips = h_row().gap(px(6.0)).flex_wrap().child(
            div()
                .text_xs()
                .text_color(to_hsla(p.warn))
                .child(ev.vars_dotenv_auto_secrets()),
        );
        for key in &preview.suggested {
            let active = view.dotenv_secret_keys.contains(key);
            let k_toggle = key.clone();
            chips = chips.child(
                choice_chip(
                    SharedString::from(format!("dotenv-sec-{key}")),
                    key.clone(),
                    active,
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !this.dotenv_secret_keys.remove(&k_toggle) {
                        this.dotenv_secret_keys.insert(k_toggle.clone());
                    }
                    cx.notify();
                })),
            );
        }
        box_card = box_card.child(chips);
    }

    box_card = box_card.child(
        h_row()
            .w_full()
            .justify_end()
            .gap(px(8.0))
            .child(
                btn_secondary("dotenv-cancel", Tr(view.lang).common().cancel()).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.dotenv_mode = false;
                        cx.notify();
                    }),
                ),
            )
            .child(
                btn_primary("dotenv-apply", ev.vars_dotenv_apply())
                    .icon(icon_xs(UiIcon::Check))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.apply_dotenv_to_draft(target, cx);
                    })),
            ),
    );

    box_card.into_any_element()
}

#[cfg(test)]
#[cfg(feature = "test-support")]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use gpui_kit::{TestAppContext, VisualTestContext};
    use spanbay_desktop::core::app::settings_get_impl;
    use spanbay_desktop::runtime::DesktopRuntime;
    use spanbay_desktop::theme::PaletteId;

    use super::{EnvironmentsView, VarEditTarget};
    use crate::bridge::CoreBridge;
    use crate::ui::apply_palette;

    #[gpui_kit::test]
    fn dotenv_preview_uses_latest_edit_and_apply_never_uses_a_stale_preview(
        cx: &mut TestAppContext,
    ) {
        cx.background_executor.allow_parking();
        let rt = Arc::new(DesktopRuntime::open_in_memory().unwrap());
        let settings = settings_get_impl(rt.state());
        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(CoreBridge::new(Arc::clone(&rt)));
            apply_palette(PaletteId::Slate, false, &settings.appearance, cx);
        });
        let (view, visual) =
            cx.add_window_view(|window, cx| EnvironmentsView::new(None, window, cx));
        let wait_for = |visual: &mut VisualTestContext,
                        predicate: &dyn Fn(&EnvironmentsView) -> bool| {
            for _ in 0..80 {
                visual
                    .background_executor
                    .advance_clock(Duration::from_millis(20));
                visual.run_until_parked();
                if visual.update(|_, cx| predicate(view.read(cx))) {
                    return true;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            false
        };
        assert!(wait_for(visual, &|v| v.app_globals_dto.is_some()));
        visual.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.enter_dotenv_mode(VarEditTarget::AppGlobals, window, cx);
                v.dotenv_editor
                    .update(cx, |ed, cx| ed.set_value("OLD=1", window, cx));
                v.dotenv_editor.update(cx, |ed, cx| {
                    ed.set_value("A=1\nAPI_TOKEN=secret\nBROKEN", window, cx)
                });
            })
        });
        assert!(wait_for(visual, &|v| v
            .dotenv_preview
            .as_ref()
            .is_some_and(|preview| {
                preview.added == 2
                    && !preview.warnings.is_empty()
                    && preview.suggested == ["API_TOKEN"]
            })));
        visual.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.dotenv_editor
                    .update(cx, |ed, cx| ed.set_value("LATEST=value", window, cx));
                v.apply_dotenv_to_draft(VarEditTarget::AppGlobals, cx);
                assert!(
                    v.app_globals_draft
                        .iter()
                        .any(|row| row.key == "LATEST" && row.value.as_deref() == Some("value"))
                );
                assert!(
                    !v.app_globals_draft
                        .iter()
                        .any(|row| row.key == "OLD" || row.key == "API_TOKEN")
                );
            })
        });
        rt.shutdown_blocking();
    }

    #[gpui_kit::test]
    fn set_workspace_cancels_tasks_and_ignores_stale_workspace_callbacks(cx: &mut TestAppContext) {
        use spanbay_desktop::core::model::{Environment, Workspace};
        cx.background_executor.allow_parking();
        let rt = Arc::new(DesktopRuntime::open_in_memory().unwrap());
        let ws1 = Workspace::new("ws-env-1", "WS1").unwrap();
        let ws2 = Workspace::new("ws-env-2", "WS2").unwrap();
        let env1 = Environment::new("env-1", ws1.id.as_str(), "EnvOne").unwrap();
        let env2 = Environment::new("env-2", ws2.id.as_str(), "EnvTwo").unwrap();
        {
            let store = rt.state().db().conn().unwrap();
            spanbay_desktop::core::store::write(&store, |tx| {
                spanbay_desktop::core::store::workspace::save_workspace(tx, &ws1)
            })
            .unwrap();
            spanbay_desktop::core::store::write(&store, |tx| {
                spanbay_desktop::core::store::workspace::save_workspace(tx, &ws2)
            })
            .unwrap();
            spanbay_desktop::core::store::write(&store, |tx| {
                spanbay_desktop::core::store::workspace::save_environment(tx, &env1)
            })
            .unwrap();
            spanbay_desktop::core::store::write(&store, |tx| {
                spanbay_desktop::core::store::workspace::save_environment(tx, &env2)
            })
            .unwrap();
        }
        let settings = settings_get_impl(rt.state());
        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(CoreBridge::new(Arc::clone(&rt)));
            apply_palette(PaletteId::Slate, false, &settings.appearance, cx);
        });
        let (view, visual) = cx.add_window_view(|window, cx| {
            EnvironmentsView::new(Some("ws-env-1".into()), window, cx)
        });
        let wait_for = |visual: &mut VisualTestContext,
                        predicate: &dyn Fn(&EnvironmentsView) -> bool| {
            for _ in 0..80 {
                visual
                    .background_executor
                    .advance_clock(Duration::from_millis(20));
                visual.run_until_parked();
                if visual.update(|_, cx| predicate(view.read(cx))) {
                    return true;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            false
        };
        visual.update(|_, cx| {
            view.update(cx, |v, cx| {
                v.set_workspace(Some("ws-env-2".into()), cx);
            })
        });
        assert!(wait_for(visual, &|v| {
            v.envs_task.is_none() && v.environments.iter().any(|e| e.name == "EnvTwo")
        }));
        visual.update(|_, cx| {
            view.update(cx, |v, cx| {
                assert!(v.environments.iter().all(|e| e.name != "EnvOne"));
                v.reload_environments("ws-env-1".into(), cx);
            })
        });
        assert!(wait_for(visual, &|v| v.envs_task.is_none()));
        visual.update(|_, cx| {
            let v = view.read(cx);
            assert!(v.environments.iter().any(|e| e.name == "EnvTwo"));
            assert!(v.environments.iter().all(|e| e.name != "EnvOne"));
        });
        rt.shutdown_blocking();
    }
}
