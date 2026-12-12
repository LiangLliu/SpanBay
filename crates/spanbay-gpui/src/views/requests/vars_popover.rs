//! Upgraded Quick Edit Variables popover for `RequestsView`:
//! - Scope filter tabs (`All | Active Env | Global`) + instant search
//! - Inline quick-edit & instant save for plain variables (Environment / Workspace Global / App Global)
//! - Unresolved `{{var}}` scanner for the active request with 1-click `+ Env` and `+ Global` define.

use std::collections::{BTreeSet, HashSet};

use gpui_kit::{Context, ParentElement as _, SharedString, Styled as _, div, px};
use spanbay_desktop::core::app::{
    DefineVariableInput, ResolvedVariable, VariableScope, environment_variable_define,
};
use spanbay_desktop::core::executor::{auth_templates, body_templates, template_tokens};
use spanbay_desktop::core::model::{RequestBody, VariableResolutionSource};
use spanbay_desktop::state::palette::contains_case_insensitive;

use crate::ui::{
    Anchor, Popover, ScrollableElement as _, Tone, UiIcon, badge, btn_icon, btn_primary,
    btn_secondary, empty_inline, h_row, menu_divider, mono_font_family, palette, pill_btn, popover,
    popover_header, search_input, tab_bar_segmented, tab_item, text_input, to_hsla, v_col,
};

use super::RequestsView;
use super::model::{RequestTabState, RequestsHandoff};

pub(super) struct UnresolvedCache {
    draft_version: u64,
    footer: Vec<String>,
    popover: Vec<String>,
}

impl UnresolvedCache {
    fn new(tab: &RequestTabState, resolved: &[ResolvedVariable]) -> Self {
        fn common(text: &str, all: &mut Vec<String>, visible: &mut BTreeSet<String>) {
            for token in template_tokens(text) {
                visible.insert(token.clone());
                all.push(token);
            }
        }

        let request = &tab.draft;
        let mut all = Vec::new();
        let mut visible = BTreeSet::new();
        common(&request.url, &mut all, &mut visible);
        for row in request.path_variables.iter().filter(|row| row.enabled) {
            all.extend(template_tokens(&row.key));
            all.extend(template_tokens(&row.value));
        }
        for row in request
            .query_params
            .iter()
            .chain(&request.headers)
            .filter(|row| row.enabled)
        {
            common(&row.key, &mut all, &mut visible);
            common(&row.value, &mut all, &mut visible);
        }
        match &request.body {
            RequestBody::RawText { content, .. } | RequestBody::Json { content } => {
                common(content, &mut all, &mut visible);
            }
            body => {
                for text in body_templates(body) {
                    all.extend(template_tokens(text));
                }
            }
        }
        for text in auth_templates(&request.auth) {
            all.extend(template_tokens(text));
        }
        let names: HashSet<&str> = resolved
            .iter()
            .filter(|variable| variable.source != VariableResolutionSource::Unresolved)
            .map(|variable| variable.name.as_str())
            .collect();
        let footer = all
            .into_iter()
            .filter(|name| !name.starts_with('$') && !names.contains(name.as_str()))
            .collect();
        let popover = visible
            .into_iter()
            .filter(|name| {
                let bare = name.strip_prefix("global.").unwrap_or(name.as_str());
                !name.starts_with('$') && !names.contains(name.as_str()) && !names.contains(bare)
            })
            .collect();
        Self {
            draft_version: tab.draft_version,
            footer,
            popover,
        }
    }
}

impl RequestsView {
    /// Persists a single plain variable edit directly from the Quick Edit popover.
    pub fn quick_save_variable(
        &mut self,
        key: String,
        value: String,
        scope: VariableScope,
        cx: &mut Context<Self>,
    ) {
        let Some(ws_id) = self.workspace_id.clone() else {
            return;
        };
        let env_id = (scope == VariableScope::Environment)
            .then(|| self.active_env_id.clone())
            .flatten();
        let key_toast = key.clone();
        let input = DefineVariableInput {
            workspace_id: ws_id,
            scope,
            owner_id: env_id,
            key,
            value,
            is_secret: false,
        };
        self.run_blocking(
            cx,
            move |state| environment_variable_define(state, input, "quick_edit"),
            move |this, res, cx| {
                match res {
                    Ok(_) => {
                        this.var_pop_edit_key = None;
                        this.reload_resolved_vars(cx);
                        crate::ui::push_toast(
                            spanbay_desktop::state::ToastKind::Success,
                            crate::ui::tr(cx).requests().vars_quick_saved(&key_toast),
                            cx,
                        );
                    }
                    Err(e) => {
                        this.status_msg = Some((Tone::Danger, e.message().to_owned()));
                    }
                }
                cx.notify();
            },
        );
    }

    fn with_unresolved<T>(&self, empty: T, read: impl FnOnce(&UnresolvedCache) -> T) -> T {
        let Some(tab) = self.active_req() else {
            return empty;
        };
        let mut cache = self.unresolved_cache.borrow_mut();
        if cache
            .as_ref()
            .is_none_or(|cached| cached.draft_version != tab.draft_version)
        {
            *cache = Some(UnresolvedCache::new(tab, &self.resolved_vars));
        }
        cache.as_ref().map_or(empty, read)
    }

    /// Returns unresolved `{{var}}` names referenced by the active request.
    #[must_use]
    pub fn active_unresolved_var_names(&self, _cx: &Context<Self>) -> Vec<String> {
        self.with_unresolved(Vec::new(), |cached| cached.footer.clone())
    }

    pub(super) fn unresolved_count(&self) -> usize {
        self.with_unresolved(0, |cached| cached.footer.len())
    }

    /// Returns unresolved names shown in the variable popover.
    #[must_use]
    pub fn active_request_unresolved_vars(&self) -> Vec<String> {
        self.with_unresolved(Vec::new(), |cached| cached.popover.clone())
    }

    pub(super) fn has_unresolved_variables(&self) -> bool {
        self.with_unresolved(false, |cached| !cached.popover.is_empty())
    }
}

pub fn render_variables_popover(view: &RequestsView, cx: &mut Context<RequestsView>) -> Popover {
    let vars_len = view.resolved_vars.len();
    let has_unresolved = view.has_unresolved_variables();
    let ent = cx.entity().clone();

    popover("req-vars-pop")
        .p(px(6.0))
        .rounded(px(10.0))
        .anchor(Anchor::TopRight)
        .trigger(pill_btn(
            "req-vars-btn",
            crate::ui::tr(cx).requests().toolbar_url_vars_2(vars_len),
            Some(UiIcon::Eye),
            has_unresolved,
        ))
        .content(move |_, _, pop_cx| {
            let pop_p = palette(pop_cx);
            let r = crate::ui::tr(pop_cx).requests();
            let (
                vars,
                unresolved,
                active_env_id,
                active_env_name,
                has_secrets,
                active_tab,
                search_input_ent,
                edit_key,
                edit_val_ent,
            ) = {
                let v = ent.read(pop_cx);
                let vars = v.resolved_vars.clone();
                let unresolved = v.active_request_unresolved_vars();
                let active_env_id = v.active_env_id.clone();
                let active_env_name = active_env_id
                    .as_deref()
                    .and_then(|id| v.environments.iter().find(|e| e.id == id))
                    .map(|e| e.name.clone());
                let has_secrets = vars.iter().any(|rv| rv.is_secret);
                (
                    vars,
                    unresolved,
                    active_env_id,
                    active_env_name,
                    has_secrets,
                    v.var_pop_tab,
                    v.var_pop_search.clone(),
                    v.var_pop_edit_key.clone(),
                    v.var_pop_edit_val.clone(),
                )
            };
            let search = search_input_ent.read(pop_cx);
            let raw_q = search.value();
            let q = raw_q.trim();

            let mut col = v_col().w(px(380.0)).max_h(px(420.0)).gap(px(6.0));
            let ent_m = ent.clone();
            let ph = pop_cx.entity().clone();
            let hdr_title = match &active_env_name {
                Some(nm) => r.vars_header_env(nm),
                None => r.vars_header_default().into(),
            };
            col = col.child(popover_header(
                SharedString::from(hdr_title),
                Some((
                    "req-vars-manage".into(),
                    SharedString::from(r.toolbar_url_edit()),
                    Box::new(move |_, window, cx| {
                        ent_m.update(cx, |this, cx| {
                            this.emit_handoff(RequestsHandoff::OpenEnvironments, cx);
                        });
                        ph.update(cx, |s, cx| s.dismiss(window, cx));
                    }),
                )),
                pop_cx,
            ));

            // Scope filter tabs + Search input
            let ent_tab = ent.clone();
            let scope_tabs = tab_bar_segmented("req-vars-scope-tabs")
                .selected_index(active_tab)
                .child(tab_item(r.vars_tab_all()))
                .child(tab_item(r.vars_tab_env()))
                .child(tab_item(r.vars_tab_global()))
                .on_click(move |idx, _, cx| {
                    ent_tab.update(cx, |this, cx| {
                        this.var_pop_tab = *idx;
                        cx.notify();
                    });
                });
            col = col.child(
                h_row().w_full().gap(px(6.0)).child(scope_tabs).child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(search_input(&search_input_ent, pop_cx)),
                ),
            );

            // Unresolved quick-define banner for current request
            if !unresolved.is_empty() {
                let mut ubox = v_col()
                    .w_full()
                    .gap(px(4.0))
                    .p(px(7.0))
                    .rounded(px(7.0))
                    .bg(to_hsla(pop_p.warn_soft))
                    .border_1()
                    .border_color(to_hsla(pop_p.warn_line.composite_over(pop_p.warn_soft)))
                    .child(
                        div()
                            .text_size(px(10.5))
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .text_color(to_hsla(pop_p.warn))
                            .child(r.vars_unresolved_heading()),
                    );
                for (u_idx, raw_name) in unresolved.iter().take(5).enumerate() {
                    let is_global_ns = raw_name.starts_with("global.");
                    let bare_key = raw_name
                        .strip_prefix("global.")
                        .unwrap_or(raw_name.as_str())
                        .to_owned();
                    let ent_e = ent.clone();
                    let ent_g = ent.clone();
                    let k_env = bare_key.clone();
                    let k_glob = bare_key.clone();
                    let has_env = active_env_id.is_some();
                    ubox = ubox.child(
                        h_row()
                            .justify_between()
                            .gap(px(6.0))
                            .child(badge(format!("{{{{{raw_name}}}}}"), Tone::Warning, pop_cx))
                            .child(
                                h_row()
                                    .gap(px(4.0))
                                    .children((!is_global_ns && has_env).then(|| {
                                        btn_secondary(
                                            SharedString::from(format!("qv-def-env-{u_idx}")),
                                            r.vars_define_env(),
                                        )
                                        .on_click(
                                            move |_, _, cx| {
                                                ent_e.update(cx, |this, cx| {
                                                    this.quick_save_variable(
                                                        k_env.clone(),
                                                        String::new(),
                                                        VariableScope::Environment,
                                                        cx,
                                                    );
                                                });
                                            },
                                        )
                                    }))
                                    .child(
                                        btn_secondary(
                                            SharedString::from(format!("qv-def-glob-{u_idx}")),
                                            r.vars_define_global(),
                                        )
                                        .on_click(
                                            move |_, _, cx| {
                                                let scope = if is_global_ns {
                                                    VariableScope::AppGlobal
                                                } else {
                                                    VariableScope::Global
                                                };
                                                ent_g.update(cx, |this, cx| {
                                                    this.quick_save_variable(
                                                        k_glob.clone(),
                                                        String::new(),
                                                        scope,
                                                        cx,
                                                    );
                                                });
                                            },
                                        ),
                                    ),
                            ),
                    );
                }
                col = col.child(ubox);
            }

            let filtered: Vec<_> = vars
                .iter()
                .filter(|v| match active_tab {
                    1 => v.source == VariableResolutionSource::Environment,
                    2 => matches!(
                        v.source,
                        VariableResolutionSource::Global
                            | VariableResolutionSource::GlobalProfile
                            | VariableResolutionSource::AppGlobal
                    ),
                    _ => true,
                })
                .filter(|v| {
                    q.is_empty()
                        || contains_case_insensitive(&v.name, q)
                        || v.value
                            .as_deref()
                            .is_some_and(|val| contains_case_insensitive(val, q))
                })
                .collect();

            let mut rows = v_col()
                .flex_1()
                .min_h_0()
                .gap(px(3.0))
                .overflow_y_scrollbar();
            if filtered.is_empty() {
                rows = rows.child(empty_inline(
                    r.toolbar_url_no_variables_defined_in_active(),
                    None,
                    None,
                    pop_cx,
                ));
            } else {
                for (idx, v) in filtered.into_iter().enumerate() {
                    let src_label = match v.source {
                        VariableResolutionSource::Environment => r.toolbar_url_env(),
                        VariableResolutionSource::Collection => r.toolbar_url_col(),
                        VariableResolutionSource::Global => r.editor_network_global(),
                        VariableResolutionSource::GlobalProfile => r.vars_src_global_profile(),
                        VariableResolutionSource::AppGlobal => r.vars_src_app_global(),
                        _ => "—",
                    };
                    let editable_scope = (!v.is_secret)
                        .then_some(match v.source {
                            VariableResolutionSource::Environment => {
                                Some(VariableScope::Environment)
                            }
                            VariableResolutionSource::Global => Some(VariableScope::Global),
                            VariableResolutionSource::AppGlobal => Some(VariableScope::AppGlobal),
                            _ => None,
                        })
                        .flatten();
                    let is_editing = edit_key
                        .as_ref()
                        .is_some_and(|(k, s)| k == &v.name && *s == v.source);

                    if is_editing && let Some(save_scope) = editable_scope {
                        let ent_s = ent.clone();
                        let ent_c = ent.clone();
                        let val_inp = edit_val_ent.clone();
                        let key_save = v.name.clone();
                        rows = rows.child(
                            h_row()
                                .gap(px(6.0))
                                .px(px(8.0))
                                .py(px(5.0))
                                .rounded(px(6.0))
                                .bg(to_hsla(pop_p.pane))
                                .child(
                                    div()
                                        .w(px(90.0))
                                        .text_xs()
                                        .font_family(mono_font_family(pop_cx))
                                        .font_weight(gpui_kit::FontWeight::MEDIUM)
                                        .truncate()
                                        .child(SharedString::from(v.name.clone())),
                                )
                                .child(div().flex_1().min_w_0().child(text_input(&val_inp)))
                                .child(
                                    btn_primary(
                                        SharedString::from(format!("qv-save-{idx}")),
                                        r.vars_quick_save(),
                                    )
                                    .on_click(
                                        move |_, _, cx| {
                                            let next_val = val_inp.read(cx).value().to_string();
                                            ent_s.update(cx, |this, cx| {
                                                this.quick_save_variable(
                                                    key_save.clone(),
                                                    next_val,
                                                    save_scope,
                                                    cx,
                                                );
                                            });
                                        },
                                    ),
                                )
                                .child(
                                    btn_icon(
                                        SharedString::from(format!("qv-cancel-{idx}")),
                                        UiIcon::Close,
                                    )
                                    .on_click(
                                        move |_, _, cx| {
                                            ent_c.update(cx, |this, cx| {
                                                this.var_pop_edit_key = None;
                                                cx.notify();
                                            });
                                        },
                                    ),
                                ),
                        );
                        continue;
                    }

                    let val_disp = if v.is_secret {
                        "•••••• (0600)".to_owned()
                    } else {
                        v.value.clone().unwrap_or_else(|| "—".into())
                    };
                    let ent_ed = ent.clone();
                    let val_inp_ed = edit_val_ent.clone();
                    let v_name = v.name.clone();
                    let v_src = v.source;
                    let v_cur = v.value.clone().unwrap_or_default();

                    rows = rows.child(
                        h_row()
                            .justify_between()
                            .gap(px(6.0))
                            .px(px(8.0))
                            .py(px(5.0))
                            .rounded(px(6.0))
                            .bg(to_hsla(pop_p.pane))
                            .child(
                                v_col()
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_family(mono_font_family(pop_cx))
                                            .font_weight(gpui_kit::FontWeight::MEDIUM)
                                            .truncate()
                                            .child(SharedString::from(v.name.clone())),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.0))
                                            .text_color(to_hsla(pop_p.muted))
                                            .truncate()
                                            .child(SharedString::from(val_disp)),
                                    ),
                            )
                            .child(badge(
                                src_label,
                                if v.is_secret {
                                    Tone::Warning
                                } else if matches!(
                                    v.source,
                                    VariableResolutionSource::Environment
                                        | VariableResolutionSource::GlobalProfile
                                ) {
                                    Tone::Accent
                                } else {
                                    Tone::Neutral
                                },
                                pop_cx,
                            ))
                            .children(editable_scope.map(|_| {
                                btn_icon(SharedString::from(format!("qv-ed-{idx}")), UiIcon::Pencil)
                                    .on_click(move |_, window, cx| {
                                        val_inp_ed.update(cx, |inp, cx| {
                                            inp.set_value(v_cur.clone(), window, cx);
                                        });
                                        ent_ed.update(cx, |this, cx| {
                                            this.var_pop_edit_key = Some((v_name.clone(), v_src));
                                            cx.notify();
                                        });
                                    })
                            })),
                    );
                }
            }

            col.child(rows).children(has_secrets.then(|| {
                v_col().child(menu_divider(pop_cx)).child(
                    div()
                        .px(px(6.0))
                        .pt(px(2.0))
                        .text_size(px(10.5))
                        .text_color(to_hsla(pop_p.warn))
                        .child(r.toolbar_url_secrets_inject_at_send_time()),
                )
            }))
        })
}

#[cfg(test)]
mod unresolved_tests {
    use super::*;
    use spanbay_desktop::core::app::request_tokens;
    use spanbay_desktop::core::model::{AuthConfig, KeyValue, Request};

    #[test]
    fn shared_scan_preserves_footer_and_popover_resolution_rules() {
        let mut request = Request::new(
            "r",
            "ws",
            "Request",
            "https://{{HOST}}/{{global.REGION}}/{{MISSING}}",
        )
        .unwrap();
        request.path_variables.push(KeyValue {
            key: "id".into(),
            value: "{{PATH_ONLY}}".into(),
            enabled: true,
            description: None,
        });
        request.body = RequestBody::Json {
            content: "{{MISSING}} {{BODY_ONLY}} {{$timestamp}}".into(),
        };
        request.auth = AuthConfig::Bearer {
            token_ref: "{{AUTH_ONLY}}".into(),
        };
        let resolved = vec![
            ResolvedVariable {
                name: "HOST".into(),
                source: VariableResolutionSource::Global,
                value: None,
                is_secret: false,
                layers: Vec::new(),
            },
            ResolvedVariable {
                name: "REGION".into(),
                source: VariableResolutionSource::Global,
                value: None,
                is_secret: false,
                layers: Vec::new(),
            },
        ];
        let expected: Vec<_> = request_tokens(&request)
            .into_iter()
            .filter(|name| {
                !name.starts_with('$') && !resolved.iter().any(|item| item.name == *name)
            })
            .collect();
        let tab = RequestTabState::from_request("tab".into(), request, false);
        let cache = UnresolvedCache::new(&tab, &resolved);
        assert_eq!(cache.footer, expected);
        assert_eq!(cache.popover, vec!["BODY_ONLY", "MISSING"]);
    }
}
