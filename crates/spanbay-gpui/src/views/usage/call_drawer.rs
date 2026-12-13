//! Slide-over Call Detail Drawer (`WindowExt::open_sheet`) for inspecting `LogDetailDto`,
//! replaying, copying cURL / diagnostics, and handing off to AI Requests or Chat.

use std::sync::Arc;
use std::sync::atomic::AtomicU64;

use spanbay_desktop::core::agent::dto::ContextRef;
use spanbay_desktop::core::app::{
    AppState, DiagnosticsBundleInput, LogDetailDto, llm_diagnostics_bundle_impl, llm_log_curl_impl,
    llm_log_delete_capture_impl, llm_log_get_impl, llm_log_open_in_api_client_impl,
    settings_get_impl,
};
use spanbay_desktop::core::llm::capture::CurlKind;
use spanbay_desktop::core::llm::gateway::replay::ReplayMode;
use spanbay_desktop::core::model::settings::Language;
use spanbay_desktop::i18n::Tr;
use spanbay_desktop::i18n::resolve_language;

use crate::bridge::{TaskBag, runtime};
use crate::ui::{
    ScrollableElement as _, Tone, UiIcon, WindowExt as _, alert_banner, badge, btn_ghost, btn_icon,
    btn_primary, btn_secondary, card, h_row, icon_xs, meta_pill, palette, section_header,
    subtab_strip, tab_bar_underline, tab_item, to_hsla, v_col,
};
use gpui_kit::{
    Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _, Render, Styled as _,
    Task, Window, div, px,
};

use super::call_drawer_tabs::{
    render_frames_section, render_overview_section, render_payloads_section, render_reply_section,
};
use super::state::{UsageHandoff, UsageView, source_label};
use crate::views::chat::facts_context;
use crate::views::gateway::{GatewayHandoff, GatewayView};

/// Which module owns the open [`CallDetailSheet`] so replay, capture deletion, and
/// Request / Agent handoffs route back cleanly without duplicating the drawer.
#[derive(Clone)]
pub enum CallDetailHost {
    Usage(Entity<UsageView>),
    Gateway(Entity<GatewayView>),
}

impl CallDetailHost {
    pub(super) fn notify_changed(&self, cx: &mut gpui_kit::App) {
        match self {
            Self::Usage(ent) => ent.update(cx, |p, cx| p.reload_all(cx)),
            Self::Gateway(ent) => ent.update(cx, |g, cx| {
                g.reload_all(cx);
                g.reload_traffic_page(false, cx);
            }),
        }
    }

    fn open_in_requests(
        &self,
        draft: spanbay_desktop::core::llm::capture::ApiClientDraft,
        cx: &mut gpui_kit::App,
    ) {
        match self {
            Self::Usage(ent) => ent.update(cx, |p, cx| {
                p.pending_handoff
                    .set(Some(UsageHandoff::OpenAiRequest(Box::new(draft))));
                cx.notify();
            }),
            Self::Gateway(ent) => ent.update(cx, |g, cx| {
                g.pending_handoff
                    .set(Some(GatewayHandoff::OpenAiRequest(Box::new(draft))));
                cx.notify();
            }),
        }
    }

    fn ask_agent(
        &self,
        title: String,
        prompt: &'static str,
        context: ContextRef,
        cx: &mut gpui_kit::App,
    ) {
        match self {
            Self::Usage(ent) => ent.update(cx, |p, cx| {
                p.pending_handoff.set(Some(UsageHandoff::AskAgent {
                    title,
                    prompt,
                    context,
                }));
                cx.notify();
            }),
            Self::Gateway(ent) => ent.update(cx, |g, cx| {
                g.pending_handoff.set(Some(GatewayHandoff::AskAgent {
                    title,
                    prompt,
                    context,
                }));
                cx.notify();
            }),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum DrawerTab {
    #[default]
    Overview,
    Reply,
    Payloads,
    Frames,
}

impl DrawerTab {
    const ALL: [Self; 4] = [Self::Overview, Self::Reply, Self::Payloads, Self::Frames];

    const fn index(self) -> usize {
        match self {
            Self::Overview => 0,
            Self::Reply => 1,
            Self::Payloads => 2,
            Self::Frames => 3,
        }
    }

    const fn from_index(idx: usize) -> Self {
        match idx {
            1 => Self::Reply,
            2 => Self::Payloads,
            3 => Self::Frames,
            _ => Self::Overview,
        }
    }

    const fn label(self, lang: Language) -> &'static str {
        let u = Tr(lang).usage();
        match self {
            Self::Overview => u.usage_call_drawer_overview(),
            Self::Reply => u.usage_call_drawer_merged_reply(),
            Self::Payloads => u.usage_call_drawer_payloads(),
            Self::Frames => u.usage_call_drawer_sse_frames(),
        }
    }
}

pub struct CallDetailSheet {
    pub(super) state_ref: AppState,
    pub(super) host: CallDetailHost,
    pub lang: Language,
    pub detail: LogDetailDto,
    tab: DrawerTab,
    pub(super) replay_id: Option<String>,
    pub(super) replay_starting: bool,
    pub(super) replay_seq: Arc<AtomicU64>,
    pub(super) replay_output: String,
    pub(super) confirm_redacted_replay: Option<ReplayMode>,
    pub(super) status_note: Option<(Tone, String)>,
    pending_close: bool,
    pub(super) replay_task: Option<Task<()>>,
    pub(super) pending_tasks: TaskBag,
}

impl CallDetailSheet {
    pub fn new(
        host: CallDetailHost,
        detail: LogDetailDto,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let state_ref = runtime(cx).state_cloned();
        let lang = resolve_language(settings_get_impl(&state_ref).general.language);
        Self {
            state_ref,
            host,
            lang,
            detail,
            tab: DrawerTab::Overview,
            replay_id: None,
            replay_starting: false,
            replay_seq: Arc::new(AtomicU64::new(0)),
            replay_output: String::new(),
            confirm_redacted_replay: None,
            status_note: None,
            pending_close: false,
            replay_task: None,
            pending_tasks: TaskBag::default(),
        }
    }

    fn copy_curl(&mut self, kind: CurlKind, cx: &mut Context<Self>) {
        let id = self.detail.entry.id;
        self.pending_tasks.spawn_blocking(
            cx,
            move |state| llm_log_curl_impl(state, id, kind),
            |this, res, cx| {
                match res {
                    Ok(out) => {
                        let msg = Tr(this.lang)
                            .usage()
                            .usage_call_drawer_copied_redacted_curl();
                        crate::ui::copy_with_feedback(&out.text, msg, cx);
                    }
                    Err(e) => this.status_note = Some((Tone::Danger, e.message().to_owned())),
                }
                cx.notify();
            },
        );
    }

    fn copy_diagnostics(&mut self, cx: &mut Context<Self>) {
        let input = DiagnosticsBundleInput {
            include_provider_addresses: false,
            include_bodies_of: Some(self.detail.entry.id),
            language: Some(self.lang),
        };
        self.pending_tasks.spawn_blocking(
            cx,
            move |state| llm_diagnostics_bundle_impl(state, input),
            |this, res, cx| {
                match res {
                    Ok(bundle) => {
                        let msg = Tr(this.lang)
                            .usage()
                            .usage_call_drawer_copied_diagnostics_bundle();
                        crate::ui::copy_with_feedback(&bundle, msg, cx);
                    }
                    Err(e) => this.status_note = Some((Tone::Danger, e.message().to_owned())),
                }
                cx.notify();
            },
        );
    }

    fn delete_capture(&mut self, cx: &mut Context<Self>) {
        let id = self.detail.entry.id;
        self.pending_tasks.spawn_blocking(
            cx,
            move |state| {
                llm_log_delete_capture_impl(state, id)?;
                llm_log_get_impl(state, id)
            },
            |this, res, cx| {
                match res {
                    Ok(updated) => {
                        this.detail = updated;
                        this.status_note = Some((
                            Tone::Success,
                            Tr(this.lang)
                                .usage()
                                .usage_call_drawer_deleted_capture_for_this_call()
                                .to_owned(),
                        ));
                        this.host.notify_changed(cx);
                    }
                    Err(e) => this.status_note = Some((Tone::Danger, e.message().to_owned())),
                }
                cx.notify();
            },
        );
    }

    fn open_in_requests(&mut self, cx: &mut Context<Self>) {
        let id = self.detail.entry.id;
        self.pending_tasks.spawn_blocking(
            cx,
            move |state| llm_log_open_in_api_client_impl(state, id),
            |this, res, cx| {
                match res {
                    Ok(draft) => {
                        this.host.open_in_requests(draft, cx);
                        this.pending_close = true;
                    }
                    Err(e) => this.status_note = Some((Tone::Danger, e.message().to_owned())),
                }
                cx.notify();
            },
        );
    }
    fn ask_agent(&mut self, cx: &mut Context<Self>) {
        let e = &self.detail.entry;
        let dash = || "—".to_owned();
        let mut facts = vec![
            ("log_id", e.id.to_string()),
            ("model", e.requested_model.clone()),
            (
                "upstream_model",
                e.upstream_model.clone().unwrap_or_else(dash),
            ),
            ("provider", e.provider_name.clone().unwrap_or_else(dash)),
            ("status", format!("{} ({})", e.status, e.outcome)),
            ("latency", format!("{} ms", e.latency_ms)),
            ("ttft", e.ttft_ms.map_or_else(dash, |ms| format!("{ms} ms"))),
            (
                "tokens",
                format!(
                    "in {} / out {} / cached {}",
                    e.input_tokens.unwrap_or(0),
                    e.output_tokens.unwrap_or(0),
                    e.cached_tokens.unwrap_or(0)
                ),
            ),
        ];
        if let Some(err) = &e.error {
            facts.push(("error", err.clone()));
        }
        let reply = self.detail.merged_reply.as_ref().map(|r| r.text.clone());
        let title = format!("Log row: #{} {} {}", e.id, e.status, e.requested_model);
        let prompt = Tr(self.lang).usage().usage_drawer_ask_agent_prompt();
        let context = facts_context(&title, &facts, reply);
        self.host.ask_agent(title, prompt, context, cx);
        self.pending_close = true;
        cx.notify();
    }
}

impl Render for CallDetailSheet {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.lang = crate::ui::active_language(cx);
        if self.pending_close {
            self.pending_close = false;
            self.stop_replay(cx);
            window.close_sheet(cx);
        }
        let p = palette(cx);
        let e = &self.detail.entry;
        let status_tone = if e.outcome == "canceled" {
            Tone::Neutral
        } else if e.status >= 200 && e.status < 300 {
            Tone::Success
        } else {
            Tone::Danger
        };

        let header = h_row()
            .w_full()
            .justify_between()
            .px(px(16.0))
            .py(px(12.0))
            .border_b_1()
            .border_color(to_hsla(p.line.composite_over(p.surface)))
            .child(
                h_row()
                    .gap(px(8.0))
                    .flex_1()
                    .min_w_0()
                    .child(badge(e.status.to_string(), status_tone, cx))
                    .child(
                        div()
                            .text_sm()
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .text_color(to_hsla(p.ink))
                            .truncate()
                            .child(format!("#{} · {}", e.id, e.requested_model)),
                    )
                    .child(meta_pill(source_label(&e.source, self.lang), cx)),
            )
            .child(
                btn_icon("u-drawer-close", UiIcon::Close).on_click(cx.listener(
                    |this, _, window, cx| {
                        this.stop_replay(cx);
                        window.close_sheet(cx);
                    },
                )),
            );

        let action_bar = h_row()
            .w_full()
            .px(px(16.0))
            .py(px(8.0))
            .gap(px(6.0))
            .flex_wrap()
            .bg(to_hsla(p.pane))
            .border_b_1()
            .border_color(to_hsla(p.line.composite_over(p.pane)))
            .child(
                btn_primary(
                    "u-dr-open-req",
                    Tr(self.lang).usage().usage_call_drawer_open_in_requests(),
                )
                .icon(icon_xs(UiIcon::Send))
                .on_click(cx.listener(|this, _, _, cx| this.open_in_requests(cx))),
            )
            .child(
                btn_secondary(
                    "u-dr-ask-ai",
                    Tr(self.lang).usage().usage_call_drawer_ask_agent(),
                )
                .icon(icon_xs(UiIcon::Chat))
                .on_click(cx.listener(|this, _, _, cx| this.ask_agent(cx))),
            )
            .child(if self.replay_id.is_some() || self.replay_starting {
                btn_secondary(
                    "u-dr-stop-replay",
                    Tr(self.lang).usage().usage_call_drawer_stop_replay(),
                )
                .icon(icon_xs(UiIcon::Stop))
                .on_click(cx.listener(|this, _, _, cx| this.stop_replay(cx)))
            } else {
                btn_secondary("u-dr-replay", Tr(self.lang).usage().drawer_replay())
                    .icon(icon_xs(UiIcon::Play))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.start_replay(ReplayMode::Replay, false, cx);
                    }))
            })
            .children(self.detail.curl_gateway.available.then(|| {
                btn_ghost(
                    "u-dr-curl-gw",
                    Tr(self.lang).usage().usage_call_drawer_curl_gw(),
                )
                .on_click(cx.listener(|this, _, _, cx| this.copy_curl(CurlKind::Gateway, cx)))
            }))
            .children(self.detail.curl_upstream.available.then(|| {
                btn_ghost(
                    "u-dr-curl-up",
                    Tr(self.lang).usage().usage_call_drawer_curl_upstream(),
                )
                .on_click(cx.listener(|this, _, _, cx| this.copy_curl(CurlKind::Upstream, cx)))
            }))
            .child(
                btn_ghost(
                    "u-dr-diag",
                    Tr(self.lang).usage().usage_call_drawer_diagnostics(),
                )
                .icon(icon_xs(UiIcon::Copy))
                .on_click(cx.listener(|this, _, _, cx| this.copy_diagnostics(cx))),
            )
            .children(self.detail.capture.is_some().then(|| {
                btn_ghost(
                    "u-dr-del-cap",
                    Tr(self.lang).usage().usage_call_drawer_delete_capture(),
                )
                .on_click(cx.listener(|this, _, _, cx| this.delete_capture(cx)))
            }));

        let mut tabs = tab_bar_underline("u-drawer-tabs")
            .selected_index(self.tab.index())
            .on_click(cx.listener(|this, idx: &usize, _, cx| {
                this.tab = DrawerTab::from_index(*idx);
                cx.notify();
            }));
        for t in DrawerTab::ALL {
            tabs = tabs.child(tab_item(t.label(self.lang)));
        }

        let mut col = v_col().w_full().p(px(16.0)).gap(px(12.0));
        if let Some((tone, msg)) = &self.status_note {
            col = col.child(alert_banner(*tone, msg.clone(), None, cx));
        }
        if let Some(mode) = self.confirm_redacted_replay {
            col = col.child(alert_banner(
                Tone::Warning,
                Tr(self.lang)
                    .usage()
                    .usage_call_drawer_captured_body_holds_redacted_placeholders(),
                Some(
                    h_row()
                        .gap(px(6.0))
                        .child(
                            btn_ghost("u-dr-cancel-rp", Tr(self.lang).common().cancel()).on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.confirm_redacted_replay = None;
                                    cx.notify();
                                }),
                            ),
                        )
                        .child(
                            btn_primary(
                                "u-dr-confirm-rp",
                                Tr(self.lang).usage().usage_call_drawer_confirm(),
                            )
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.start_replay(mode, true, cx);
                                },
                            )),
                        )
                        .into_any_element(),
                ),
                cx,
            ));
        }
        if !self.replay_output.is_empty() {
            col = col.child(
                card(cx)
                    .p(px(12.0))
                    .gap(px(6.0))
                    .child(section_header(
                        Tr(self.lang).usage().usage_call_drawer_replay_output(),
                        None,
                        cx,
                    ))
                    .child(crate::ui::payload_block(
                        "usage-replay-out",
                        &self.replay_output,
                        crate::ui::PayloadBlockOptions {
                            max_height_px: Some(240.0),
                            ..Default::default()
                        },
                        cx,
                    )),
            );
        }

        col = col.child(match self.tab {
            DrawerTab::Overview => render_overview_section(self, cx),
            DrawerTab::Reply => render_reply_section(self, cx),
            DrawerTab::Payloads => render_payloads_section(self, cx),
            DrawerTab::Frames => render_frames_section(self, cx),
        });

        v_col()
            .size_full()
            .bg(to_hsla(p.surface))
            .child(header)
            .child(action_bar)
            .child(subtab_strip(tabs, None, cx))
            .child(
                div()
                    .id("u-drawer-body-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scrollbar()
                    .child(col),
            )
    }
}
