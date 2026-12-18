//! Web search configuration, API key secret persistence, and live search test actions for
//! `AgentSettingsView`.

use gpui_kit::{Context, Window};
use spanbay_desktop::core::model::settings::{SearchBackend, SettingsSection as CoreSection};
use spanbay_desktop::core::{
    app::{ai_search_test, settings_secret_set, settings_update},
    model::settings::policy::SettingsSecret,
};

use crate::ui::Tone;

use super::AgentSettingsView;

impl AgentSettingsView {
    pub(super) fn invalidate_search_test(&mut self) {
        self.search_test_gen = self.search_test_gen.wrapping_add(1);
        self.search_testing = false;
        self.search_test_result = None;
    }

    pub(super) fn commit_searxng_url(&mut self, cx: &mut Context<Self>) {
        let url = self.searxng_url_input.read(cx).value().trim().to_owned();
        if url != self.settings.ai.search.searxng_base_url {
            self.invalidate_search_test();
        }
        self.patch_ai_for_field(
            Some("searxng_base_url"),
            serde_json::json!({ "search": { "searxng_base_url": url } }),
            None,
            cx,
        );
    }

    pub(super) fn save_search_secret(
        &mut self,
        secret: SettingsSecret,
        clear: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let err_key = match secret {
            SettingsSecret::SearchTavily => "search_tavily",
            SettingsSecret::SearchBrave => "search_brave",
        };
        let (val, target_input) = if clear {
            (String::new(), None)
        } else {
            let ent = match secret {
                SettingsSecret::SearchTavily => self.tavily_key_input.clone(),
                SettingsSecret::SearchBrave => self.brave_key_input.clone(),
            };
            let typed = ent.read(cx).value().trim().to_owned();
            if typed.is_empty() {
                return;
            }
            (typed, Some(ent))
        };
        self.invalidate_search_test();
        let win_h = window.window_handle();
        let expected = val.clone();
        self.pending_tasks.spawn_blocking(
            cx,
            move |state| settings_secret_set(state, secret, &val),
            move |this, res, cx| match res {
                Ok(_) => {
                    this.field_errors.remove(err_key);
                    if let Some(ent) = target_input {
                        let _ = win_h.update(cx, |_, w, cx| {
                            ent.update(cx, |s, cx| {
                                if s.value().trim() == expected {
                                    s.set_value("", w, cx);
                                }
                            });
                        });
                    }
                    this.flash = Some((
                        Tone::Success,
                        if clear {
                            crate::ui::tr(cx).settings().actions_search_key_removed()
                        } else {
                            crate::ui::tr(cx)
                                .settings()
                                .actions_search_key_saved_locally()
                        }
                        .to_owned(),
                    ));
                    this.reload_all(cx);
                }
                Err(err) => {
                    this.field_errors.insert(err_key, err.message().to_owned());
                    cx.notify();
                }
            },
        );
    }

    pub(super) fn test_search_backend(&mut self, cx: &mut Context<Self>) {
        if self.search_testing {
            return;
        }
        self.search_test_gen = self.search_test_gen.wrapping_add(1);
        let generation = self.search_test_gen;
        let draft_url = self.searxng_url_input.read(cx).value().trim().to_owned();
        if draft_url != self.settings.ai.search.searxng_base_url {
            self.search_testing = true;
            self.search_test_result = None;
            cx.notify();
            let patch = serde_json::json!({ "search": { "searxng_base_url": draft_url } });
            self.enqueue_ai_update(
                cx,
                move |state| settings_update(state, CoreSection::Ai, &patch),
                move |this, res, _is_latest, cx| {
                    if this.search_test_gen != generation {
                        return;
                    }
                    match res {
                        Ok(next) => {
                            this.field_errors.remove("searxng_base_url");
                            this.settings = next;
                            this.run_search_test_now(generation, cx);
                        }
                        Err(err) => {
                            this.search_testing = false;
                            this.field_errors
                                .insert("searxng_base_url", err.message().to_owned());
                            cx.notify();
                        }
                    }
                },
            );
            return;
        }
        self.search_testing = true;
        self.search_test_result = None;
        cx.notify();
        self.run_search_test_now(generation, cx);
    }

    fn run_search_test_now(&mut self, generation: u64, cx: &mut Context<Self>) {
        let backend: SearchBackend = self.settings.ai.search.backend;
        self.pending_tasks.spawn_async(
            cx,
            move |state| async move { ai_search_test(&state, backend).await },
            move |this, res, cx| {
                if this.search_test_gen != generation {
                    return;
                }
                this.search_testing = false;
                match res {
                    Ok(dto) => this.search_test_result = Some(dto),
                    Err(err) => this.flash = Some((Tone::Danger, err.message().to_owned())),
                }
                cx.notify();
            },
        );
    }
}
