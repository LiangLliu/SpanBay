//! Shell-level Global Profile & Outbound Network Switcher popover, centralized active environment
//! synchronization, and live `EnvironmentsChanged` / `GlobalContextChanged` event fan-out.

use gpui_kit::{Context, ParentElement as _, SharedString, Styled as _, Window, div, px};
use spanbay_desktop::core::app::{ProxyTestOutcome, global_context_get, global_profile_activate};
use spanbay_desktop::core::model::{EnvColor, ProfileProxyMode};
use spanbay_desktop::core::proxy_url;
use spanbay_desktop::state::{EnvironmentResourceTarget, NavModule, SettingsSection, ToastKind};

use crate::bridge::spawn_blocking_into;
use crate::ui::{
    Anchor, Disableable as _, Popover, ProxyModeChoice, StatusShape, Tone, UiIcon, badge,
    btn_primary, btn_secondary, h_row, icon_xs, menu_divider, menu_item, menu_option, palette,
    popover, popover_header, settings_sub_well, spinner_xs, status_indicator, tab_bar_segmented,
    tab_item, text_input, titlebar_icon_btn, titlebar_pill_btn, to_hsla, tr, v_col,
};
use crate::views::global_ref_picker::{env_color_dot, env_color_hsla};

use super::AppShell;
use super::titlebar::compact_proxy_host;

impl AppShell {
    /// Reloads the app-global profiles & vault snapshot used by the titlebar switcher.
    pub fn refresh_global_context(&mut self, cx: &mut Context<Self>) {
        self.global_context_task = Some(spawn_blocking_into(
            cx,
            global_context_get,
            |this, res, cx| {
                this.global_context_task = None;
                if let Ok(snap) = res {
                    this.global_context = Some(snap);
                    cx.notify();
                }
            },
        ));
    }

    /// Activates (or clears, with `None`) the single app-global profile from the titlebar switcher.
    pub fn activate_global_profile(
        &mut self,
        profile_id: Option<String>,
        profile_name: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.proxy_test_gen = self.proxy_test_gen.wrapping_add(1);
        self.proxy_testing = false;
        self.proxy_test_result = None;
        self.pending_tasks.spawn_blocking(
            cx,
            move |state| global_profile_activate(state, profile_id, false),
            move |this, res, cx| match res {
                Ok(_) => {
                    this.refresh_global_context(cx);
                    let sh = tr(cx).shell();
                    let msg = match &profile_name {
                        Some(name) => sh.global_switched_profile(name),
                        None => sh.global_cleared_profile().to_owned(),
                    };
                    this.push_toast_auto(ToastKind::Success, msg, None, cx);
                    cx.notify();
                }
                Err(err) => {
                    this.push_toast_auto(ToastKind::Error, err.message().to_owned(), None, cx);
                }
            },
        );
    }

    /// Single source of truth for switching the active workspace environment across all modules
    /// and persisting it per-workspace in `UiLocalState`.
    pub fn set_active_environment(&mut self, env_id: Option<String>, cx: &mut Context<Self>) {
        self.state.active_environment_id = env_id.clone();
        if let Some(ws_id) = &self.state.active_workspace_id {
            self.local_ui
                .set_active_environment_for(ws_id, env_id.clone());
        }
        self.modules.set_active_environment(env_id, cx);
        self.persist_local(cx);
        cx.notify();
    }

    /// Handles live `EnvironmentsChanged` and `GlobalContextChanged` events from core so every
    /// mounted view refreshes immediately after scripts, sync, Quick Edit, or profile switches.
    pub(super) fn on_live_context_event(
        &mut self,
        envs_changed: bool,
        global_changed: bool,
        cx: &mut Context<Self>,
    ) {
        if global_changed {
            self.refresh_global_context(cx);
        }
        if envs_changed || global_changed {
            self.modules
                .refresh_after_context_change(envs_changed, global_changed, cx);
            cx.notify();
        }
    }

    /// Jumps to `Environments › Global Profiles` or `Environments › Global Vault`.
    pub fn open_global_resource(
        &mut self,
        target: EnvironmentResourceTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ws_id = self.state.active_workspace_id.clone();
        let active_env = self.state.active_environment_id.clone();
        self.navigate(NavModule::Environments, cx);
        self.modules
            .open_environment_resource(ws_id, active_env, target, window, cx);
        cx.notify();
    }
}

fn describe_network_label(effective_proxy: &str, sh: spanbay_desktop::i18n::Shell) -> String {
    match ProxyModeChoice::from_proxy_url(effective_proxy) {
        ProxyModeChoice::System => sh.global_network_system().to_owned(),
        ProxyModeChoice::Direct => sh.global_network_direct().to_owned(),
        ProxyModeChoice::Custom => compact_proxy_host(effective_proxy),
    }
}

fn describe_profile_proxy(
    mode: ProfileProxyMode,
    proxy_url: &str,
    sh: spanbay_desktop::i18n::Shell,
) -> String {
    match mode {
        ProfileProxyMode::Inherit => sh.proxy_mode_system_title().to_owned(),
        ProfileProxyMode::System => sh.global_network_system().to_owned(),
        ProfileProxyMode::Direct => sh.global_network_direct().to_owned(),
        ProfileProxyMode::Custom => compact_proxy_host(proxy_url),
    }
}

/// Renders the upgraded Titlebar Global Profile & Network Switcher pill and popover.
pub(super) fn render_global_profile_popover(
    shell: &AppShell,
    cx: &mut Context<AppShell>,
) -> Popover {
    let sh = tr(cx).shell();
    let active_profile_meta = shell
        .global_context
        .as_ref()
        .and_then(|s| s.active_profile.as_ref())
        .map(|p| (p.color, p.name.clone()));
    let effective_proxy = shell
        .global_context
        .as_ref()
        .map(|s| s.effective_proxy.as_str())
        .unwrap_or(shell.state.settings.network.proxy_url.as_str());
    let shell_ent = cx.entity().clone();

    let pill_color = active_profile_meta
        .as_ref()
        .map_or(EnvColor::Slate, |(col, _)| *col);
    let profile_label = active_profile_meta.as_ref().map_or_else(
        || sh.global_default_profile().to_owned(),
        |(_, name)| name.clone(),
    );
    let has_active_profile = active_profile_meta.is_some();
    let net_label = describe_network_label(effective_proxy, sh);
    let tooltip_text = sh.global_tooltip(&profile_label, &net_label);
    let show_pill_text = has_active_profile
        || !matches!(
            ProxyModeChoice::from_proxy_url(effective_proxy),
            ProxyModeChoice::System
        );

    let trigger_el = if show_pill_text {
        let label = if has_active_profile {
            profile_label.clone()
        } else {
            net_label.clone()
        };
        let dot = if has_active_profile {
            Some(env_color_hsla(pill_color, cx))
        } else {
            Some(match ProxyModeChoice::from_proxy_url(effective_proxy) {
                ProxyModeChoice::Custom => to_hsla(palette(cx).ok),
                ProxyModeChoice::Direct => to_hsla(palette(cx).warn),
                ProxyModeChoice::System => to_hsla(palette(cx).muted),
            })
        };
        titlebar_pill_btn("tb-proxy-trigger", dot, label, has_active_profile, cx)
            .tooltip(SharedString::from(tooltip_text))
    } else {
        titlebar_icon_btn(
            "tb-proxy-trigger",
            UiIcon::Globe,
            Some(env_color_hsla(pill_color, cx)),
            cx,
        )
        .tooltip(SharedString::from(tooltip_text))
    };

    popover("tb-proxy-popover")
        .p(px(6.0))
        .rounded(px(10.0))
        .anchor(Anchor::TopRight)
        .trigger(trigger_el)
        .content(move |_, _, pop_cx| {
            let pp = palette(pop_cx);
            let t = tr(pop_cx);
            let sh = t.shell();
            let c = t.common();
            let (
                profiles,
                vault_count,
                active_id,
                settings_mode,
                no_proxy_count,
                testing,
                test_result,
                proxy_input,
            ) = {
                let s = shell_ent.read(pop_cx);
                let snap = s.global_context.as_ref();
                let profiles = snap.map(|g| g.profiles.clone()).unwrap_or_default();
                let vault_count = snap.map_or(0, |g| g.app_globals.variables.len());
                let active_id = snap
                    .and_then(|g| g.active_profile.as_ref())
                    .map(|p| p.id.clone());
                let settings_mode =
                    ProxyModeChoice::from_proxy_url(&s.state.settings.network.proxy_url);
                let no_proxy_count = s.state.settings.network.no_proxy.len();
                (
                    profiles,
                    vault_count,
                    active_id,
                    settings_mode,
                    no_proxy_count,
                    s.proxy_testing,
                    s.proxy_test_result.clone(),
                    s.proxy_url_input.clone(),
                )
            };
            let e_prof = shell_ent.clone();
            let p_prof = pop_cx.entity().clone();
            let mut menu = v_col().w(px(332.0)).gap(px(6.0));
            menu = menu.child(popover_header(
                sh.global_title(),
                Some((
                    "tb-global-manage".into(),
                    sh.global_manage_profiles().into(),
                    Box::new(move |_, window, cx| {
                        e_prof.update(cx, |this, cx| {
                            this.open_global_resource(
                                EnvironmentResourceTarget::GlobalProfiles,
                                window,
                                cx,
                            );
                        });
                        p_prof.update(cx, |st, cx| st.dismiss(window, cx));
                    }),
                )),
                pop_cx,
            ));

            // 1. Default (no profile) option
            let e_def = shell_ent.clone();
            let p_def = pop_cx.entity().clone();
            menu = menu.child(
                menu_option(
                    "tb-profile-default",
                    active_id.is_none(),
                    pop_cx,
                    move |_, window, cx| {
                        e_def.update(cx, |this, cx| {
                            this.activate_global_profile(None, None, cx);
                        });
                        p_def.update(cx, |st, cx| st.dismiss(window, cx));
                    },
                )
                .justify_between()
                .child(
                    h_row()
                        .gap(px(8.0))
                        .min_w_0()
                        .flex_1()
                        .child(env_color_dot(EnvColor::Slate, 7.0, pop_cx))
                        .child(
                            v_col()
                                .min_w_0()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(gpui_kit::FontWeight::MEDIUM)
                                        .child(sh.global_default_profile()),
                                )
                                .child(
                                    div()
                                        .text_size(px(10.5))
                                        .text_color(to_hsla(pp.muted))
                                        .truncate()
                                        .child(sh.global_no_profile_desc()),
                                ),
                        ),
                )
                .children(active_id.is_none().then(|| {
                    div()
                        .text_color(to_hsla(pp.accent))
                        .child(icon_xs(UiIcon::Check))
                })),
            );

            // 2. Saved Global Profiles
            for prof in &profiles {
                let is_sel = active_id.as_deref() == Some(prof.id.as_str());
                let pid = prof.id.clone();
                let pname = prof.name.clone();
                let e_p = shell_ent.clone();
                let p_p = pop_cx.entity().clone();
                let summary = describe_profile_proxy(prof.proxy_mode, &prof.proxy_url, sh);
                menu = menu.child(
                    menu_option(
                        SharedString::from(format!("tb-profile-{}", prof.id)),
                        is_sel,
                        pop_cx,
                        move |_, window, cx| {
                            e_p.update(cx, |this, cx| {
                                this.activate_global_profile(
                                    Some(pid.clone()),
                                    Some(pname.clone()),
                                    cx,
                                );
                            });
                            p_p.update(cx, |st, cx| st.dismiss(window, cx));
                        },
                    )
                    .justify_between()
                    .child(
                        h_row()
                            .gap(px(8.0))
                            .min_w_0()
                            .flex_1()
                            .child(env_color_dot(prof.color, 7.0, pop_cx))
                            .child(
                                v_col()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(gpui_kit::FontWeight::MEDIUM)
                                            .truncate()
                                            .child(SharedString::from(prof.name.clone())),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(10.5))
                                            .text_color(to_hsla(pp.muted))
                                            .truncate()
                                            .child(SharedString::from(summary)),
                                    ),
                            ),
                    )
                    .children(is_sel.then(|| {
                        div()
                            .text_color(to_hsla(pp.accent))
                            .child(icon_xs(UiIcon::Check))
                    })),
                );
            }

            // 3. Quick links: Global Vault + Network Settings
            let e_vault = shell_ent.clone();
            let p_vault = pop_cx.entity().clone();
            let e_net = shell_ent.clone();
            let p_net = pop_cx.entity().clone();
            menu = menu
                .child(menu_divider(pop_cx))
                .child(menu_item(
                    "tb-global-vault",
                    UiIcon::Key,
                    sh.global_open_vault(vault_count),
                    false,
                    pop_cx,
                    move |_, window, cx| {
                        e_vault.update(cx, |this, cx| {
                            this.open_global_resource(
                                EnvironmentResourceTarget::GlobalVault,
                                window,
                                cx,
                            );
                        });
                        p_vault.update(cx, |st, cx| st.dismiss(window, cx));
                    },
                ))
                .child(menu_item(
                    "tb-proxy-open-settings",
                    UiIcon::Settings,
                    sh.proxy_network_settings(),
                    false,
                    pop_cx,
                    move |_, window, cx| {
                        e_net.update(cx, |this, cx| {
                            this.open_settings_section(SettingsSection::Network, cx);
                        });
                        p_net.update(cx, |st, cx| st.dismiss(window, cx));
                    },
                ));

            // 4. Quick default proxy override & connectivity test
            let e_mode = shell_ent.clone();
            let e_cus = shell_ent.clone();
            let e_tst = shell_ent.clone();
            let mode_idx = match settings_mode {
                ProxyModeChoice::System => 0,
                ProxyModeChoice::Direct => 1,
                ProxyModeChoice::Custom => 2,
            };
            let quick_mode_seg = tab_bar_segmented("tb-proxy-mode-seg")
                .selected_index(mode_idx)
                .child(tab_item(sh.proxy_mode_system_title()))
                .child(tab_item(sh.global_network_direct()))
                .child(tab_item(c.custom()))
                .on_click(move |idx, _, cx| match *idx {
                    0 => e_mode.update(cx, |this, cx| {
                        this.set_global_proxy_url(String::new(), cx);
                    }),
                    1 => e_mode.update(cx, |this, cx| {
                        this.set_global_proxy_url(proxy_url::DIRECT.to_owned(), cx);
                    }),
                    _ => e_mode.update(cx, |this, cx| {
                        this.apply_custom_global_proxy(cx);
                    }),
                });

            menu = menu.child(
                settings_sub_well(pop_cx)
                    .p(px(9.0))
                    .gap(px(7.0))
                    .child(
                        h_row()
                            .justify_between()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                    .text_color(to_hsla(pp.muted))
                                    .child(sh.global_quick_proxy()),
                            )
                            .children(
                                (settings_mode == ProxyModeChoice::Custom)
                                    .then(|| badge(c.active(), Tone::Accent, pop_cx)),
                            ),
                    )
                    .child(quick_mode_seg)
                    .child(
                        h_row()
                            .w_full()
                            .gap(px(6.0))
                            .child(div().flex_1().min_w_0().child(text_input(&proxy_input)))
                            .child(btn_primary("tb-proxy-apply", c.apply()).on_click(
                                move |_, _, cx| {
                                    e_cus.update(cx, |this, cx| {
                                        this.apply_custom_global_proxy(cx);
                                    });
                                },
                            )),
                    )
                    .child(
                        h_row()
                            .justify_between()
                            .gap(px(6.0))
                            .child(
                                h_row()
                                    .gap(px(5.0))
                                    .child(status_indicator(
                                        match settings_mode {
                                            ProxyModeChoice::System => StatusShape::Ok,
                                            ProxyModeChoice::Custom => StatusShape::Live,
                                            ProxyModeChoice::Direct => StatusShape::Idle,
                                        },
                                        pop_cx,
                                    ))
                                    .child(
                                        div()
                                            .text_size(px(10.5))
                                            .text_color(to_hsla(pp.muted))
                                            .child(if no_proxy_count > 0 {
                                                sh.proxy_bypass_count(no_proxy_count)
                                            } else {
                                                sh.proxy_supported_schemes().to_owned()
                                            }),
                                    ),
                            )
                            .child(
                                btn_secondary("tb-proxy-test", sh.proxy_test_btn())
                                    .disabled(testing)
                                    .on_click(move |_, _, cx| {
                                        e_tst.update(cx, |this, cx| {
                                            this.test_global_proxy(cx);
                                        });
                                    }),
                            ),
                    ),
            );

            if testing {
                menu = menu.child(
                    h_row().gap(px(6.0)).px(px(8.0)).child(spinner_xs()).child(
                        div()
                            .text_size(px(11.0))
                            .text_color(to_hsla(pp.muted))
                            .child(sh.proxy_testing()),
                    ),
                );
            } else if let Some(res) = &test_result {
                let (tone, msg) = match res.outcome {
                    ProxyTestOutcome::Connected => (
                        Tone::Success,
                        sh.proxy_test_connected(&res.route, res.elapsed_ms),
                    ),
                    ProxyTestOutcome::ProxyAuth => (Tone::Warning, sh.proxy_test_auth().to_owned()),
                    _ => (Tone::Danger, sh.proxy_test_failed(res.elapsed_ms)),
                };
                menu = menu.child(div().px(px(4.0)).child(badge(msg, tone, pop_cx)));
            }

            menu
        })
}
