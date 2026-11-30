//! Shared layout primitives and model picker popover matching the SpanBay Settings prototype
//! (`docs/design/prototype/js/data-settings.js` & `styles/modules.css`).

use gpui_kit::{
    App, ClickEvent, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, Styled as _, Window, div, px,
};
use spanbay_desktop::core::agent::mcp::{AgentMcpServerView, McpServerStatus};
use spanbay_desktop::core::app::ProviderView;
use spanbay_desktop::core::llm::store::ProviderModel;
use spanbay_desktop::core::model::settings::Language;

use crate::ui::{
    Anchor, InputState, Popover, ScrollableElement as _, StatusShape, Tone, UiIcon, alert_banner,
    btn_danger, btn_ghost, btn_icon, btn_primary, btn_secondary, dismissible_banner, h_row,
    icon_xs, menu_option, number_field, palette, popover, search_input, select_pill, setting_row,
    setting_row_with_error, settings_section, settings_section_flush, settings_section_padded,
    settings_sub_well, spinner_xs, to_hsla, v_col,
};

use super::AgentSettingsView;

const MAX_FALLBACKS: usize = 5;

/// Flattened enabled chat model candidate for model pickers and fallback chains.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelChoice {
    pub provider_id: String,
    pub provider_name: String,
    pub model_id: String,
}

impl ModelChoice {
    /// Canonical id reference (`provider_id/model_id`) stored in `role_models` and `fallbacks`.
    #[must_use]
    pub fn id_ref(&self) -> String {
        format!("{}/{}", self.provider_id, self.model_id)
    }

    /// Human-readable `provider_name / model_id` display label.
    #[must_use]
    pub fn display(&self) -> String {
        format!("{} / {}", self.provider_name, self.model_id)
    }
}

/// Builds enabled model choices from `AiConfigDto` providers and models, sorted by provider order.
pub fn collect_model_choices(
    providers: &[ProviderView],
    models: &[ProviderModel],
) -> Vec<ModelChoice> {
    let mut out = Vec::new();
    for pv in providers {
        let p = &pv.provider;
        if !p.enabled {
            continue;
        }
        let mut p_models: Vec<&ProviderModel> = models
            .iter()
            .filter(|m| m.provider_id == p.id && m.enabled)
            .collect();
        p_models.sort_by(|a, b| a.model_id.cmp(&b.model_id));
        for m in p_models {
            out.push(ModelChoice {
                provider_id: p.id.clone(),
                provider_name: p.name.clone(),
                model_id: m.model_id.clone(),
            });
        }
    }
    out
}

/// Resolves a stored `provider_id/model_id` ref to human-readable `provider_name / model_id`.
#[must_use]
pub fn display_model_ref(raw: &str, providers: &[ProviderView]) -> String {
    if let Some((pid, mid)) = raw.split_once('/')
        && let Some(pv) = providers.iter().find(|p| p.provider.id == pid)
    {
        return format!("{} / {mid}", pv.provider.name);
    }
    raw.to_owned()
}

/// Grouped inset Settings card with outside eyebrow header: delegates to `crate::ui::settings_section`.
pub fn section_card(
    title: impl Into<SharedString>,
    right: Option<gpui_kit::AnyElement>,
    body: impl IntoElement,
    cx: &App,
) -> gpui_kit::Div {
    settings_section(title, right, body, cx)
}

/// Padded grouped Settings card for rich non-row bodies: delegates to `crate::ui::settings_section_padded`.
pub fn section_card_padded(
    title: impl Into<SharedString>,
    right: Option<gpui_kit::AnyElement>,
    body: impl IntoElement,
    cx: &App,
) -> gpui_kit::Div {
    settings_section_padded(title, right, body, cx)
}

/// Edge-to-edge grouped Settings card for tables & list panels: delegates to `crate::ui::settings_section_flush`.
pub fn section_card_flush(
    title: impl Into<SharedString>,
    right: Option<gpui_kit::AnyElement>,
    body: impl IntoElement,
    cx: &App,
) -> gpui_kit::Div {
    settings_section_flush(title, right, body, cx)
}

/// Prototype `.set-row`: delegates to unified `crate::ui::setting_row`.
pub fn set_row(
    label: impl Into<SharedString>,
    meta: Option<SharedString>,
    desc: Option<SharedString>,
    control: impl IntoElement,
    cx: &App,
) -> gpui_kit::Div {
    setting_row(label, meta, desc, control, cx)
}

/// Prototype `.set-row` with optional inline field error underneath.
pub fn set_row_err(
    label: impl Into<SharedString>,
    meta: Option<SharedString>,
    desc: Option<SharedString>,
    control: impl IntoElement,
    error: Option<&str>,
    cx: &App,
) -> gpui_kit::Div {
    setting_row_with_error(
        label,
        meta,
        desc,
        control,
        error.map(|e| SharedString::from(e.to_owned())),
        cx,
    )
}

/// Compact numeric input paired with a muted trailing unit label: delegates to `crate::ui::number_field`.
pub fn num_box(
    input: &Entity<InputState>,
    unit: Option<&'static str>,
    width_px: f32,
    cx: &App,
) -> gpui_kit::Div {
    number_field(input, unit, width_px, cx)
}

/// Inline dismissible flash banner: delegates to unified `crate::ui::dismissible_banner`.
pub fn flash_banner(
    tone: Tone,
    msg: &str,
    on_dismiss: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> gpui_kit::Div {
    dismissible_banner("agent-flash-dismiss", tone, msg.to_owned(), on_dismiss, cx)
}

/// Renders a card-wrapped loading or initial-load error placeholder with Retry when initial
/// agent configuration has not arrived yet.
pub fn render_load_state_card(
    title: impl Into<SharedString>,
    right: Option<gpui_kit::AnyElement>,
    load_error: Option<&str>,
    on_retry: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> gpui_kit::Div {
    let p = palette(cx);
    let s = crate::ui::tr(cx).settings();
    let body: gpui_kit::AnyElement = if let Some(err) = load_error {
        let retry = btn_secondary("agent-load-retry", s.data_retry()).on_click(on_retry);
        gpui_kit::IntoElement::into_any_element(alert_banner(
            Tone::Danger,
            s.agent_load_failed(err),
            Some(gpui_kit::IntoElement::into_any_element(retry)),
            cx,
        ))
    } else {
        gpui_kit::IntoElement::into_any_element(
            settings_sub_well(cx)
                .h(px(120.0))
                .items_center()
                .justify_center()
                .child(
                    h_row().gap(px(8.0)).child(spinner_xs()).child(
                        div()
                            .text_xs()
                            .text_color(to_hsla(p.muted))
                            .child(s.agent_loading()),
                    ),
                ),
        )
    };
    section_card_padded(title, right, body, cx)
}

/// Searchable scrollable model picker popover (`provider / model`) with optional clear/auto row.
#[allow(clippy::too_many_arguments)]
pub fn model_picker_popover(
    pop_id: impl Into<SharedString>,
    btn_id: impl Into<SharedString>,
    trigger_label: impl Into<SharedString>,
    active_ref: Option<String>,
    clear_option: Option<SharedString>,
    choices: Vec<ModelChoice>,
    search_input_ent: &Entity<InputState>,
    on_pick: impl Fn(Option<ModelChoice>, &mut App) + Clone + 'static,
    cx: &App,
) -> Popover {
    let pop_id_s: SharedString = pop_id.into();
    let btn_id_s: SharedString = btn_id.into();
    let active = active_ref.is_some();
    let search_open = search_input_ent.clone();
    let search_content = search_input_ent.clone();

    popover(pop_id_s.clone())
        .anchor(Anchor::TopRight)
        .trigger(select_pill(btn_id_s, trigger_label, active, cx))
        .on_open_change(move |open, window, cx| {
            if *open {
                search_open.update(cx, |i, cx| {
                    i.set_value("", window, cx);
                    i.focus(window, cx);
                });
            }
        })
        .content(move |_, _, pop_cx| {
            let pop_p = palette(pop_cx);
            let s_pop = crate::ui::tr(pop_cx).settings();
            let q = search_content
                .read(pop_cx)
                .value()
                .trim()
                .to_ascii_lowercase();
            let filtered: Vec<&ModelChoice> = choices
                .iter()
                .filter(|c| {
                    q.is_empty()
                        || c.model_id.to_ascii_lowercase().contains(&q)
                        || c.provider_name.to_ascii_lowercase().contains(&q)
                })
                .collect();
            let extra = usize::from(clear_option.is_some());
            let rows_n = (filtered.len() + extra).max(1);
            let list_h = ((rows_n as f32) * 30.0 + 12.0).clamp(56.0, 280.0);
            let mut list = v_col().w(px(300.0)).gap(px(2.0)).p(px(4.0));

            if let Some(clear_lbl) = &clear_option {
                let selected = active_ref.is_none();
                let on_pick_c = on_pick.clone();
                let pop_h = pop_cx.entity().clone();
                list = list.child(
                    menu_option(
                        SharedString::from(format!("{pop_id_s}-clear")),
                        selected,
                        pop_cx,
                        move |_, window, cx| {
                            on_pick_c(None, cx);
                            pop_h.update(cx, |st, cx| st.dismiss(window, cx));
                        },
                    )
                    .justify_between()
                    .child(
                        div()
                            .text_xs()
                            .text_color(to_hsla(pop_p.muted))
                            .child(clear_lbl.clone()),
                    )
                    .children(selected.then(|| {
                        div()
                            .text_color(to_hsla(pop_p.accent))
                            .child(icon_xs(UiIcon::Check))
                    })),
                );
            }

            if choices.is_empty() {
                list = list.child(
                    div()
                        .p(px(10.0))
                        .text_xs()
                        .text_color(to_hsla(pop_p.muted))
                        .child(s_pop.widgets_no_enabled_models_add_a()),
                );
            } else if filtered.is_empty() {
                list = list.child(
                    div()
                        .p(px(10.0))
                        .text_xs()
                        .text_color(to_hsla(pop_p.muted))
                        .child(s_pop.widgets_no_matching_models()),
                );
            } else {
                for (i, choice) in filtered.into_iter().enumerate() {
                    let id_ref = choice.id_ref();
                    let selected = active_ref.as_deref() == Some(id_ref.as_str());
                    let choice_c = choice.clone();
                    let on_pick_c = on_pick.clone();
                    let pop_h = pop_cx.entity().clone();
                    list = list.child(
                        menu_option(
                            SharedString::from(format!("{pop_id_s}-opt-{i}")),
                            selected,
                            pop_cx,
                            move |_, window, cx| {
                                on_pick_c(Some(choice_c.clone()), cx);
                                pop_h.update(cx, |st, cx| st.dismiss(window, cx));
                            },
                        )
                        .justify_between()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_xs()
                                .child(SharedString::from(choice.display())),
                        )
                        .children(selected.then(|| {
                            div()
                                .text_color(to_hsla(pop_p.accent))
                                .child(icon_xs(UiIcon::Check))
                        })),
                    );
                }
            }

            v_col()
                .w(px(308.0))
                .gap(px(6.0))
                .child(search_input(&search_content, pop_cx))
                .child(
                    div()
                        .id(SharedString::from(format!("{pop_id_s}-scroll")))
                        .w_full()
                        .h(px(list_h))
                        .overflow_y_scrollbar()
                        .child(list),
                )
        })
}

/// Reusable ordered fallback chain chip list + `+ Add fallback` scrollable model picker popover.
pub fn render_fallback_chain(
    view: &AgentSettingsView,
    site: &'static str,
    chain: &[String],
    providers: &[ProviderView],
    cx: &mut Context<AgentSettingsView>,
) -> gpui_kit::Div {
    let p = palette(cx);
    let mut row = h_row().gap(px(6.0)).flex_wrap().justify_end();

    for (idx, id_ref) in chain.iter().enumerate() {
        if idx > 0 {
            row = row.child(div().text_xs().text_color(to_hsla(p.faint)).child("→"));
        }
        let label = display_model_ref(id_ref, providers);
        let id_rm = id_ref.clone();
        row = row.child(
            h_row()
                .gap(px(4.0))
                .pl(px(8.0))
                .pr(px(3.0))
                .py(px(2.0))
                .rounded(px(6.0))
                .bg(to_hsla(p.sunken))
                .border_1()
                .border_color(to_hsla(p.line_strong.composite_over(p.sunken)))
                .text_xs()
                .text_color(to_hsla(p.ink_2))
                .child(SharedString::from(label))
                .child(
                    btn_icon(
                        SharedString::from(format!("fb-rm-{site}-{idx}")),
                        UiIcon::Close,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.remove_fallback(site, id_rm.clone(), cx);
                    })),
                ),
        );
    }

    if chain.len() < MAX_FALLBACKS {
        let remaining: Vec<_> = view
            .model_choices
            .iter()
            .filter(|c| !chain.contains(&c.id_ref()))
            .cloned()
            .collect();
        let ent = cx.entity().clone();
        row = row.child(model_picker_popover(
            format!("fb-add-pop-{site}"),
            format!("fb-add-btn-{site}"),
            crate::ui::tr(cx).settings().widgets_add_fallback(),
            None,
            None,
            remaining,
            &view.model_search_input,
            move |picked, cx| {
                if let Some(c) = picked {
                    let id_ref = c.id_ref();
                    ent.update(cx, |this, cx| this.add_fallback(site, id_ref, cx));
                }
            },
            cx,
        ));
    }

    row
}

pub(super) fn format_mcp_status(
    sv: &AgentMcpServerView,
    lang: Language,
    p: &spanbay_desktop::theme::ResolvedPalette,
) -> (StatusShape, String, gpui_kit::Hsla) {
    let s = crate::ui::Tr(lang).settings();
    match &sv.status {
        McpServerStatus::Running => {
            let txt = match sv.tool_count {
                Some(n) => s.agent_mcp_connected_tools(n),
                None => s.tools_mcp_state_running().to_owned(),
            };
            (StatusShape::Ok, txt, to_hsla(p.ink_2))
        }
        McpServerStatus::Starting => (
            StatusShape::Run,
            s.tools_mcp_state_starting().to_owned(),
            to_hsla(p.muted),
        ),
        McpServerStatus::NeedsAuth => (
            StatusShape::Warn,
            s.widgets_needs_auth_token().to_owned(),
            to_hsla(p.warn),
        ),
        McpServerStatus::NeedsReview => (
            StatusShape::Warn,
            s.widgets_config_changed_review().to_owned(),
            to_hsla(p.warn),
        ),
        McpServerStatus::Error { message } => (
            StatusShape::Bad,
            if message.is_empty() {
                s.tools_mcp_state_error().to_owned()
            } else {
                message.clone()
            },
            to_hsla(p.bad),
        ),
        McpServerStatus::Disabled => (
            StatusShape::Idle,
            s.tools_mcp_state_disabled().to_owned(),
            to_hsla(p.muted),
        ),
    }
}

/// Inline warning/danger row confirmation strip shared across MCP, Skills, and Rules tables.
#[allow(clippy::too_many_arguments)]
pub(super) fn confirm_strip(
    id_prefix: impl Into<SharedString>,
    danger: bool,
    title: impl Into<SharedString>,
    body: impl Into<SharedString>,
    confirm_label: impl Into<SharedString>,
    on_cancel: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_confirm: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> gpui_kit::Div {
    let p = palette(cx);
    let prefix: SharedString = id_prefix.into();
    let (bg, border, title_fg) = if danger {
        (p.bad_soft, p.bad_line.composite_over(p.bad_soft), p.bad)
    } else {
        (p.warn_soft, p.warn_line.composite_over(p.warn_soft), p.warn)
    };
    let cancel_btn = btn_ghost(
        SharedString::from(format!("{prefix}-cancel")),
        crate::ui::tr(cx).common().cancel(),
    )
    .on_click(on_cancel);
    let go_id = SharedString::from(format!("{prefix}-go"));
    let go_btn = if danger {
        btn_danger(go_id, confirm_label.into()).on_click(on_confirm)
    } else {
        btn_primary(go_id, confirm_label.into()).on_click(on_confirm)
    };

    h_row()
        .justify_between()
        .gap(px(10.0))
        .px(px(12.0))
        .py(px(8.0))
        .bg(to_hsla(bg))
        .border_t_1()
        .border_color(to_hsla(border))
        .child(
            v_col()
                .flex_1()
                .min_w_0()
                .gap(px(2.0))
                .child(
                    div()
                        .text_xs()
                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                        .text_color(to_hsla(title_fg))
                        .child(title.into()),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(to_hsla(p.ink_2))
                        .child(body.into()),
                ),
        )
        .child(h_row().gap(px(6.0)).child(cancel_btn).child(go_btn))
}
