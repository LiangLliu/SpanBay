//! Settings › About page (`SettingsSection::About`, D-244).
//!
//! Displays two focused areas with live core data loaded off the UI thread:
//! 1. Build identity (version, build date, dev badge, licence, and optional repository links);
//! 2. Runtime environment (core & schema versions, OS/arch/renderer, secret store probe,
//!    and read-only gateway/provider summary).

mod environment;

use std::time::Duration;

use gpui_kit::{
    Context, InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Task, Window, div, px,
};
use spanbay_desktop::core::app::{
    AppInfoDto, ShellInfo, app_info_impl, llm_provider_list_impl, system_open_external_impl,
};
use spanbay_desktop::core::llm::gateway::GatewayState;
use spanbay_desktop::core::model::settings::Language;
use spanbay_desktop::i18n::Tr;
use spanbay_desktop::services::clipboard;

use crate::bridge::spawn_blocking_into;
use crate::ui::{
    Tone, UiIcon, alert_banner, app_icon, badge, btn_ghost, h_row, icon_xs, palette, to_hsla, v_col,
};

pub(super) const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
pub(super) const BUILD_DATE: &str = env!("SPANBAY_BUILD_DATE");
pub(super) const GIT_SHA: &str = env!("SPANBAY_GIT_SHA");

fn current_shell_info() -> ShellInfo {
    let renderer = if cfg!(target_os = "macos") {
        "GPUI (Metal)"
    } else if cfg!(target_os = "linux") {
        "GPUI (Vulkan)"
    } else {
        "GPUI"
    };
    ShellInfo {
        app_version: APP_VERSION.to_owned(),
        renderer: renderer.to_owned(),
    }
}

#[derive(Debug, Clone)]
pub(super) struct AboutSnapshot {
    pub info: AppInfoDto,
    pub gateway_running: bool,
    pub gateway_port: u16,
    pub gateway_lan: bool,
    pub enabled_providers: usize,
    pub total_providers: usize,
}

pub struct AboutSettingsView {
    pub(super) loading: bool,
    pub(super) snapshot: Option<AboutSnapshot>,
    pub(super) load_error: Option<String>,
    version_copied: bool,
    link_error: Option<String>,
    version_reset_task: Option<Task<()>>,
    refresh_task: Option<Task<()>>,
    copy_task: Option<Task<()>>,
    link_task: Option<Task<()>>,
}

impl AboutSettingsView {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let mut view = Self {
            loading: true,
            snapshot: None,
            load_error: None,
            version_copied: false,
            link_error: None,
            version_reset_task: None,
            refresh_task: None,
            copy_task: None,
            link_task: None,
        };
        view.refresh(cx);
        view
    }

    /// Probes live runtime environment facts on Tokio's blocking pool.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.loading = true;
        cx.notify();
        let shell = current_shell_info();
        self.refresh_task = Some(spawn_blocking_into(
            cx,
            move |state| {
                let info = app_info_impl(state, &shell)?;
                let gateway = state.llm().gateway.status(state.llm());
                let gateway_running = matches!(gateway.state, GatewayState::Running);
                let providers = llm_provider_list_impl(state).unwrap_or_default();
                let total_providers = providers.len();
                let enabled_providers = providers.iter().filter(|p| p.enabled).count();
                Ok::<AboutSnapshot, spanbay_desktop::core::error::AppError>(AboutSnapshot {
                    info,
                    gateway_running,
                    gateway_port: gateway.port,
                    gateway_lan: gateway.lan,
                    enabled_providers,
                    total_providers,
                })
            },
            |this, res, cx| {
                this.refresh_task = None;
                this.loading = false;
                match res {
                    Ok(snap) => {
                        this.snapshot = Some(snap);
                        this.load_error = None;
                    }
                    Err(err) => {
                        this.load_error = Some(err.message().to_owned());
                    }
                }
                cx.notify();
            },
        ));
    }

    fn copy_version(&mut self, cx: &mut Context<Self>) {
        let mut text = format!("SpanBay v{APP_VERSION} ({BUILD_DATE})");
        if cfg!(debug_assertions) && !GIT_SHA.is_empty() {
            text.push_str(&format!(" [{GIT_SHA}]"));
        }
        self.copy_task = Some(spawn_blocking_into(
            cx,
            move |_| clipboard::set_text(&text),
            |this, res, cx| {
                this.copy_task = None;
                if res.is_ok() {
                    this.version_copied = true;
                    this.version_reset_task = Some(cx.spawn(async move |weak, cx| {
                        cx.background_executor()
                            .timer(Duration::from_millis(2000))
                            .await;
                        let _ = weak.update(cx, |v, cx| {
                            v.version_copied = false;
                            cx.notify();
                        });
                    }));
                    cx.notify();
                } else if let Err(err) = res {
                    let msg = crate::ui::tr(cx).common().copy_failed(err.message());
                    crate::ui::push_toast(spanbay_desktop::state::ToastKind::Error, msg, cx);
                }
            },
        ));
    }

    fn open_external(&mut self, url: String, cx: &mut Context<Self>) {
        self.link_error = None;
        self.link_task = Some(spawn_blocking_into(
            cx,
            move |_| system_open_external_impl(&url),
            |this, res, cx| {
                this.link_task = None;
                if let Err(err) = res {
                    this.link_error = Some(err.message().to_owned());
                    cx.notify();
                }
            },
        ));
    }

    fn render_identity_card(&self, lang: Language, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let version_line = Tr(lang).settings().about_version(APP_VERSION, BUILD_DATE);
        let licence_line = Tr(lang).settings().about_licence().to_owned();
        let release_notes = self
            .snapshot
            .as_ref()
            .map(|s| s.info.release_notes_url.as_str())
            .filter(|u| !u.is_empty())
            .map(str::to_owned);
        let issue_tracker = self
            .snapshot
            .as_ref()
            .map(|s| s.info.issue_tracker_url.as_str())
            .filter(|u| !u.is_empty())
            .map(str::to_owned);

        let (chip_bg, chip_border, chip_fg) = if self.version_copied {
            (
                to_hsla(p.ok_soft),
                to_hsla(p.ok_line.composite_over(p.ok_soft)),
                to_hsla(p.ok),
            )
        } else {
            (
                to_hsla(p.sunken),
                to_hsla(p.line_strong.composite_over(p.sunken)),
                to_hsla(p.ink_2),
            )
        };
        let hover_bg = to_hsla(p.hover.composite_over(p.sunken));

        let version_chip = h_row()
            .id("about-version-copy")
            .gap(px(4.0))
            .px(px(8.0))
            .py(px(2.0))
            .rounded(px(6.0))
            .bg(chip_bg)
            .border_1()
            .border_color(chip_border)
            .text_xs()
            .font_weight(gpui_kit::FontWeight::MEDIUM)
            .text_color(chip_fg)
            .cursor_pointer()
            .hover(move |s| s.bg(hover_bg))
            .on_click(cx.listener(|this, _, _, cx| this.copy_version(cx)))
            .child(SharedString::from(if self.version_copied {
                crate::ui::tr(cx).settings().about_copied_2().to_owned()
            } else {
                format!("v{APP_VERSION}")
            }))
            .child(icon_xs(if self.version_copied {
                UiIcon::Check
            } else {
                UiIcon::Copy
            }));

        let mut title_row = h_row()
            .gap(px(8.0))
            .flex_wrap()
            .child(
                div()
                    .text_lg()
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .text_color(to_hsla(p.ink))
                    .child("SpanBay"),
            )
            .child(version_chip);

        if cfg!(debug_assertions) {
            title_row = title_row.child(badge(
                Tr(lang).settings().about_dev().to_owned(),
                Tone::Warning,
                cx,
            ));
            if !GIT_SHA.is_empty() {
                title_row = title_row.child(badge(GIT_SHA.to_owned(), Tone::Neutral, cx));
            }
        }

        let mut footer = h_row()
            .pt(px(12.0))
            .mt(px(14.0))
            .border_t_1()
            .border_color(to_hsla(p.line.composite_over(p.surface)))
            .justify_between()
            .flex_wrap()
            .gap(px(10.0))
            .child(
                h_row()
                    .gap(px(8.0))
                    .flex_wrap()
                    .text_xs()
                    .text_color(to_hsla(p.faint))
                    .child(SharedString::from(licence_line))
                    .child("·")
                    .child(
                        crate::ui::tr(cx)
                            .settings()
                            .about_no_account_no_cloud_sync(),
                    ),
            );

        if release_notes.is_some() || issue_tracker.is_some() {
            let mut links = h_row().gap(px(6.0));
            if let Some(url) = release_notes {
                links = links.child(
                    btn_ghost(
                        "about-link-releases",
                        crate::ui::tr(cx).settings().about_release_notes(),
                    )
                    .icon(icon_xs(UiIcon::ExternalLink))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open_external(url.clone(), cx);
                    })),
                );
            }
            if let Some(url) = issue_tracker {
                links = links.child(
                    btn_ghost(
                        "about-link-issues",
                        crate::ui::tr(cx).settings().about_issue_tracker(),
                    )
                    .icon(icon_xs(UiIcon::ExternalLink))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open_external(url.clone(), cx);
                    })),
                );
            }
            footer = footer.child(links);
        }

        let mut body = v_col()
            .child(
                h_row()
                    .items_start()
                    .gap(px(16.0))
                    .child(app_icon(56.0))
                    .child(
                        v_col()
                            .flex_1()
                            .min_w_0()
                            .gap(px(4.0))
                            .child(title_row)
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(to_hsla(p.muted))
                                    .child(SharedString::from(version_line)),
                            )
                            .child(
                                div()
                                    .pt(px(2.0))
                                    .text_xs()
                                    .text_color(to_hsla(p.ink_2))
                                    .child(
                                        crate::ui::tr(cx)
                                            .settings()
                                            .about_local_first_desktop_api_workbench(),
                                    ),
                            ),
                    ),
            )
            .child(footer);

        if let Some(err) = &self.link_error {
            body = body.child(div().pt(px(8.0)).child(alert_banner(
                Tone::Danger,
                err.clone(),
                None,
                cx,
            )));
        }

        div()
            .w_full()
            .p(px(20.0))
            .rounded(px(10.0))
            .bg(to_hsla(p.surface))
            .border_1()
            .border_color(to_hsla(p.line_strong.composite_over(p.pane)))
            .child(body)
    }
}

impl Render for AboutSettingsView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let lang = crate::ui::active_language(cx);

        v_col()
            .w_full()
            .gap(px(20.0))
            .pb(px(24.0))
            .child(self.render_identity_card(lang, cx))
            .child(environment::render_environment_section(self, lang, cx))
    }
}
