//! Dual-section master sidebar pane for `EnvironmentsView`:
//! - **App Global**: Global Profiles (with inline quick list & active badge) and Global Vault
//! - **Current Workspace**: Environments (with color dots, active/guard/proxy badges), Globals,
//!   Cookies, and TLS Certificates.

use gpui_kit::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    Styled as _, div, px,
};

use spanbay_desktop::i18n::Tr;

use crate::ui::{
    ScrollableElement as _, Tone, UiIcon, badge, btn_icon, btn_secondary, empty_inline, h_row,
    icon_xs, list_row, master_pane, meta_pill, palette, pane_footer, pane_header, search_input,
    section_heading, to_hsla, v_col,
};
use crate::views::global_ref_picker::env_color_dot;

use super::state::{EnvModal, EnvResourceTab, EnvironmentsView, PendingNavTransition};

pub fn render_env_sidebar(
    view: &EnvironmentsView,
    cx: &mut Context<EnvironmentsView>,
) -> AnyElement {
    let p = palette(cx);
    let ev = Tr(view.lang).environments();
    let search = view.env_search_input.read(cx);
    let raw_q = search.value();
    let q = raw_q.trim();

    let filtered: Vec<_> = view
        .environments
        .iter()
        .filter(|e| {
            q.is_empty() || spanbay_desktop::state::palette::contains_case_insensitive(&e.name, q)
        })
        .collect();

    let actions = h_row()
        .gap(px(4.0))
        .child(
            btn_icon("env-import-btn", UiIcon::Upload)
                .tooltip(ev.sidebar_import_postman_environment_json())
                .on_click(cx.listener(|this, _, window, cx| {
                    this.import_editor
                        .update(cx, |s, cx| s.set_value("", window, cx));
                    this.active_modal = Some(EnvModal::ImportEnv);
                    cx.notify();
                })),
        )
        .child(
            btn_secondary("env-new-btn", ev.sidebar_new())
                .icon(icon_xs(UiIcon::Plus))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.open_create_env_modal(window, cx);
                })),
        )
        .into_any_element();

    // Without a workspace only the app-global part stays: no workspace "New" / "Import".
    let header = pane_header(
        ev.sidebar_environments(),
        view.workspace_id.is_some().then_some(actions),
        Some(search_input(&view.env_search_input, cx).into_any_element()),
        cx,
    );

    let mut list = v_col().w_full().p(px(8.0)).gap(px(4.0));

    // === Section 1: App Global (Global Profiles + Global Vault) ===
    list = list.child(
        h_row()
            .w_full()
            .justify_between()
            .px(px(6.0))
            .pb(px(2.0))
            .child(section_heading(ev.sidebar_app_global(), cx))
            .child(
                btn_icon("prof-sidebar-new", UiIcon::Plus)
                    .tooltip(ev.global_new_profile())
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_create_profile_modal(window, cx);
                    })),
            ),
    );

    let prof_tab_active = view.resource_tab == EnvResourceTab::GlobalProfiles;
    list = list.child(
        list_row(
            "env-global-profiles-tab",
            prof_tab_active && view.selected_profile_id.is_none(),
            cx,
            cx.listener(|this, _, _, cx| {
                this.request_transition(
                    PendingNavTransition::ResourceTab(EnvResourceTab::GlobalProfiles),
                    cx,
                );
            }),
        )
        .py(px(6.0))
        .child(icon_xs(UiIcon::Globe))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(px(13.0))
                .font_weight(gpui_kit::FontWeight::MEDIUM)
                .text_color(to_hsla(p.ink))
                .truncate()
                .child(ev.sidebar_global_profiles()),
        )
        .children(
            (!view.global_profiles.is_empty())
                .then(|| meta_pill(view.global_profiles.len().to_string(), cx)),
        ),
    );

    // Quick-select list of Global Profiles right under Global Profiles heading.
    for prof in &view.global_profiles {
        let pid = prof.id.clone();
        let selected =
            prof_tab_active && view.selected_profile_id.as_deref() == Some(prof.id.as_str());
        let mut prow = list_row(
            SharedString::from(format!("prof-row-{}", prof.id)),
            selected,
            cx,
            cx.listener(move |this, _, _, cx| {
                this.request_transition(PendingNavTransition::SelectProfile(pid.clone()), cx);
            }),
        )
        .pl(px(18.0))
        .py(px(5.0))
        .gap(px(6.0))
        .child(env_color_dot(prof.color, 7.0, cx))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_xs()
                .font_weight(gpui_kit::FontWeight::MEDIUM)
                .text_color(to_hsla(p.ink))
                .truncate()
                .child(prof.name.clone()),
        )
        .children(
            prof.is_active
                .then(|| badge(ev.sidebar_active(), Tone::Success, cx)),
        );
        if selected && view.profile_dirty {
            prow = prow.child(
                div()
                    .size(px(6.0))
                    .rounded(px(999.0))
                    .bg(to_hsla(p.accent))
                    .flex_shrink_0(),
            );
        }
        list = list.child(prow);
    }

    let vault_selected = view.resource_tab == EnvResourceTab::GlobalVault;
    let mut vault_row = list_row(
        "env-global-vault-tab",
        vault_selected,
        cx,
        cx.listener(|this, _, _, cx| {
            this.request_transition(
                PendingNavTransition::ResourceTab(EnvResourceTab::GlobalVault),
                cx,
            );
        }),
    )
    .py(px(6.0))
    .child(icon_xs(UiIcon::Key))
    .child(
        div()
            .flex_1()
            .min_w_0()
            .text_size(px(13.0))
            .font_weight(gpui_kit::FontWeight::MEDIUM)
            .text_color(to_hsla(p.ink))
            .truncate()
            .child(ev.sidebar_global_vault()),
    )
    .children(
        (!view.app_globals_draft.is_empty())
            .then(|| meta_pill(view.app_globals_draft.len().to_string(), cx)),
    );
    if vault_selected && view.app_globals_dirty {
        vault_row = vault_row.child(
            div()
                .size(px(6.0))
                .rounded(px(999.0))
                .bg(to_hsla(p.accent))
                .flex_shrink_0(),
        );
    }
    list = list.child(vault_row);

    if view.workspace_id.is_some() {
        list = render_workspace_sections(view, list, filtered, cx);
    }
    render_sidebar_frame(view, header, list, cx)
}

fn render_workspace_sections(
    view: &EnvironmentsView,
    mut list: gpui_kit::Div,
    filtered: Vec<&spanbay_desktop::core::app::EnvironmentDto>,
    cx: &mut Context<EnvironmentsView>,
) -> gpui_kit::Div {
    let p = palette(cx);
    let ev = Tr(view.lang).environments();
    // === Section 2: Current Workspace Environments ===
    list = list
        .child(
            div()
                .my(px(6.0))
                .w_full()
                .h(px(1.0))
                .bg(to_hsla(p.line.composite_over(p.pane))),
        )
        .child(
            div()
                .px(px(6.0))
                .pb(px(2.0))
                .child(section_heading(ev.sidebar_workspace_section(), cx)),
        );

    if filtered.is_empty() {
        list = list.child(empty_inline(
            if view.environments.is_empty() {
                ev.sidebar_no_environments_yet()
            } else {
                ev.sidebar_no_matching_environments()
            },
            Some(SharedString::from(
                ev.sidebar_create_dev_staging_prod_environments(),
            )),
            None,
            cx,
        ));
    } else {
        for env in filtered {
            let eid = env.id.clone();
            let active = view.resource_tab == EnvResourceTab::Environments
                && view.selected_env_id.as_deref() == Some(env.id.as_str());
            let is_workspace_active = view.active_env_id.as_deref() == Some(env.id.as_str());
            let secret_count = env.variables.iter().filter(|v| v.is_secret).count();
            let sub = if secret_count > 0 {
                ev.sidebar_vars_secrets_count(env.variables.len(), secret_count)
            } else {
                ev.sidebar_vars_count(env.variables.len())
            };

            let mut row = list_row(
                SharedString::from(format!("env-row-{}", env.id)),
                active,
                cx,
                cx.listener(move |this, _, _, cx| {
                    this.request_transition(PendingNavTransition::SelectEnv(eid.clone()), cx);
                }),
            )
            .items_start()
            .py(px(7.0))
            .child(
                v_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(3.0))
                    .child(
                        h_row()
                            .w_full()
                            .justify_between()
                            .gap(px(5.0))
                            .child(
                                h_row()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(6.0))
                                    .child(env_color_dot(env.color, 7.0, cx))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_size(px(13.0))
                                            .font_weight(gpui_kit::FontWeight::MEDIUM)
                                            .text_color(to_hsla(p.ink))
                                            .truncate()
                                            .child(env.name.clone()),
                                    ),
                            )
                            .children(
                                is_workspace_active
                                    .then(|| badge(ev.sidebar_active(), Tone::Success, cx)),
                            )
                            .children(
                                (!env.proxy_url.trim().is_empty())
                                    .then(|| badge(ev.sidebar_proxy_badge(), Tone::Accent, cx)),
                            )
                            .children(
                                env.confirm_before_send
                                    .then(|| badge(ev.sidebar_guard(), Tone::Warning, cx)),
                            ),
                    )
                    .child(meta_pill(sub, cx)),
            );
            if active && view.env_dirty {
                row = row.child(
                    div()
                        .size(px(6.0))
                        .mt(px(5.0))
                        .rounded(px(999.0))
                        .bg(to_hsla(p.accent))
                        .flex_shrink_0(),
                );
            }
            list = list.child(row);
        }
    }

    // === Workspace Shared resources (Globals, Cookies, TLS Certificates) ===
    let shared_items = [
        (
            EnvResourceTab::Globals,
            UiIcon::Layers,
            ev.globals_title(),
            view.globals_draft.len(),
        ),
        (
            EnvResourceTab::Cookies,
            UiIcon::Cookie,
            "Cookies",
            view.cookies.len(),
        ),
        (
            EnvResourceTab::Certificates,
            UiIcon::Shield,
            ev.sidebar_tls_certificates(),
            view.certificates.len(),
        ),
    ];
    list = list
        .child(
            div()
                .my(px(6.0))
                .w_full()
                .h(px(1.0))
                .bg(to_hsla(p.line.composite_over(p.pane))),
        )
        .child(
            div()
                .px(px(6.0))
                .pb(px(4.0))
                .child(section_heading(ev.sidebar_workspace_shared(), cx)),
        );
    for (tab, ic, label, count) in shared_items {
        let selected = view.resource_tab == tab;
        list = list.child(
            list_row(
                SharedString::from(format!("env-shared-{}", tab.index())),
                selected,
                cx,
                cx.listener(move |this, _, _, cx| {
                    this.request_transition(PendingNavTransition::ResourceTab(tab), cx);
                }),
            )
            .py(px(6.0))
            .child(icon_xs(ic))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(13.0))
                    .font_weight(gpui_kit::FontWeight::MEDIUM)
                    .text_color(to_hsla(p.ink))
                    .truncate()
                    .child(label),
            )
            .children((count > 0).then(|| meta_pill(count.to_string(), cx))),
        );
    }

    list
}

fn render_sidebar_frame(
    view: &EnvironmentsView,
    header: gpui_kit::Div,
    list: gpui_kit::Div,
    cx: &mut Context<EnvironmentsView>,
) -> AnyElement {
    let p = palette(cx);
    let ev = Tr(view.lang).environments();
    let footer = pane_footer(
        div()
            .text_size(px(11.0))
            .text_color(to_hsla(p.muted))
            .child(ev.sidebar_environments_2(view.environments.len())),
        Some(
            btn_icon("env-refresh-btn", UiIcon::Refresh)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.reload_global_context(cx);
                    if let Some(ws) = this.workspace_id.clone() {
                        this.reload_environments(ws, cx);
                    }
                }))
                .into_any_element(),
        ),
        cx,
    );

    master_pane(
        header,
        div()
            .id("env-sidebar-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scrollbar()
            .child(list),
        Some(footer.into_any_element()),
        cx,
    )
    .into_any_element()
}
