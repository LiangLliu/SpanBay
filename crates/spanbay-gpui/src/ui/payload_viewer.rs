//! Unified response & payload viewer primitives (`PayloadViewer` + `payload_block`).
//!
//! Single visual and formatting contract for every HTTP/AI/Mock/Flow/Gateway/Agent payload across
//! the entire application:
//! - Automatic format detection (`JSON`, `XML`, `HTML`, `YAML`, `Text`, `Hex`, `Base64`)
//! - Strict zero-rewrite pretty-printing via `spanbay_response::response_viewer`
//! - Tree-sitter syntax highlighting synced with SpanBay's 16 OKLCH palettes
//! - Two cohesive forms sharing the same frame, micro-header, typography, and copy action:
//!   1. [`PayloadViewer`]: full Rope `EditorState(readonly)` workbench view (Pretty/Raw, Format
//!      picker, Soft Wrap, JSONPath/text filter, 10 MiB+ virtualization).
//!   2. [`payload_block`]: lightweight embedded card block (auto-sized, selectable highlighted
//!      code block via `TextView::markdown`, unified micro-header + 1-click Copy).

use gpui_kit::component::{
    input::{EditorState, InputEvent, InputState},
    scroll::ScrollableElement as _,
    text::{TextView, TextViewStyle},
    theme::Theme,
};
use std::cell::RefCell;
use std::sync::Arc;

use gpui_kit::{
    Anchor, AnyElement, App, AppContext as _, Context, Entity, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, StyleRefinement, Styled as _,
    Subscription, Task, Window, div, px, relative,
};
use spanbay_desktop::core::response_viewer::{
    ALL_RESPONSE_FORMATS, JsonPathFilterOutcomeDto, ResponseBodyFormat, detect_response_format,
    filter_response_jsonpath, format_label, format_response_body_with_indent,
};

use crate::bridge::{runtime, spawn_blocking_into};

use super::code_editor::{
    CodeEditorSurface, CodeLanguage, code_editor_config, new_code_editor_state,
};

use super::data::choice_chip;
use super::icons::{UiIcon, icon_xs};
use super::menus::menu_option;
use super::primitives::{
    Tone, badge, btn_ghost, btn_icon, btn_secondary, h_row, text_input, v_col,
};
use super::theme::{palette, to_hsla, ui_px};
use super::widgets::{popover, select_pill, tab_bar_segmented, tab_item};

/// Default inline preview ceiling so multi-card inspector drawers stay snappy while Copy keeps full
/// bytes.
const DEFAULT_COMPACT_PREVIEW_CHARS: usize = 24_000;
/// Maximum byte length to run inline synchronous pretty-printing in [`payload_block`].
const COMPACT_FORMAT_CAP: usize = 256 * 1024;

/// Bound retained payloads even when several inspectors display large bodies.
const PAYLOAD_BLOCK_CACHE_CAPACITY: usize = 32;
const PAYLOAD_BLOCK_CACHE_BYTES: usize = 8 * 1024 * 1024;

#[derive(Clone, PartialEq, Eq)]
struct PayloadBlockCacheKey {
    raw_len: usize,
    raw_hash: u64,
    content_type: Option<String>,
    format_override: Option<ResponseBodyFormat>,
    language_override: Option<CodeLanguage>,
    pretty: bool,
    max_preview_chars: usize,
    indent_unit: String,
}

#[derive(Clone)]
struct PayloadBlockCached {
    fmt: ResponseBodyFormat,
    is_diff: bool,
    fenced: SharedString,
    line_count: usize,
    truncated: bool,
    display_bytes_len: usize,
    copy_raw: SharedString,
}

thread_local! {
    static PAYLOAD_BLOCK_CACHE: RefCell<Vec<(PayloadBlockCacheKey, PayloadBlockCached)>> =
        RefCell::new(Vec::with_capacity(PAYLOAD_BLOCK_CACHE_CAPACITY));
}

fn hash_raw_payload(raw: &str) -> u64 {
    let mut hasher = std::hash::DefaultHasher::new();
    std::hash::Hash::hash(raw, &mut hasher);
    std::hash::Hasher::finish(&hasher)
}

fn make_payload_block_key(
    raw: &str,
    raw_hash: u64,
    opts: &PayloadBlockOptions<'_>,
    indent_unit: String,
) -> PayloadBlockCacheKey {
    PayloadBlockCacheKey {
        raw_len: raw.len(),
        raw_hash,
        content_type: opts.content_type.map(str::to_owned),
        format_override: opts.format_override,
        language_override: opts.language_override,
        pretty: opts.pretty,
        max_preview_chars: opts.max_preview_chars,
        indent_unit,
    }
}

fn truncate_chars_in_place(text: &mut String, max_chars: usize) -> bool {
    if text.len() <= max_chars {
        return false;
    }
    if let Some((byte_idx, _)) = text.char_indices().nth(max_chars) {
        text.truncate(byte_idx);
        true
    } else {
        false
    }
}

fn resolve_payload_block_cached(
    raw: &str,
    opts: &PayloadBlockOptions<'_>,
    indent_unit: String,
) -> PayloadBlockCached {
    let raw_hash = hash_raw_payload(raw);
    if let Some(hit) = PAYLOAD_BLOCK_CACHE.with(|cache| {
        let mut list = cache.borrow_mut();
        if let Some(pos) = list.iter().position(|(k, value)| {
            k.raw_len == raw.len()
                && k.raw_hash == raw_hash
                && k.content_type.as_deref() == opts.content_type
                && k.format_override == opts.format_override
                && k.language_override == opts.language_override
                && k.pretty == opts.pretty
                && k.max_preview_chars == opts.max_preview_chars
                && k.indent_unit == indent_unit
                && value.copy_raw.as_str() == raw
        }) {
            let entry = list.remove(pos);
            let val = entry.1.clone();
            list.push(entry);
            Some(val)
        } else {
            None
        }
    }) {
        return hit;
    }
    let key = make_payload_block_key(raw, raw_hash, opts, indent_unit);

    let fmt = key
        .format_override
        .unwrap_or_else(|| detect_response_format(opts.content_type, raw));
    let is_diff = key.language_override == Some(CodeLanguage::Diff)
        || (key.language_override.is_none()
            && fmt == ResponseBodyFormat::Text
            && looks_like_diff(raw));
    let fence_lang = if let Some(lang) = key.language_override {
        lang.highlighter_name()
    } else if is_diff {
        CodeLanguage::Diff.highlighter_name()
    } else {
        CodeLanguage::from_response_format(fmt).highlighter_name()
    };

    let (display_text, truncated) = if key.language_override.is_none()
        && key.pretty
        && fmt != ResponseBodyFormat::Text
        && raw.len() <= COMPACT_FORMAT_CAP
    {
        let mut text =
            format_response_body_with_indent(raw, fmt, COMPACT_FORMAT_CAP, &key.indent_unit).text;
        let truncated = truncate_chars_in_place(&mut text, key.max_preview_chars);
        (text, truncated)
    } else if raw.len() > key.max_preview_chars {
        match raw.char_indices().nth(key.max_preview_chars) {
            Some((end, _)) => (raw[..end].to_owned(), true),
            None => (raw.to_owned(), false),
        }
    } else {
        (raw.to_owned(), false)
    };
    let display_bytes_len = display_text.len();
    let line_count = display_text
        .lines()
        .count()
        .max(usize::from(!display_text.is_empty()));
    let fenced = SharedString::from(fence_code(display_text.trim_end_matches('\n'), fence_lang));
    let copy_raw = SharedString::from(raw.to_owned());

    let built = PayloadBlockCached {
        fmt,
        is_diff,
        fenced,
        line_count,
        truncated,
        display_bytes_len,
        copy_raw,
    };
    let entry_bytes = built.copy_raw.len().saturating_add(built.fenced.len());
    PAYLOAD_BLOCK_CACHE.with(|cache| {
        let mut list = cache.borrow_mut();
        let mut used: usize = list
            .iter()
            .map(|(_, value)| value.copy_raw.len() + value.fenced.len())
            .sum();
        // Retain one oversized preview so its Copy buffer is not rebuilt on every frame.
        while !list.is_empty()
            && (list.len() >= PAYLOAD_BLOCK_CACHE_CAPACITY
                || used.saturating_add(entry_bytes) > PAYLOAD_BLOCK_CACHE_BYTES)
        {
            let (_, evicted) = list.remove(0);
            used -= evicted.copy_raw.len() + evicted.fenced.len();
        }
        list.push((key, built.clone()));
    });
    built
}
/// Maps a [`ResponseBodyFormat`] to a compiled Tree-sitter language identifier in `gpui-kit`.
#[must_use]
pub fn highlighter_for_format(format: ResponseBodyFormat) -> &'static str {
    CodeLanguage::from_response_format(format).highlighter_name()
}

/// Configuration for the embedded [`payload_block`] card.
pub struct PayloadBlockOptions<'a> {
    /// Optional left heading shown before the format badge (e.g. `"Response Body"`).
    pub title: Option<&'a str>,
    /// Optional HTTP `Content-Type` header hint used for automatic format detection.
    pub content_type: Option<&'a str>,
    /// Explicit format override bypassing auto-detection when `Some`.
    pub format_override: Option<ResponseBodyFormat>,
    /// Explicit code language override (takes precedence over `format_override` for syntax
    /// highlighting, enabling Rust/JS/TS/SQL/Bash/GraphQL/TOML/Diff blocks).
    pub language_override: Option<CodeLanguage>,
    /// Whether to auto-format structured formats (JSON/XML/HTML/YAML). Defaults to `true`.
    pub pretty: bool,
    /// Optional vertical scroll cap in logical pixels (e.g. `Some(280.0)` inside cards).
    pub max_height_px: Option<f32>,
    /// Maximum character budget rendered inline (Copy always copies full `raw`).
    pub max_preview_chars: usize,
    /// Whether to display the unified micro-header bar (format badge, line count, copy).
    pub show_header: bool,
    /// Whether to show the built-in 1-click Copy button in the micro-header.
    pub show_copy: bool,
    /// Optional extra action element placed beside the Copy button (e.g., Expand / Raw toggle).
    pub extra_actions: Option<AnyElement>,
}

impl Default for PayloadBlockOptions<'_> {
    fn default() -> Self {
        Self {
            title: None,
            content_type: None,
            format_override: None,
            language_override: None,
            pretty: true,
            max_height_px: Some(300.0),
            max_preview_chars: DEFAULT_COMPACT_PREVIEW_CHARS,
            show_header: true,
            show_copy: true,
            extra_actions: None,
        }
    }
}

/// Renders a unified, auto-detected, syntax-highlighted, selectable payload block for embedded
/// panels (History Sent Request, AI Raw, Flow Step Output, Mock Traffic & Buckets, Usage/Gateway
/// Call Payloads, Agent Tool Args/Output, Diagnostics).
#[must_use]
pub fn payload_block(
    id: impl Into<SharedString>,
    raw: &str,
    opts: PayloadBlockOptions<'_>,
    cx: &App,
) -> AnyElement {
    let id_str = id.into();
    let p = palette(cx);
    let cfg = code_editor_config(cx);
    let ex = super::i18n::tr(cx).exchange();

    let cached = resolve_payload_block_cached(raw, &opts, cfg.indent_unit());
    let fmt = cached.fmt;
    let is_diff = cached.is_diff;
    let meta_str = ex.payload_lines_size(
        cached.line_count,
        super::data::format_bytes(raw.len() as u64),
    );
    let (fmt_badge_label, fmt_tone) = if let Some(lang) = opts.language_override {
        let tone = if lang == CodeLanguage::Plain {
            Tone::Neutral
        } else {
            Tone::Accent
        };
        (lang.label(), tone)
    } else if is_diff {
        ("Diff", Tone::Accent)
    } else {
        let tone = if fmt != ResponseBodyFormat::Text {
            Tone::Accent
        } else {
            Tone::Neutral
        };
        (format_label(fmt), tone)
    };
    let mut code_style = StyleRefinement {
        background: Some(to_hsla(p.sunken).into()),
        ..Default::default()
    };
    code_style.text.line_height = Some(relative(cfg.line_height_ratio()));
    let mut tv_style = TextViewStyle::default().code_block(code_style);
    tv_style.highlight_theme = Theme::global(cx).highlight_theme.clone();
    tv_style.is_dark = p.is_dark;
    let tv = TextView::markdown(SharedString::from(format!("{id_str}-tv")), cached.fenced)
        .selectable(true)
        .style(tv_style);

    let mut root = v_col()
        .w_full()
        .rounded(px(7.0))
        .bg(to_hsla(p.sunken))
        .border_1()
        .border_color(to_hsla(p.line_strong.composite_over(p.sunken)))
        .overflow_hidden();

    if opts.show_header {
        let copy_raw = cached.copy_raw.clone();
        let mut header = h_row()
            .w_full()
            .justify_between()
            .gap(px(8.0))
            .px(px(10.0))
            .py(px(5.0))
            .bg(to_hsla(p.pane))
            .border_b_1()
            .border_color(to_hsla(p.line.composite_over(p.pane)));

        let mut left = h_row().gap(px(6.0)).min_w_0();
        if let Some(title) = opts.title {
            left = left.child(
                div()
                    .text_xs()
                    .font_weight(gpui_kit::FontWeight::MEDIUM)
                    .text_color(to_hsla(p.ink))
                    .truncate()
                    .child(SharedString::from(title.to_owned())),
            );
        }
        left = left.child(badge(fmt_badge_label, fmt_tone, cx)).child(
            div()
                .text_size(ui_px(11.0))
                .text_color(to_hsla(p.faint))
                .child(SharedString::from(meta_str)),
        );

        let mut right = h_row().gap(px(4.0)).flex_shrink_0();
        if let Some(extra) = opts.extra_actions {
            right = right.child(extra);
        }
        if opts.show_copy {
            right = right.child(
                btn_ghost(
                    SharedString::from(format!("{id_str}-cp")),
                    ex.payload_copy(),
                )
                .icon(icon_xs(UiIcon::Copy))
                .on_click(move |_, _, cx| {
                    let msg = super::i18n::tr(cx).common().copied();
                    super::feedback::copy_with_feedback(&copy_raw, msg, cx);
                }),
            );
        }
        header = header.child(left).child(right);
        root = root.child(header);
    }

    let body_el: AnyElement = if let Some(max_h) = opts.max_height_px {
        div()
            .id(SharedString::from(format!("{id_str}-scroll")))
            .w_full()
            .max_h(px(max_h))
            .px(px(10.0))
            .py(px(6.0))
            .overflow_scrollbar()
            .child(tv)
            .into_any_element()
    } else {
        div()
            .id(SharedString::from(format!("{id_str}-scroll")))
            .w_full()
            .px(px(10.0))
            .py(px(6.0))
            .overflow_x_scrollbar()
            .child(tv)
            .into_any_element()
    };
    root = root.child(body_el);

    if cached.truncated {
        root = root.child(
            div()
                .w_full()
                .px(px(10.0))
                .py(px(4.0))
                .bg(to_hsla(p.pane))
                .border_t_1()
                .border_color(to_hsla(p.line.composite_over(p.pane)))
                .text_size(ui_px(11.0))
                .text_color(to_hsla(p.muted))
                .child(SharedString::from(ex.payload_truncated_preview(
                    super::data::format_bytes(cached.display_bytes_len as u64),
                    super::data::format_bytes(raw.len() as u64),
                ))),
        );
    }

    root.into_any_element()
}

/// Shared compact format picker + Pretty/Raw + Soft Wrap toolbar cluster reused by both
/// [`PayloadViewer`] and `RequestsView` HTTP response pane so every full viewer shares the exact
/// same visual grammar.
#[expect(
    clippy::too_many_arguments,
    reason = "format toolbar cluster takes id prefix, current format, pretty/wrap flags, and three callbacks"
)]
#[must_use]
pub fn payload_format_picker(
    id_prefix: &'static str,
    format: ResponseBodyFormat,
    pretty: bool,
    soft_wrap: bool,
    on_toggle_pretty: impl Fn(bool, &mut Window, &mut App) + 'static,
    on_pick_format: impl Fn(ResponseBodyFormat, &mut Window, &mut App) + Clone + 'static,
    on_toggle_wrap: impl Fn(&mut Window, &mut App) + 'static,
    cx: &App,
) -> AnyElement {
    let ex = super::i18n::tr(cx).exchange();
    h_row()
        .gap(px(6.0))
        .flex_shrink_0()
        .child(
            tab_bar_segmented(SharedString::from(format!("{id_prefix}-pr-seg")))
                .selected_index(usize::from(!pretty))
                .child(tab_item(ex.body_pretty()))
                .child(tab_item(ex.body_raw()))
                .on_click(move |idx, window, cx| {
                    on_toggle_pretty(*idx == 0, window, cx);
                }),
        )
        .child(
            popover(SharedString::from(format!("{id_prefix}-fmt-pop")))
                .anchor(Anchor::TopRight)
                .trigger(select_pill(
                    SharedString::from(format!("{id_prefix}-fmt-btn")),
                    format_label(format),
                    false,
                    cx,
                ))
                .content(move |_, _, pop_cx| {
                    let pop_p = palette(pop_cx);
                    let mut col = v_col().w(px(124.0)).gap(px(2.0));
                    for fmt in ALL_RESPONSE_FORMATS {
                        let sel = fmt == format;
                        let cb = on_pick_format.clone();
                        let ph = pop_cx.entity().clone();
                        col = col.child(
                            menu_option(
                                SharedString::from(format!("{id_prefix}-fmt-{fmt:?}")),
                                sel,
                                pop_cx,
                                move |_, window, cx| {
                                    cb(fmt, window, cx);
                                    ph.update(cx, |s, cx| s.dismiss(window, cx));
                                },
                            )
                            .justify_between()
                            .child(div().text_xs().child(format_label(fmt)))
                            .children(sel.then(|| {
                                div()
                                    .text_color(to_hsla(pop_p.accent_ink))
                                    .child(icon_xs(UiIcon::Check))
                            })),
                        );
                    }
                    col
                }),
        )
        .child(
            choice_chip(
                SharedString::from(format!("{id_prefix}-wrap")),
                ex.payload_wrap(),
                soft_wrap,
                cx,
            )
            .on_click(move |_, window, cx| {
                on_toggle_wrap(window, cx);
            }),
        )
        .into_any_element()
}

/// Full interactive Rope-backed payload viewer (`Entity<PayloadViewer>`).
///
/// Used by primary payload panes (`HistoryView` Body, `WorkflowMonitorModal` full-output dialog,
/// and any large read-only payload panel) to provide identical Pretty/Raw, Format switching,
/// Soft Wrap, JSONPath/text filtering, Tree-sitter highlighting, line numbers, and 1-click Copy.
pub struct PayloadViewer {
    id_prefix: &'static str,
    editor: Entity<EditorState>,
    filter_input: Entity<InputState>,
    raw: Arc<String>,
    raw_bytes_len: usize,
    displayed_line_count: usize,
    format: ResponseBodyFormat,
    pretty: bool,
    soft_wrap_override: Option<bool>,
    formatted_cache: Option<SharedString>,
    filter_result: Option<(bool, String)>,
    copied_flash: bool,
    show_filter: bool,
    formatting_in_flight: bool,
    task_generation: u64,
    processing_task: Option<Task<()>>,
    _subs: Vec<Subscription>,
}

impl PayloadViewer {
    /// Creates an empty viewer.
    pub fn new(
        id_prefix: &'static str,
        show_filter: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let editor = new_code_editor_state(CodeLanguage::Plain, window, cx);
        let ph = super::i18n::tr(cx).exchange().payload_filter_placeholder();
        let filter_input = cx.new(|cx| InputState::new(window, cx).placeholder(ph));
        let sub = cx.subscribe_in(
            &filter_input,
            window,
            |this, _, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    this.apply_filter(window, cx);
                }
            },
        );
        Self {
            id_prefix,
            editor,
            filter_input,
            raw: Arc::new(String::new()),
            raw_bytes_len: 0,
            displayed_line_count: 0,
            format: ResponseBodyFormat::Text,
            pretty: true,
            soft_wrap_override: None,
            formatted_cache: None,
            filter_result: None,
            copied_flash: false,
            show_filter,
            formatting_in_flight: false,
            task_generation: 0,
            processing_task: None,
            _subs: vec![sub],
        }
    }

    /// Live-updates the viewer editor's Tab indentation width (superseded automatically on render
    /// by [`CodeEditorSurface`], retained for immediate synchronous test assertions).
    pub fn set_tab_size(&mut self, spaces: u8, cx: &mut Context<Self>) {
        let mut tab = code_editor_config(cx).tab_config();
        tab.tab_size = usize::from(spaces.clamp(1, 8));
        self.editor.update(cx, |e, cx| e.set_tab_size(tab, cx));
    }

    /// Loads plain or structured text with automatic format detection and highlighting.
    pub fn set_text(
        &mut self,
        raw: impl Into<String>,
        content_type: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = raw.into();
        let fmt = detect_response_format(content_type, &text);
        self.raw_bytes_len = text.len();
        self.raw = Arc::new(text);
        self.format = fmt;
        self.pretty = true;
        self.copied_flash = false;
        self.filter_result = None;
        self.filter_input
            .update(cx, |i, cx| i.set_value("", window, cx));
        self.sync_editor(window, cx);
    }

    /// Returns the currently displayed text in the underlying Rope editor.
    #[must_use]
    pub fn displayed_text(&self, cx: &App) -> String {
        self.editor.read(cx).value().to_string()
    }

    /// Number of lines in the published editor text, computed when the text changes.
    #[must_use]
    pub const fn line_count(&self) -> usize {
        self.displayed_line_count
    }

    /// Currently active [`ResponseBodyFormat`].
    #[must_use]
    pub const fn format(&self) -> ResponseBodyFormat {
        self.format
    }

    #[cfg(any(test, feature = "test-support"))]
    /// Whether Pretty formatting is currently enabled.
    #[must_use]
    pub const fn is_pretty(&self) -> bool {
        self.pretty
    }

    #[cfg(any(test, feature = "test-support"))]
    /// Whether Soft Wrap is currently enabled (respecting local override or global default).
    #[must_use]
    pub fn is_soft_wrap(&self) -> bool {
        self.soft_wrap_override.unwrap_or(true)
    }

    pub fn set_format(
        &mut self,
        format: ResponseBodyFormat,
        pretty: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.format = format;
        self.pretty = pretty;
        self.filter_result = None;
        self.copied_flash = false;
        self.sync_editor(window, cx);
    }

    pub fn toggle_wrap(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let cur = self
            .soft_wrap_override
            .unwrap_or_else(|| code_editor_config(cx).soft_wrap);
        let next = !cur;
        self.soft_wrap_override = Some(next);
        self.editor
            .update(cx, |e, cx| e.set_soft_wrap(next, window, cx));
        cx.notify();
    }

    pub fn apply_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let expr = self.filter_input.read(cx).value().trim().to_owned();
        if expr.is_empty() {
            self.filter_result = None;
            self.sync_editor(window, cx);
            return;
        }
        self.processing_task = None;
        self.task_generation = self.task_generation.wrapping_add(1);
        let generation = self.task_generation;
        let cap = runtime(cx).state().settings().data.response_body_cap();
        let raw = Arc::clone(&self.raw);
        let win = window.window_handle();
        if expr.starts_with('$') {
            let work = move || {
                let result = filter_response_jsonpath(&raw, &expr, cap);
                let lines = match &result {
                    JsonPathFilterOutcomeDto::Filtered { text, .. } => text.lines().count(),
                    JsonPathFilterOutcomeDto::Error { .. } => 0,
                };
                (result, lines)
            };
            if self.raw_bytes_len <= COMPACT_FORMAT_CAP {
                self.apply_jsonpath_result(work(), window, cx);
            } else {
                self.processing_task = Some(spawn_blocking_into(
                    cx,
                    move |_| work(),
                    move |this, result, cx| {
                        this.processing_task = None;
                        if this.task_generation != generation {
                            return;
                        }
                        let weak = cx.entity().downgrade();
                        cx.defer(move |cx| {
                            let _ = win.update(cx, |_, window, cx| {
                                if let Some(view) = weak.upgrade() {
                                    view.update(cx, |this, cx| {
                                        if this.task_generation == generation {
                                            this.apply_jsonpath_result(result, window, cx);
                                            cx.notify();
                                        }
                                    });
                                }
                            });
                        });
                    },
                ));
            }
        } else {
            let cached = self.formatted_cache.clone();
            let format = self.format;
            let pretty = self.pretty;
            let indent = code_editor_config(cx).indent_unit();
            let work = move || {
                let base = cached.unwrap_or_else(|| {
                    format_payload_text(&raw, format, pretty, cap, &indent).into()
                });
                let (text, count) = filter_payload_lines(&base, &expr);
                (base, text, count)
            };
            if self.raw_bytes_len <= COMPACT_FORMAT_CAP {
                self.apply_lines_result(work(), window, cx);
            } else {
                self.processing_task = Some(spawn_blocking_into(
                    cx,
                    move |_| work(),
                    move |this, result, cx| {
                        this.processing_task = None;
                        if this.task_generation != generation {
                            return;
                        }
                        let weak = cx.entity().downgrade();
                        cx.defer(move |cx| {
                            let _ = win.update(cx, |_, window, cx| {
                                if let Some(view) = weak.upgrade() {
                                    view.update(cx, |this, cx| {
                                        if this.task_generation == generation {
                                            this.apply_lines_result(result, window, cx);
                                            cx.notify();
                                        }
                                    });
                                }
                            });
                        });
                    },
                ));
            }
        }
        cx.notify();
    }

    fn apply_jsonpath_result(
        &mut self,
        (result, lines): (JsonPathFilterOutcomeDto, usize),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match result {
            JsonPathFilterOutcomeDto::Filtered { text, mode } => {
                self.formatting_in_flight = false;
                self.filter_result = Some((true, mode));
                self.displayed_line_count = lines;
                self.editor.update(cx, |e, cx| {
                    e.set_highlighter("json", cx);
                    e.set_value(text, window, cx);
                });
            }
            JsonPathFilterOutcomeDto::Error { message } => {
                self.filter_result = Some((false, message));
                if self.formatting_in_flight {
                    // Filtering cancelled the in-flight initial format while the editor was blank;
                    // resume formatting so the user still sees the payload alongside the error.
                    self.sync_editor(window, cx);
                }
            }
        }
    }

    fn apply_lines_result(
        &mut self,
        (base, text, count): (SharedString, String, usize),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.formatting_in_flight = false;
        self.formatted_cache = Some(base);
        self.displayed_line_count = count;
        self.filter_result = Some((
            true,
            super::i18n::tr(cx).requests().act_lines_matched(count),
        ));
        self.editor
            .update(cx, |e, cx| e.set_value(text, window, cx));
    }

    fn apply_formatted_text(
        &mut self,
        (text, lines): (String, usize),
        window: &mut Window,
        cx: &mut App,
    ) {
        let text = SharedString::from(text);
        self.formatting_in_flight = false;
        self.displayed_line_count = lines;
        self.formatted_cache =
            (self.pretty && self.format != ResponseBodyFormat::Text).then(|| text.clone());
        let highlighter = highlighter_for_format(self.format);
        self.editor.update(cx, |e, cx| {
            e.set_highlighter(highlighter, cx);
            e.set_value(text, window, cx);
        });
    }

    fn sync_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.processing_task = None;
        self.formatted_cache = None;
        self.task_generation = self.task_generation.wrapping_add(1);
        let generation = self.task_generation;
        let raw = Arc::clone(&self.raw);
        let format = self.format;
        let pretty = self.pretty;
        let cap = runtime(cx).state().settings().data.response_body_cap();
        let indent = code_editor_config(cx).indent_unit();
        let work = move || {
            let text = format_payload_text(&raw, format, pretty, cap, &indent);
            let lines = text.lines().count();
            (text, lines)
        };
        if self.raw_bytes_len <= COMPACT_FORMAT_CAP {
            self.apply_formatted_text(work(), window, cx);
            cx.notify();
        } else {
            self.formatting_in_flight = true;
            self.editor.update(cx, |e, cx| e.set_value("", window, cx));
            self.displayed_line_count = 0;
            let win = window.window_handle();
            self.processing_task = Some(spawn_blocking_into(
                cx,
                move |_| work(),
                move |this, text, cx| {
                    this.processing_task = None;
                    if this.task_generation != generation {
                        return;
                    }
                    let weak = cx.entity().downgrade();
                    cx.defer(move |cx| {
                        let _ = win.update(cx, |_, window, cx| {
                            if let Some(view) = weak.upgrade() {
                                view.update(cx, |this, cx| {
                                    if this.task_generation == generation {
                                        this.apply_formatted_text(text, window, cx);
                                        cx.notify();
                                    }
                                });
                            }
                        });
                    });
                },
            ));
            cx.notify();
        }
    }
}

impl Render for PayloadViewer {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let ex = super::i18n::tr(cx).exchange();
        let ent_pr = cx.entity().clone();
        let ent_fmt = cx.entity().clone();
        let ent_wr = cx.entity().clone();
        let cur_fmt = self.format;
        let meta = ex.payload_lines_size(
            self.displayed_line_count,
            super::data::format_bytes(self.raw_bytes_len as u64),
        );

        let mut bar = h_row()
            .w_full()
            .flex_shrink_0()
            .justify_between()
            .gap(px(6.0))
            .px(px(10.0))
            .py(px(6.0))
            .bg(to_hsla(p.pane))
            .border_b_1()
            .border_color(to_hsla(p.line.composite_over(p.pane)));

        let effective_wrap = self
            .soft_wrap_override
            .unwrap_or_else(|| code_editor_config(cx).soft_wrap);
        let mut left = h_row().gap(px(6.0)).flex_wrap();
        left = left.child(payload_format_picker(
            self.id_prefix,
            self.format,
            self.pretty,
            effective_wrap,
            move |pretty, window, cx| {
                ent_pr.update(cx, |this, cx| this.set_format(cur_fmt, pretty, window, cx));
            },
            move |fmt, window, cx| {
                ent_fmt.update(cx, |this, cx| this.set_format(fmt, true, window, cx));
            },
            move |window, cx| {
                ent_wr.update(cx, |this, cx| this.toggle_wrap(window, cx));
            },
            cx,
        ));

        if self.show_filter {
            left = left
                .child(div().w(px(210.0)).child(text_input(&self.filter_input)))
                .child(
                    btn_secondary(
                        SharedString::from(format!("{}-flt-go", self.id_prefix)),
                        ex.resp_http_tabs_filter(),
                    )
                    .on_click(cx.listener(|this, _, window, cx| this.apply_filter(window, cx))),
                );
            if let Some((ok, mode)) = &self.filter_result {
                left = left
                    .child(
                        btn_ghost(
                            SharedString::from(format!("{}-flt-rst", self.id_prefix)),
                            ex.resp_http_tabs_reset(),
                        )
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.filter_input
                                .update(cx, |i, cx| i.set_value("", window, cx));
                            this.filter_result = None;
                            this.sync_editor(window, cx);
                        })),
                    )
                    .child(badge(
                        mode.clone(),
                        if *ok { Tone::Accent } else { Tone::Danger },
                        cx,
                    ));
            }
        }

        let copy_lbl = if self.copied_flash {
            ex.payload_copied()
        } else {
            ex.payload_copy()
        };
        let right = h_row()
            .gap(px(6.0))
            .flex_shrink_0()
            .child(
                div()
                    .text_size(ui_px(11.0))
                    .text_color(to_hsla(p.faint))
                    .child(SharedString::from(meta)),
            )
            .child(
                btn_icon(
                    SharedString::from(format!("{}-copy", self.id_prefix)),
                    UiIcon::Copy,
                )
                .tooltip(copy_lbl)
                .on_click(cx.listener(|this, _, _, cx| {
                    let txt = this.displayed_text(cx);
                    this.copied_flash = super::feedback::copy_text(&txt, cx);
                    cx.notify();
                })),
            );

        bar = bar.child(left).child(right);

        v_col()
            .size_full()
            .min_h_0()
            .rounded(px(7.0))
            .border_1()
            .border_color(to_hsla(p.line_strong.composite_over(p.surface)))
            .overflow_hidden()
            .child(bar)
            .child(
                v_col()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .bg(to_hsla(p.surface))
                    .p(px(6.0))
                    .child(
                        CodeEditorSurface::new(&self.editor)
                            .readonly(true)
                            .soft_wrap_override(self.soft_wrap_override),
                    ),
            )
    }
}

fn looks_like_diff(text: &str) -> bool {
    text.starts_with("diff --git ")
        || text.starts_with("@@ ")
        || ((text.starts_with("--- ") || text.contains("\n--- "))
            && (text.contains("\n+++ ") || text.contains("\n@@ ")))
        || (text.contains("\n@@ ") && (text.contains("--- ") || text.contains("+++ ")))
}

fn fence_code(text: &str, lang: &str) -> String {
    let mut fence = String::from("````");
    while text.contains(&fence) {
        fence.push('`');
    }
    format!("{fence}{lang}\n{text}\n{fence}")
}

fn format_payload_text(
    raw: &str,
    format: ResponseBodyFormat,
    pretty: bool,
    cap: usize,
    indent: &str,
) -> String {
    if pretty && format != ResponseBodyFormat::Text {
        format_response_body_with_indent(raw, format, cap, indent).text
    } else {
        raw.to_owned()
    }
}

fn filter_payload_lines(base: &str, query: &str) -> (String, usize) {
    let mut text = String::new();
    let mut count = 0;
    for line in base
        .lines()
        .filter(|line| super::contains_case_insensitive(line, query))
    {
        if count > 0 {
            text.push('\n');
        }
        text.push_str(line);
        count += 1;
    }
    (text, count)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn payload_cache_tracks_content_options_and_unicode_boundaries() {
        let opts = PayloadBlockOptions {
            pretty: false,
            max_preview_chars: 3,
            ..PayloadBlockOptions::default()
        };
        let first = resolve_payload_block_cached("甲乙丙丁", &opts, "  ".into());
        let changed = resolve_payload_block_cached("甲乙新丁", &opts, "  ".into());
        assert!(first.truncated);
        assert!(first.fenced.contains("甲乙丙"));
        assert!(!first.fenced.contains('丁'));
        assert!(changed.fenced.contains("甲乙新"));
        assert_eq!(changed.copy_raw.as_str(), "甲乙新丁");

        let full = PayloadBlockOptions {
            pretty: false,
            max_preview_chars: 4,
            ..PayloadBlockOptions::default()
        };
        let untruncated = resolve_payload_block_cached("甲乙丙丁", &full, "  ".into());
        assert!(!untruncated.truncated);
        assert!(untruncated.fenced.contains("甲乙丙丁"));
    }

    #[test]
    fn payload_cache_invalidates_format_indentation_and_highlighter() {
        let raw = r#"{"orders":[{"id":7}]}"#;
        let opts = PayloadBlockOptions::default();
        let pretty = resolve_payload_block_cached(raw, &opts, "  ".into());
        let repeat = resolve_payload_block_cached(raw, &opts, "  ".into());
        assert_eq!(pretty.fenced.as_ptr(), repeat.fenced.as_ptr());

        let raw_opts = PayloadBlockOptions {
            pretty: false,
            ..PayloadBlockOptions::default()
        };
        let compact = resolve_payload_block_cached(raw, &raw_opts, "  ".into());
        assert!(pretty.fenced.contains("\n  \"orders\""));
        assert!(compact.fenced.contains(raw));
        assert!(!compact.fenced.contains("\n  \"orders\""));

        let tabs = resolve_payload_block_cached(raw, &opts, "\t".into());
        assert!(tabs.fenced.contains("\n\t\"orders\""));

        let text_opts = PayloadBlockOptions {
            format_override: Some(ResponseBodyFormat::Text),
            ..PayloadBlockOptions::default()
        };
        let plain = resolve_payload_block_cached(raw, &text_opts, "  ".into());
        assert_eq!(plain.fmt, ResponseBodyFormat::Text);
        assert!(plain.fenced.contains(raw));
        assert!(!plain.fenced.starts_with("```json\n"));
        let diff_opts = PayloadBlockOptions {
            language_override: Some(CodeLanguage::Diff),
            ..PayloadBlockOptions::default()
        };
        let diff = resolve_payload_block_cached(raw, &diff_opts, "  ".into());
        assert!(diff.fenced.contains("```diff\n"));

        let yaml_opts = PayloadBlockOptions {
            content_type: Some("application/yaml"),
            pretty: false,
            ..PayloadBlockOptions::default()
        };
        let json_opts = PayloadBlockOptions {
            content_type: Some("application/json"),
            pretty: false,
            ..PayloadBlockOptions::default()
        };
        let yaml = resolve_payload_block_cached("status: ready", &yaml_opts, "  ".into());
        let json = resolve_payload_block_cached("status: ready", &json_opts, "  ".into());
        assert!(yaml.fenced.contains("```yaml\n"));
        assert!(json.fenced.contains("```json\n"));
    }

    #[test]
    fn oversized_payload_retains_the_full_copy_buffer_across_frames() {
        let raw = "x".repeat(PAYLOAD_BLOCK_CACHE_BYTES + 1);
        let opts = PayloadBlockOptions {
            pretty: false,
            ..PayloadBlockOptions::default()
        };
        let first = resolve_payload_block_cached(&raw, &opts, "  ".into());
        let next = resolve_payload_block_cached(&raw, &opts, "  ".into());
        assert!(next.truncated);
        assert_eq!(next.copy_raw.as_str(), raw);
        assert_eq!(first.copy_raw.as_ptr(), next.copy_raw.as_ptr());
    }

    #[cfg(feature = "test-support")]
    #[gpui_kit::test]
    fn published_line_count_tracks_replacement_filter_reset_and_error(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use crate::bridge::CoreBridge;
        use spanbay_desktop::runtime::DesktopRuntime;
        let rt = Arc::new(DesktopRuntime::open_in_memory().expect("memory runtime"));
        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(CoreBridge::new(Arc::clone(&rt)));
            crate::ui::apply_palette(
                spanbay_desktop::theme::PaletteId::Ming,
                false,
                &rt.state().settings().appearance,
                cx,
            );
        });
        let (viewer, visual) = cx.add_window_view(|window, cx| {
            PayloadViewer::new("line-count-viewer", true, window, cx)
        });
        visual.update(|window, cx| {
            viewer.update(cx, |view, cx| {
                view.set_text("alpha\nbeta", Some("text/plain"), window, cx);
                assert_eq!(view.line_count(), 2);
                view.filter_input
                    .update(cx, |i, cx| i.set_value("beta", window, cx));
                view.apply_filter(window, cx);
                assert_eq!(view.displayed_text(cx), "beta");
                assert_eq!(view.line_count(), 1);
                view.filter_input
                    .update(cx, |i, cx| i.set_value("", window, cx));
                view.apply_filter(window, cx);
                assert_eq!(view.line_count(), 2);
                view.set_text("alphabeta\n", Some("text/plain"), window, cx);
                assert_eq!(view.line_count(), 1);
                view.set_text(r#"{"orders":[1,2]}"#, Some("application/json"), window, cx);
                assert!(view.line_count() > 1);
                view.filter_input
                    .update(cx, |i, cx| i.set_value("$.orders[0]", window, cx));
                view.apply_filter(window, cx);
                assert_eq!(view.displayed_text(cx), "1");
                assert_eq!(view.line_count(), 1);
                view.filter_input
                    .update(cx, |i, cx| i.set_value("$[", window, cx));
                view.apply_filter(window, cx);
                assert_eq!(view.displayed_text(cx), "1");
                assert_eq!(view.line_count(), 1);
            });
        });
        rt.shutdown_blocking();
    }

    #[cfg(feature = "test-support")]
    #[gpui_kit::test]
    fn large_payload_invalid_jsonpath_resumes_formatting_without_blank_editor(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use crate::bridge::CoreBridge;
        use spanbay_desktop::runtime::DesktopRuntime;
        use std::time::Duration;
        cx.background_executor.allow_parking();
        let rt = Arc::new(DesktopRuntime::open_in_memory().expect("memory runtime"));
        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(CoreBridge::new(Arc::clone(&rt)));
            crate::ui::apply_palette(
                spanbay_desktop::theme::PaletteId::Ming,
                false,
                &rt.state().settings().appearance,
                cx,
            );
        });
        let (viewer, visual) = cx.add_window_view(|window, cx| {
            PayloadViewer::new("large-payload-viewer", true, window, cx)
        });
        let big = format!(r#"{{"pad":"{}"}}"#, "a".repeat(COMPACT_FORMAT_CAP + 1024));
        visual.update(|window, cx| {
            viewer.update(cx, |view, cx| {
                view.set_text(big, Some("application/json"), window, cx);
                assert!(view.formatting_in_flight);
                view.filter_input
                    .update(cx, |i, cx| i.set_value("$[", window, cx));
                view.apply_filter(window, cx);
            });
        });
        for _ in 0..80 {
            visual.run_until_parked();
            let ready = visual.update(|_, cx| {
                let v = viewer.read(cx);
                v.line_count() > 0 && v.filter_result.as_ref().is_some_and(|(ok, _)| !ok)
            });
            if ready {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        visual.update(|_, cx| {
            let v = viewer.read(cx);
            assert!(v.filter_result.as_ref().is_some_and(|(ok, _)| !ok));
            assert!(
                v.line_count() > 0,
                "editor must not stay blank after invalid JSONPath"
            );
            assert!(v.displayed_text(cx).contains("\"pad\""));
        });
        rt.shutdown_blocking();
    }
}
