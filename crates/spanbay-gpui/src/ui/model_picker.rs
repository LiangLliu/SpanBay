//! Unified searchable, keyboard-navigable, provider-grouped model picker popover.
//!
//! Lives inside `src/ui/` — the sole boundary permitted to import `gpui_kit::component`.
//! Shared across Chat composer, Settings › Agent (defaults, fallback chains, subagent roles),
//! Requests › AI bar, Gateway › Fallback Rules, and Gateway › Connect Client sheet.

use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::component::Selectable;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::popover::Popover;
use gpui_kit::component::scroll::Scrollbar;
use gpui_kit::{
    Anchor, AnyElement, App, AppContext as _, Context, Div, Entity, EntityInputHandler as _,
    FontWeight, InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _,
    ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Window,
    div, point, px,
};
use spanbay_desktop::core::app::ProviderModelView;
use spanbay_desktop::core::llm::records::ProviderModel;
use spanbay_desktop::core::model::settings::Language;
use spanbay_desktop::i18n::Tr;
use spanbay_desktop::state::format_tokens_compact;

use super::contains_ascii_case_insensitive;
use super::i18n::tr;
use super::icons::{UiIcon, icon_xs};
use super::menus::{menu_divider, menu_option};
use super::primitives::{h_row, section_heading, v_col};
use super::theme::{mono_font_family, palette, to_hsla, ui_px};
use super::widgets::{popover, popover_full_trigger, search_input};

/// Initial rendered model-row budget before offering "Show more" (search always scans 100% of items).
const INITIAL_VISIBLE_LIMIT: usize = 80;

/// Increment applied when the user expands more rows or arrows past the current window.
const VISIBLE_LIMIT_STEP: usize = 80;

/// Single selectable model candidate rendered in the unified model picker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelPickerItem {
    /// Canonical `provider_id/model_id` identifier.
    pub id: String,
    pub provider_id: String,
    pub provider_name: String,
    pub model_id: String,
    pub context_tokens: Option<u64>,
    pub reasoning: bool,
    pub tools: bool,
    pub vision: bool,
}

impl ModelPickerItem {
    /// Creates a minimal candidate without capability/context metadata.
    #[must_use]
    pub fn new(
        provider_id: impl Into<String>,
        provider_name: impl Into<String>,
        model_id: impl Into<String>,
    ) -> Self {
        let provider_id = provider_id.into();
        let model_id = model_id.into();
        let id = format!("{provider_id}/{model_id}");
        Self {
            id,
            provider_id,
            provider_name: provider_name.into(),
            model_id,
            context_tokens: None,
            reasoning: false,
            tools: false,
            vision: false,
        }
    }

    /// Builds a rich candidate from a stored [`ProviderModel`].
    #[must_use]
    pub fn from_provider_model(provider_name: &str, model: &ProviderModel) -> Self {
        Self {
            id: format!("{}/{}", model.provider_id, model.model_id),
            provider_id: model.provider_id.clone(),
            provider_name: provider_name.to_owned(),
            model_id: model.model_id.clone(),
            context_tokens: model.context,
            reasoning: model.capabilities.reasoning.supported,
            tools: model.tools || model.capabilities.tools.supported,
            vision: model.vision || model.capabilities.vision.supported,
        }
    }

    /// Builds a rich candidate from a [`ProviderModelView`], falling back to `catalog_context`.
    #[must_use]
    pub fn from_provider_model_view(provider_name: &str, view: &ProviderModelView) -> Self {
        let mut item = Self::from_provider_model(provider_name, &view.model);
        if item.context_tokens.is_none() {
            item.context_tokens = view.catalog_context;
        }
        item
    }

    /// Human-readable `provider_name / model_id` display label.
    #[must_use]
    pub fn display_label(&self) -> String {
        format!("{} / {}", self.provider_name, self.model_id)
    }
}

/// Optional top-of-list special action (e.g. "Last used" or "Follow chat model").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelPickerSpecial {
    pub id: String,
    pub label: SharedString,
    pub subtitle: Option<SharedString>,
}

impl ModelPickerSpecial {
    #[must_use]
    pub fn new(id: impl Into<String>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            subtitle: None,
        }
    }
}

/// Value yielded when the user picks an entry via click or Enter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelPickerChoice {
    Special(String),
    Model(ModelPickerItem),
}

/// Lazy candidate item builder invoked only while the model picker popover is open.
pub type ModelPickerItemsLoader = Rc<dyn Fn(&App) -> Vec<ModelPickerItem>>;

/// Configuration for rendering one unified [`model_picker_popover`].
pub struct ModelPickerConfig {
    pub pop_id: SharedString,
    pub anchor: Anchor,
    pub width_px: f32,
    pub max_list_height_px: f32,
    pub full_width_trigger: bool,
    pub heading: Option<SharedString>,
    pub empty_message: Option<SharedString>,
    /// Canonical id (`provider_id/model_id`) or special option id currently selected.
    pub active_id: Option<String>,
    pub special_options: Vec<ModelPickerSpecial>,
    pub items: Vec<ModelPickerItem>,
    /// Optional lazy item builder invoked only while the popover is open, avoiding per-frame
    /// `Vec<ModelPickerItem>` allocations on the host view's closed render path.
    pub items_loader: Option<ModelPickerItemsLoader>,
}

impl ModelPickerConfig {
    #[must_use]
    pub fn new(pop_id: impl Into<SharedString>, items: Vec<ModelPickerItem>) -> Self {
        Self {
            pop_id: pop_id.into(),
            anchor: Anchor::TopLeft,
            width_px: 368.0,
            max_list_height_px: 296.0,
            full_width_trigger: false,
            heading: None,
            empty_message: None,
            active_id: None,
            special_options: Vec::new(),
            items,
            items_loader: None,
        }
    }

    /// Creates a configuration whose candidate items are constructed lazily only when the
    /// popover is open.
    #[must_use]
    pub fn new_lazy(
        pop_id: impl Into<SharedString>,
        loader: impl Fn(&App) -> Vec<ModelPickerItem> + 'static,
    ) -> Self {
        let mut cfg = Self::new(pop_id, Vec::new());
        cfg.items_loader = Some(Rc::new(loader));
        cfg
    }
}
/// Stateful controller shared across a host view's model picker popovers (only one popover can be
/// open at a time). Owns the search input, keyboard highlight index, scroll handle, and render cap.
pub struct ModelPickerState {
    pub search_input: Entity<InputState>,
    pub highlighted_idx: usize,
    pub visible_limit: usize,
    pub scroll_handle: ScrollHandle,
    pub last_scrolled_child_idx: Option<usize>,
    pub pending_scroll_to_child: Option<usize>,
    cached_items: Option<Rc<Vec<ModelPickerItem>>>,
    _sub: Subscription,
}

impl ModelPickerState {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let ph = tr(cx).shared().model_picker_search_placeholder();
        let search_input = cx.new(|cx| InputState::new(window, cx).placeholder(ph));
        let sub = cx.subscribe(&search_input, |this, _, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change) {
                this.highlighted_idx = 0;
                this.visible_limit = INITIAL_VISIBLE_LIMIT;
                this.last_scrolled_child_idx = None;
                this.pending_scroll_to_child = None;
                this.scroll_handle.set_offset(point(px(0.0), px(0.0)));
                cx.notify();
            }
        });
        Self {
            search_input,
            highlighted_idx: 0,
            visible_limit: INITIAL_VISIBLE_LIMIT,
            scroll_handle: ScrollHandle::new(),
            last_scrolled_child_idx: None,
            pending_scroll_to_child: None,
            cached_items: None,
            _sub: sub,
        }
    }
    /// Updates the search placeholder when the active UI language changes.
    pub fn sync_placeholder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ph = tr(cx).shared().model_picker_search_placeholder();
        self.search_input
            .update(cx, |i, cx| i.set_placeholder(ph, window, cx));
    }

    /// Resets filter, highlight, scroll offset, and visible window, then focuses the search input.
    pub fn reset_for_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ph = tr(cx).shared().model_picker_search_placeholder();
        self.highlighted_idx = 0;
        self.visible_limit = INITIAL_VISIBLE_LIMIT;
        self.last_scrolled_child_idx = None;
        self.pending_scroll_to_child = None;
        self.cached_items = None;
        self.scroll_handle.set_offset(point(px(0.0), px(0.0)));
        self.search_input.update(cx, |i, cx| {
            i.set_placeholder(ph, window, cx);
            i.set_value("", window, cx);
            i.focus(window, cx);
        });
        cx.notify();
    }

    fn candidates(&mut self, config: &ModelPickerConfig, cx: &App) -> Rc<Vec<ModelPickerItem>> {
        get_or_load_picker_items(&mut self.cached_items, || match &config.items_loader {
            Some(loader) => loader(cx),
            None => config.items.clone(),
        })
    }

    /// Moves the keyboard highlight by `delta` with wrap-around, expanding `visible_limit` when
    /// navigating past the current rendered window and scrolling the active child into view.
    pub fn move_highlight(
        &mut self,
        delta: isize,
        total_selectable: usize,
        all_child_indices: &[usize],
        cx: &mut Context<Self>,
    ) {
        if total_selectable == 0 {
            self.highlighted_idx = 0;
            return;
        }
        let old_limit = self.visible_limit;
        let cur = self.highlighted_idx.min(total_selectable - 1) as isize;
        let next = (cur + delta).rem_euclid(total_selectable as isize) as usize;
        self.highlighted_idx = next;
        if next >= self.visible_limit {
            self.visible_limit = next + VISIBLE_LIMIT_STEP;
        }
        let child_ix = all_child_indices.get(next).copied();
        self.last_scrolled_child_idx = child_ix;
        if let Some(ix) = child_ix {
            self.scroll_handle.scroll_to_item(ix);
            if next >= old_limit {
                self.pending_scroll_to_child = Some(ix);
            }
        }
        cx.notify();
    }

    /// Expands the visible model window by [`VISIBLE_LIMIT_STEP`].
    pub fn show_more(&mut self, cx: &mut Context<Self>) {
        self.visible_limit = self.visible_limit.saturating_add(VISIBLE_LIMIT_STEP);
        cx.notify();
    }
}

/// Computes the child index inside the scrollable list container for every selectable entry
/// (`matching_specials` followed by `groups`), accounting for the optional divider after specials
/// and each provider's group header row.
#[must_use]
pub fn compute_all_selectable_child_indices<T>(
    matching_specials_len: usize,
    groups: &[(&str, Vec<T>)],
) -> Vec<usize> {
    let total_models: usize = groups.iter().map(|(_, items)| items.len()).sum();
    let mut indices = Vec::with_capacity(matching_specials_len + total_models);
    let mut child_idx = 0usize;
    for _ in 0..matching_specials_len {
        indices.push(child_idx);
        child_idx += 1;
    }
    if matching_specials_len > 0 && total_models > 0 {
        child_idx += 1;
    }
    for (_, items) in groups {
        child_idx += 1;
        for _ in items {
            indices.push(child_idx);
            child_idx += 1;
        }
    }
    indices
}

fn filter_and_group_model_indices<'a>(
    items: &'a [ModelPickerItem],
    query: &str,
) -> Vec<(&'a str, Vec<usize>)> {
    let query = query.trim().to_ascii_lowercase();
    let mut groups: Vec<(&str, Vec<usize>)> = Vec::new();
    let mut providers = HashMap::new();
    for (index, item) in items
        .iter()
        .enumerate()
        .filter(|(_, item)| matches_query(item, &query))
    {
        let next = groups.len();
        let group = *providers.entry(item.provider_name.as_str()).or_insert(next);
        if group == next {
            groups.push((item.provider_name.as_str(), Vec::new()));
        }
        groups[group].1.push(index);
    }
    groups
}

fn matches_query(item: &ModelPickerItem, query_lower: &str) -> bool {
    if query_lower.is_empty() {
        return true;
    }
    if contains_ascii_case_insensitive(&item.model_id, query_lower)
        || contains_ascii_case_insensitive(&item.provider_name, query_lower)
        || contains_ascii_case_insensitive(&item.provider_id, query_lower)
    {
        return true;
    }
    let zh = Tr::new(Language::ZhCn).common();
    let en = Tr::new(Language::En).common();
    if item.reasoning
        && (contains_ascii_case_insensitive(en.cap_reasoning(), query_lower)
            || zh.cap_reasoning().contains(query_lower))
    {
        return true;
    }
    if item.tools
        && (contains_ascii_case_insensitive(en.cap_tools(), query_lower)
            || zh.cap_tools().contains(query_lower))
    {
        return true;
    }
    if item.vision
        && (contains_ascii_case_insensitive(en.cap_vision(), query_lower)
            || zh.cap_vision().contains(query_lower))
    {
        return true;
    }
    false
}

/// Renders the unified searchable, keyboard-navigable, provider-grouped model picker popover.
#[must_use]
pub fn model_picker_popover(
    config: ModelPickerConfig,
    trigger: impl Selectable + IntoElement + 'static,
    state: &Entity<ModelPickerState>,
    on_select: impl Fn(ModelPickerChoice, &mut Window, &mut App) + Clone + 'static,
    cx: &App,
) -> Popover {
    build_model_picker_popover(config, trigger, state, on_select, None, cx)
}

/// Renders the unified model picker popover with a custom footer section (used by Chat composer
/// for Reasoning Effort and Web Search controls).
#[must_use]
pub fn model_picker_popover_with_footer(
    config: ModelPickerConfig,
    trigger: impl Selectable + IntoElement + 'static,
    state: &Entity<ModelPickerState>,
    on_select: impl Fn(ModelPickerChoice, &mut Window, &mut App) + Clone + 'static,
    render_footer: impl Fn(&mut Window, &mut App) -> AnyElement + 'static,
    cx: &App,
) -> Popover {
    build_model_picker_popover(
        config,
        trigger,
        state,
        on_select,
        Some(Rc::new(render_footer)),
        cx,
    )
}

type FooterRenderer = Rc<dyn Fn(&mut Window, &mut App) -> AnyElement>;

fn build_model_picker_popover(
    config: ModelPickerConfig,
    trigger: impl Selectable + IntoElement + 'static,
    state: &Entity<ModelPickerState>,
    on_select: impl Fn(ModelPickerChoice, &mut Window, &mut App) + Clone + 'static,
    footer: Option<FooterRenderer>,
    _cx: &App,
) -> Popover {
    let pop_id = config.pop_id.clone();
    let state_open = state.clone();
    let state_body = state.clone();

    let base = if config.full_width_trigger {
        popover_full_trigger(pop_id.clone())
    } else {
        popover(pop_id.clone())
    };

    base.anchor(config.anchor)
        .trigger(trigger)
        .on_open_change(move |open, window, cx| {
            if *open {
                state_open.update(cx, |st, cx| st.reset_for_open(window, cx));
            }
        })
        .content(move |_pop_state, window, pop_cx| {
            render_picker_content(
                &config,
                &state_body,
                &on_select,
                footer.as_ref(),
                window,
                pop_cx,
            )
        })
}

fn render_picker_content(
    config: &ModelPickerConfig,
    state: &Entity<ModelPickerState>,
    on_select: &(impl Fn(ModelPickerChoice, &mut Window, &mut App) + Clone + 'static),
    footer: Option<&FooterRenderer>,
    window: &mut Window,
    pop_cx: &mut Context<gpui_kit::component::popover::PopoverState>,
) -> Div {
    let p = palette(pop_cx);
    let sh = tr(pop_cx).shared();
    let cm = tr(pop_cx).common();
    let (search_ent, scroll_handle, pending_scroll) = {
        let st_read = state.read(pop_cx);
        (
            st_read.search_input.clone(),
            st_read.scroll_handle.clone(),
            st_read.pending_scroll_to_child,
        )
    };
    let raw_query = search_ent.read(pop_cx).value().to_string();
    let q_lower = raw_query.trim().to_ascii_lowercase();

    let candidates = state.update(pop_cx, |st, cx| st.candidates(config, cx));
    let candidate_items = candidates.as_slice();
    let st_read = state.read(pop_cx);
    let matching_specials: Vec<&ModelPickerSpecial> = config
        .special_options
        .iter()
        .filter(|s| {
            q_lower.is_empty()
                || contains_ascii_case_insensitive(&s.label, &q_lower)
                || s.subtitle
                    .as_ref()
                    .is_some_and(|sub| contains_ascii_case_insensitive(sub, &q_lower))
        })
        .collect();

    let groups = filter_and_group_model_indices(candidate_items, &raw_query);
    let total_models: usize = groups.iter().map(|(_, items)| items.len()).sum();
    let total_selectable = matching_specials.len() + total_models;
    let highlighted_idx = if total_selectable == 0 {
        0
    } else {
        st_read.highlighted_idx.min(total_selectable - 1)
    };
    let visible_limit = st_read.visible_limit.max(highlighted_idx + 1);
    let all_child_indices = compute_all_selectable_child_indices(matching_specials.len(), &groups);
    let mut children: Vec<AnyElement> = Vec::new();
    let mut flat_idx = 0usize;

    for sp in &matching_specials {
        let is_selected = config.active_id.as_deref() == Some(sp.id.as_str())
            || (config.active_id.is_none() && sp.id == "__clear__");
        let is_hl = flat_idx == highlighted_idx;
        let sp_id = sp.id.clone();
        let on_sel = on_select.clone();
        let pop_h = pop_cx.entity().clone();
        children.push(
            render_special_row(
                SharedString::from(format!("{}-sp-{flat_idx}", config.pop_id)),
                sp,
                is_selected,
                is_hl,
                pop_cx,
                move |_, window, cx| {
                    on_sel(ModelPickerChoice::Special(sp_id.clone()), window, cx);
                    pop_h.update(cx, |s, cx| s.dismiss(window, cx));
                },
            )
            .into_any_element(),
        );
        flat_idx += 1;
    }

    if !matching_specials.is_empty() && total_models > 0 {
        children.push(menu_divider(pop_cx).into_any_element());
    }

    let mut rendered_models = 0usize;
    let model_budget = visible_limit.saturating_sub(matching_specials.len()).max(1);
    for (g_idx, (pname, items)) in groups.iter().enumerate() {
        if rendered_models >= model_budget {
            break;
        }
        children.push(
            h_row()
                .w_full()
                .justify_between()
                .px(px(8.0))
                .pt(if g_idx == 0 && matching_specials.is_empty() {
                    px(2.0)
                } else {
                    px(7.0)
                })
                .pb(px(2.0))
                .child(section_heading((*pname).to_owned(), pop_cx))
                .child(
                    div()
                        .text_size(ui_px(10.5))
                        .font_family(mono_font_family(pop_cx))
                        .text_color(to_hsla(p.faint))
                        .child(items.len().to_string()),
                )
                .into_any_element(),
        );
        for &item_index in items {
            if rendered_models >= model_budget {
                break;
            }
            let item = &candidate_items[item_index];
            let is_selected = config.active_id.as_deref() == Some(item.id.as_str());
            let is_hl = flat_idx == highlighted_idx;
            let picked = Rc::clone(&candidates);
            let on_sel = on_select.clone();
            let pop_h = pop_cx.entity().clone();
            children.push(
                render_model_row(
                    SharedString::from(format!("{}-m-{flat_idx}", config.pop_id)),
                    item,
                    is_selected,
                    is_hl,
                    cm.cap_reasoning(),
                    cm.cap_tools(),
                    cm.cap_vision(),
                    pop_cx,
                    move |_, window, cx| {
                        on_sel(
                            ModelPickerChoice::Model(picked[item_index].clone()),
                            window,
                            cx,
                        );
                        pop_h.update(cx, |s, cx| s.dismiss(window, cx));
                    },
                )
                .into_any_element(),
            );
            flat_idx += 1;
            rendered_models += 1;
        }
    }

    let remaining = total_models.saturating_sub(rendered_models);
    if remaining > 0 {
        let st_more = state.clone();
        let pop_more = pop_cx.entity().clone();
        children.push(
            div()
                .id(SharedString::from(format!("{}-more", config.pop_id)))
                .w_full()
                .px(px(8.0))
                .py(px(6.0))
                .mt(px(2.0))
                .rounded(px(6.0))
                .cursor_pointer()
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(to_hsla(p.accent_ink))
                .hover({
                    let bg = to_hsla(p.hover.composite_over(p.overlay));
                    move |s| s.bg(bg)
                })
                .on_click(move |_, _, cx| {
                    st_more.update(cx, |s, cx| s.show_more(cx));
                    pop_more.update(cx, |_, cx| cx.notify());
                })
                .child(sh.model_picker_show_more(remaining))
                .into_any_element(),
        );
    }
    if let Some(ix) = pending_scroll {
        scroll_handle.scroll_to_item(ix);
        state.update(pop_cx, |s, _| s.pending_scroll_to_child = None);
    }

    let list_body: AnyElement = if total_selectable == 0 {
        let empty_text: SharedString = if candidate_items.is_empty() {
            config
                .empty_message
                .clone()
                .unwrap_or_else(|| SharedString::from(sh.model_picker_no_models()))
        } else {
            SharedString::from(sh.model_picker_no_matches())
        };
        div()
            .w_full()
            .px(px(10.0))
            .py(px(14.0))
            .text_xs()
            .text_color(to_hsla(p.muted))
            .child(empty_text)
            .into_any_element()
    } else {
        div()
            .relative()
            .w_full()
            .max_h(px(config.max_list_height_px))
            .child(
                div()
                    .id(SharedString::from(format!("{}-scroll", config.pop_id)))
                    .w_full()
                    .max_h(px(config.max_list_height_px))
                    .p(px(4.0))
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .overflow_y_scroll()
                    .track_scroll(&scroll_handle)
                    .children(children),
            )
            .child(Scrollbar::vertical(&scroll_handle))
            .into_any_element()
    };

    let mut header = v_col()
        .w_full()
        .gap(px(6.0))
        .px(px(6.0))
        .pb(px(6.0))
        .border_b_1()
        .border_color(to_hsla(p.line.composite_over(p.overlay)));
    if let Some(heading) = &config.heading {
        header = header.child(section_heading(heading.clone(), pop_cx));
    }
    header = header.child(search_input(&search_ent, pop_cx));

    let kbd_bar = div()
        .w_full()
        .px(px(8.0))
        .pt(px(5.0))
        .pb(px(2.0))
        .border_t_1()
        .border_color(to_hsla(p.line.composite_over(p.overlay)))
        .text_size(ui_px(10.5))
        .text_color(to_hsla(p.faint))
        .child(sh.model_picker_kbd_hint());

    // Keyboard capture: ↑/↓ move highlight, Enter confirms highlighted entry, Esc closes popover.
    let search_for_key = search_ent;
    let state_for_key = state.clone();
    let on_sel_key = on_select.clone();
    let pop_for_key = pop_cx.entity().clone();
    let child_indices = Rc::new(all_child_indices);
    let special_ids: Vec<String> = matching_specials
        .iter()
        .map(|special| special.id.clone())
        .collect();
    let model_indices: Vec<usize> = groups
        .iter()
        .flat_map(|(_, indices)| indices.iter().copied())
        .collect();
    let mut root = v_col()
        .w(px(config.width_px))
        .gap(px(2.0))
        .capture_key_down(move |ev: &KeyDownEvent, window, cx| {
            if ev.keystroke.modifiers.platform
                || ev.keystroke.modifiers.control
                || ev.keystroke.modifiers.alt
            {
                return;
            }
            let composing =
                search_for_key.update(cx, |s, cx| s.marked_text_range(window, cx).is_some());
            if composing {
                return;
            }
            match ev.keystroke.key.as_str() {
                "down" => {
                    state_for_key.update(cx, |s, cx| {
                        s.move_highlight(1, total_selectable, &child_indices, cx);
                    });
                    pop_for_key.update(cx, |_, cx| cx.notify());
                    cx.stop_propagation();
                }
                "up" => {
                    state_for_key.update(cx, |s, cx| {
                        s.move_highlight(-1, total_selectable, &child_indices, cx);
                    });
                    pop_for_key.update(cx, |_, cx| cx.notify());
                    cx.stop_propagation();
                }
                "enter" => {
                    let index = state_for_key.read(cx).highlighted_idx;
                    if let Some(choice) =
                        picker_choice_at(index, &special_ids, &model_indices, &candidates)
                    {
                        on_sel_key(choice, window, cx);
                        pop_for_key.update(cx, |s, cx| s.dismiss(window, cx));
                        cx.stop_propagation();
                    }
                }
                "escape" => {
                    pop_for_key.update(cx, |s, cx| s.dismiss(window, cx));
                    cx.stop_propagation();
                }
                _ => {}
            }
        })
        .child(header)
        .child(list_body);

    if let Some(render_footer) = footer {
        root = root.child(render_footer(window, pop_cx));
    }

    root.child(kbd_bar)
}

fn get_or_load_picker_items(
    cached: &mut Option<Rc<Vec<ModelPickerItem>>>,
    loader: impl FnOnce() -> Vec<ModelPickerItem>,
) -> Rc<Vec<ModelPickerItem>> {
    match cached {
        Some(items) if !items.is_empty() => Rc::clone(items),
        _ => {
            let items = Rc::new(loader());
            if !items.is_empty() {
                *cached = Some(Rc::clone(&items));
            }
            items
        }
    }
}

fn picker_choice_at(
    index: usize,
    specials: &[String],
    model_indices: &[usize],
    candidates: &[ModelPickerItem],
) -> Option<ModelPickerChoice> {
    if index < specials.len() {
        specials.get(index).cloned().map(ModelPickerChoice::Special)
    } else {
        model_indices
            .get(index - specials.len())
            .map(|&model_index| ModelPickerChoice::Model(candidates[model_index].clone()))
    }
}

fn render_special_row(
    id: SharedString,
    sp: &ModelPickerSpecial,
    selected: bool,
    highlighted: bool,
    cx: &App,
    on_click: impl Fn(&gpui_kit::ClickEvent, &mut Window, &mut App) + 'static,
) -> gpui_kit::Stateful<Div> {
    let p = palette(cx);
    let mut row = menu_option(id, selected, cx, on_click)
        .h_auto()
        .py(px(6.0))
        .justify_between()
        .gap(px(8.0));
    if highlighted && !selected {
        row = row.bg(to_hsla(p.hover.composite_over(p.overlay)));
    }
    row.child(
        v_col()
            .flex_1()
            .min_w_0()
            .gap(px(1.0))
            .child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(to_hsla(p.ink))
                    .child(sp.label.clone()),
            )
            .children(sp.subtitle.clone().map(|sub| {
                div()
                    .text_size(ui_px(11.0))
                    .text_color(to_hsla(p.muted))
                    .child(sub)
            })),
    )
    .children(selected.then(|| {
        div()
            .flex_shrink_0()
            .text_color(to_hsla(p.accent_ink))
            .child(icon_xs(UiIcon::Check))
    }))
}

#[expect(
    clippy::too_many_arguments,
    reason = "model row renderer takes id, item, selection/highlight flags, localized capability labels, and click handler"
)]
fn render_model_row(
    id: SharedString,
    item: &ModelPickerItem,
    selected: bool,
    highlighted: bool,
    cap_reasoning: &'static str,
    cap_tools: &'static str,
    cap_vision: &'static str,
    cx: &App,
    on_click: impl Fn(&gpui_kit::ClickEvent, &mut Window, &mut App) + 'static,
) -> gpui_kit::Stateful<Div> {
    let p = palette(cx);
    let mut row = menu_option(id, selected, cx, on_click)
        .h_auto()
        .py(px(6.0))
        .items_start()
        .justify_between()
        .gap(px(8.0));
    if highlighted && !selected {
        row = row.bg(to_hsla(p.hover.composite_over(p.overlay)));
    }

    let has_meta = item.context_tokens.is_some() || item.reasoning || item.tools || item.vision;
    let mut meta_row = h_row().flex_wrap().gap(px(4.0));
    if let Some(ctx) = item.context_tokens {
        meta_row = meta_row.child(
            div()
                .text_size(ui_px(10.5))
                .font_family(mono_font_family(cx))
                .text_color(to_hsla(p.muted))
                .child(format_tokens_compact(Some(ctx))),
        );
    }
    let chip = |lbl: &'static str| {
        div()
            .px(px(5.0))
            .py(px(0.5))
            .rounded(px(4.0))
            .bg(to_hsla(p.sunken))
            .border_1()
            .border_color(to_hsla(p.line.composite_over(p.sunken)))
            .text_size(ui_px(10.0))
            .text_color(to_hsla(p.muted))
            .child(lbl)
    };
    if item.reasoning {
        meta_row = meta_row.child(chip(cap_reasoning));
    }
    if item.tools {
        meta_row = meta_row.child(chip(cap_tools));
    }
    if item.vision {
        meta_row = meta_row.child(chip(cap_vision));
    }

    // No `.truncate()` on `model_id` so full upstream identifiers wrap naturally instead of clipping.
    row.child(
        v_col()
            .flex_1()
            .min_w_0()
            .gap(px(3.0))
            .child(
                div()
                    .w_full()
                    .font_family(mono_font_family(cx))
                    .text_xs()
                    .font_weight(if selected {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .text_color(to_hsla(p.ink))
                    .child(SharedString::from(item.model_id.clone())),
            )
            .children(has_meta.then_some(meta_row)),
    )
    .children(selected.then(|| {
        div()
            .flex_shrink_0()
            .pt(px(1.0))
            .text_color(to_hsla(p.accent_ink))
            .child(icon_xs(UiIcon::Check))
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(pid: &str, pname: &str, mid: &str, reasoning: bool, vision: bool) -> ModelPickerItem {
        ModelPickerItem {
            id: format!("{pid}/{mid}"),
            provider_id: pid.into(),
            provider_name: pname.into(),
            model_id: mid.into(),
            context_tokens: Some(128_000),
            reasoning,
            tools: true,
            vision,
        }
    }

    fn filter_and_group_models<'a>(
        items: &'a [ModelPickerItem],
        query: &str,
    ) -> Vec<(&'a str, Vec<&'a ModelPickerItem>)> {
        filter_and_group_model_indices(items, query)
            .into_iter()
            .map(|(provider, indices)| {
                (
                    provider,
                    indices.into_iter().map(|index| &items[index]).collect(),
                )
            })
            .collect()
    }

    #[test]
    fn filter_and_group_preserves_provider_order_and_matches_capabilities() {
        let items = vec![
            item("p_ds", "DeepSeek", "deepseek-v4-pro", true, false),
            item("p_ant", "Anthropic", "claude-sonnet-5-5", true, true),
            item("p_ds", "DeepSeek", "deepseek-v4-flash", false, false),
        ];
        let all = filter_and_group_models(&items, "");
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].0, "DeepSeek");
        assert_eq!(all[0].1.len(), 2);
        assert_eq!(all[1].0, "Anthropic");

        let by_cap = filter_and_group_models(&items, Tr::new(Language::ZhCn).common().cap_vision());
        assert_eq!(by_cap.len(), 1);
        assert_eq!(by_cap[0].1[0].model_id, "claude-sonnet-5-5");

        let by_prov = filter_and_group_models(&items, "DEEP");
        assert_eq!(by_prov.len(), 1);
        assert_eq!(by_prov[0].1.len(), 2);
    }

    #[test]
    fn compute_all_selectable_child_indices_accounts_for_special_row_divider_and_past_80_wrap() {
        let items: Vec<ModelPickerItem> = (0..100)
            .map(|i| {
                let prov = if i < 50 { "OpenAI" } else { "Anthropic" };
                item(prov, prov, &format!("model-{i:03}"), i % 2 == 0, false)
            })
            .collect();
        let groups = filter_and_group_models(&items, "");
        assert_eq!(groups.len(), 2);

        // With 1 special row + 100 models across 2 providers:
        // - child 0: special row (selectable 0)
        // - child 1: menu divider
        // - child 2: group header "OpenAI"
        // - children 3..53: 50 OpenAI models (selectables 1..51)
        // - child 53: group header "Anthropic"
        // - children 54..104: 50 Anthropic models (selectables 51..101)
        let indices = compute_all_selectable_child_indices(1, &groups);
        assert_eq!(indices.len(), 101);
        assert_eq!(indices[0], 0);
        assert_eq!(indices[1], 3);
        assert_eq!(indices[50], 52);
        assert_eq!(indices[51], 54);
        assert_eq!(indices[100], 103);
    }

    #[cfg(feature = "test-support")]
    #[gpui_kit::test]
    fn picker_cache_refreshes_changed_models_when_reopened(cx: &mut gpui_kit::TestAppContext) {
        use gpui_kit::{AppContext as _, Render};
        use std::cell::{Cell, RefCell};
        struct Harness {
            picker: Entity<ModelPickerState>,
        }
        impl Render for Harness {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div()
            }
        }
        cx.update(gpui_kit::init);
        let source = Rc::new(RefCell::new(vec![item(
            "p_oa",
            "OpenAI",
            "old-model",
            true,
            true,
        )]));
        let calls = Rc::new(Cell::new(0));
        let config = ModelPickerConfig::new_lazy("cache-models", {
            let source = Rc::clone(&source);
            let calls = Rc::clone(&calls);
            move |_| {
                calls.set(calls.get() + 1);
                source.borrow().clone()
            }
        });
        let (harness, visual) = cx.add_window_view(|window, cx| Harness {
            picker: cx.new(|cx| ModelPickerState::new(window, cx)),
        });
        visual.update(|window, cx| {
            let picker = harness.read(cx).picker.clone();
            let first = picker.update(cx, |s, cx| s.candidates(&config, cx));
            source.borrow_mut()[0] = item("p_oa", "OpenAI", "new-model", false, false);
            let same_open = picker.update(cx, |s, cx| s.candidates(&config, cx));
            assert_eq!(same_open[0].model_id, "old-model");
            assert!(Rc::ptr_eq(&first, &same_open));
            assert_eq!(calls.get(), 1);
            picker.update(cx, |s, cx| s.reset_for_open(window, cx));
            let reopened = picker.update(cx, |s, cx| s.candidates(&config, cx));
            let Some(ModelPickerChoice::Model(chosen)) = picker_choice_at(0, &[], &[0], &reopened)
            else {
                panic!("reopened model must remain selectable");
            };
            assert_eq!(chosen.model_id, "new-model");
            assert!(!chosen.reasoning);
            assert!(!chosen.vision);
            assert_eq!(calls.get(), 2);
        });
    }

    #[cfg(feature = "test-support")]
    #[gpui_kit::test]
    fn picker_cache_does_not_pin_empty_list_until_models_arrive(cx: &mut gpui_kit::TestAppContext) {
        use gpui_kit::{AppContext as _, Render};
        use std::cell::{Cell, RefCell};
        struct Harness {
            picker: Entity<ModelPickerState>,
        }
        impl Render for Harness {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div()
            }
        }
        cx.update(gpui_kit::init);
        let source: Rc<RefCell<Vec<ModelPickerItem>>> = Rc::new(RefCell::new(Vec::new()));
        let calls = Rc::new(Cell::new(0));
        let config = ModelPickerConfig::new_lazy("empty-then-loaded", {
            let source = Rc::clone(&source);
            let calls = Rc::clone(&calls);
            move |_| {
                calls.set(calls.get() + 1);
                source.borrow().clone()
            }
        });
        let (harness, visual) = cx.add_window_view(|window, cx| Harness {
            picker: cx.new(|cx| ModelPickerState::new(window, cx)),
        });
        visual.update(|_, cx| {
            let picker = harness.read(cx).picker.clone();
            let empty = picker.update(cx, |s, cx| s.candidates(&config, cx));
            assert!(empty.is_empty());
            source
                .borrow_mut()
                .push(item("p_oa", "OpenAI", "gpt-5", true, false));
            let loaded = picker.update(cx, |s, cx| s.candidates(&config, cx));
            assert_eq!(loaded.len(), 1);
            assert_eq!(loaded[0].model_id, "gpt-5");
            assert_eq!(calls.get(), 2);
            // Once non-empty, stays cached within the same open session.
            let cached = picker.update(cx, |s, cx| s.candidates(&config, cx));
            assert!(Rc::ptr_eq(&loaded, &cached));
            assert_eq!(calls.get(), 2);
        });
    }
}
