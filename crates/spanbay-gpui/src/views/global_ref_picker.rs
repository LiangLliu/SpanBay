//! Shared UI helpers for `EnvColor` visual indicators and `{{global.KEY}}` quick-insert popovers.

use std::cell::RefCell;
use std::collections::HashMap;

use gpui_kit::{
    App, Context, Div, Entity, Hsla, ParentElement as _, SharedString, Styled as _, Task, Window,
    div, px,
};
use spanbay_desktop::core::app::{EnvironmentVariableDto, global_context_get_impl};
use spanbay_desktop::core::model::EnvColor;

use crate::bridge::spawn_blocking_into;
use crate::ui::{
    Anchor, InputState, Popover, ScrollableElement as _, TextareaState, Tone, UiIcon, badge,
    btn_secondary, empty_inline, h_row, icon_xs, menu_option, mono_font_family, palette, popover,
    popover_header, to_hsla, tr, v_col,
};

/// Theme-aware accent color for an environment or global profile color tag.
#[must_use]
pub fn env_color_hsla(color: EnvColor, cx: &App) -> Hsla {
    let p = palette(cx);
    match color {
        EnvColor::Default | EnvColor::Slate => to_hsla(p.muted),
        EnvColor::Green => to_hsla(p.ok),
        EnvColor::Blue => to_hsla(p.env_blue),
        EnvColor::Amber => to_hsla(p.warn),
        EnvColor::Red => to_hsla(p.bad),
        EnvColor::Purple => to_hsla(p.env_purple),
        EnvColor::Teal => to_hsla(p.env_teal),
    }
}

/// Small solid circular dot representing `color`.
#[must_use]
pub fn env_color_dot(color: EnvColor, size: f32, cx: &App) -> Div {
    div()
        .size(px(size))
        .rounded(px(999.0))
        .flex_shrink_0()
        .bg(env_color_hsla(color, cx))
}

/// Reusable `{{global}}` quick-insert popover targeting a single-line [`InputState`].
///
/// When `replace_all` is true (e.g. Provider API Key secret field), choosing a variable replaces the
/// input text with `{{global.KEY}}`; otherwise it appends `{{global.KEY}}` to the current text.
pub fn global_ref_insert_popover(
    id: impl Into<SharedString>,
    target: Entity<InputState>,
    replace_all: bool,
    cx: &App,
) -> Popover {
    let id_str: SharedString = id.into();
    let trigger_id = SharedString::from(format!("{id_str}-trig"));
    let label = tr(cx).providers().prov_global_ref_insert_btn();
    let id_open = id_str.clone();
    popover(id_str.clone())
        .p(px(6.0))
        .rounded(px(10.0))
        .anchor(Anchor::TopRight)
        .trigger(btn_secondary(trigger_id, label).icon(icon_xs(UiIcon::Globe)))
        .on_open_change(move |open, _, _| {
            if *open {
                bump_global_ref_open_epoch(&id_open);
            }
        })
        .content(move |_, window, pop_cx| {
            render_global_ref_menu(&id_str, window, pop_cx, {
                let target = target.clone();
                move |key: String, window, cx| {
                    let token = format!("{{{{global.{key}}}}}");
                    target.update(cx, |inp, cx| {
                        let next = if replace_all {
                            token
                        } else {
                            let cur = inp.value().to_string();
                            format!("{cur}{token}")
                        };
                        inp.set_value(next, window, cx);
                    });
                }
            })
        })
}

/// Reusable `{{global}}` quick-insert popover targeting a multiline [`TextareaState`]
/// (e.g. MCP `env` or `headers` lines). Appends a line `KEY={{global.KEY}}` or `Header: {{global.KEY}}`.
pub fn global_ref_insert_textarea_popover(
    id: impl Into<SharedString>,
    target: Entity<TextareaState>,
    header_colon: bool,
    cx: &App,
) -> Popover {
    let id_str: SharedString = id.into();
    let trigger_id = SharedString::from(format!("{id_str}-trig"));
    let label = tr(cx).providers().prov_global_ref_insert_btn();
    let id_open = id_str.clone();
    popover(id_str.clone())
        .p(px(6.0))
        .rounded(px(10.0))
        .anchor(Anchor::TopRight)
        .trigger(btn_secondary(trigger_id, label).icon(icon_xs(UiIcon::Globe)))
        .on_open_change(move |open, _, _| {
            if *open {
                bump_global_ref_open_epoch(&id_open);
            }
        })
        .content(move |_, window, pop_cx| {
            render_global_ref_menu(&id_str, window, pop_cx, {
                let target = target.clone();
                move |key: String, window, cx| {
                    let line = if header_colon {
                        format!("{key}: {{{{global.{key}}}}}")
                    } else {
                        format!("{key}={{{{global.{key}}}}}")
                    };
                    target.update(cx, |inp, cx| {
                        let cur = inp.value().to_string();
                        let next = if cur.trim().is_empty() {
                            line
                        } else if cur.ends_with('\n') {
                            format!("{cur}{line}")
                        } else {
                            format!("{cur}\n{line}")
                        };
                        inp.set_value(next, window, cx);
                    });
                }
            })
        })
}

struct GlobalRefMenuCache {
    loaded_epoch: Option<u64>,
    loading_epoch: Option<u64>,
    vars: Vec<EnvironmentVariableDto>,
    _task: Option<Task<()>>,
}

thread_local! {
    static GLOBAL_REF_OPEN_EPOCHS: RefCell<HashMap<SharedString, u64>> =
        RefCell::new(HashMap::new());
}

fn bump_global_ref_open_epoch(id_prefix: &SharedString) {
    GLOBAL_REF_OPEN_EPOCHS.with(|map| {
        let mut map = map.borrow_mut();
        let entry = map.entry(id_prefix.clone()).or_insert(0);
        *entry = entry.wrapping_add(1);
    });
}

fn current_global_ref_open_epoch(id_prefix: &str) -> u64 {
    GLOBAL_REF_OPEN_EPOCHS.with(|map| map.borrow().get(id_prefix).copied().unwrap_or(0))
}

fn render_global_ref_menu<F>(
    id_prefix: &str,
    window: &mut Window,
    pop_cx: &mut Context<crate::ui::PopoverState>,
    on_pick: F,
) -> Div
where
    F: Fn(String, &mut gpui_kit::Window, &mut App) + Clone + 'static,
{
    let p = palette(pop_cx);
    let pr = tr(pop_cx).providers();
    let ev = tr(pop_cx).environments();
    let cache_ent = window.use_keyed_state(
        SharedString::from(format!("{id_prefix}-vars-cache")),
        pop_cx,
        |_, _| GlobalRefMenuCache {
            loaded_epoch: None,
            loading_epoch: None,
            vars: Vec::new(),
            _task: None,
        },
    );
    let epoch = current_global_ref_open_epoch(id_prefix);
    let needs_load = {
        let state = cache_ent.read(pop_cx);
        state.loaded_epoch != Some(epoch) && state.loading_epoch != Some(epoch)
    };
    if needs_load {
        let pop_handle = pop_cx.entity().clone();
        cache_ent.update(pop_cx, |c, cx| {
            c.loading_epoch = Some(epoch);
            c._task = Some(spawn_blocking_into(
                cx,
                |state| {
                    global_context_get_impl(state)
                        .map(|snap| snap.app_globals.variables)
                        .unwrap_or_default()
                },
                move |c, vars, cx| {
                    if c.loading_epoch == Some(epoch) {
                        c.loaded_epoch = Some(epoch);
                        c.loading_epoch = None;
                        c.vars = vars;
                        c._task = None;
                        pop_handle.update(cx, |_, cx| cx.notify());
                    }
                },
            ));
        });
    }
    let cached = cache_ent.read(pop_cx);
    let vars = cached.vars.as_slice();
    let mut col = v_col().w(px(280.0)).max_h(px(260.0)).gap(px(4.0));
    col = col.child(popover_header(pr.prov_global_ref_title(), None, pop_cx));

    if vars.is_empty() {
        return col.child(empty_inline(pr.prov_global_ref_empty(), None, None, pop_cx));
    }

    let mut list = v_col().gap(px(2.0)).overflow_y_scrollbar();
    for (idx, v) in vars.iter().filter(|v| v.enabled).enumerate() {
        let key = v.key.clone();
        let on_pick = on_pick.clone();
        let pop_h = pop_cx.entity().clone();
        let val_preview = if v.is_secret {
            v.secret_hint.clone().unwrap_or_else(|| "••••••".to_owned())
        } else {
            v.value.clone().unwrap_or_default()
        };
        list = list.child(
            menu_option(
                SharedString::from(format!("{id_prefix}-item-{idx}")),
                false,
                pop_cx,
                move |_, window, cx| {
                    on_pick(key.clone(), window, cx);
                    pop_h.update(cx, |st, cx| st.dismiss(window, cx));
                },
            )
            .justify_between()
            .child(
                v_col()
                    .flex_1()
                    .min_w_0()
                    .child(
                        h_row()
                            .gap(px(5.0))
                            .child(
                                div()
                                    .text_xs()
                                    .font_family(mono_font_family(pop_cx))
                                    .font_weight(gpui_kit::FontWeight::MEDIUM)
                                    .truncate()
                                    .child(SharedString::from(format!("{{{{global.{}}}}}", v.key))),
                            )
                            .children(
                                v.is_secret
                                    .then(|| badge(ev.type_secret(), Tone::Warning, pop_cx)),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(10.5))
                            .text_color(to_hsla(p.muted))
                            .truncate()
                            .child(SharedString::from(val_preview)),
                    ),
            ),
        );
    }
    col.child(list)
}
