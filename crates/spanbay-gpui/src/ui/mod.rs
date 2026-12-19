//! Sole `gpui-kit` component isolation boundary and unified SpanBay Design System.
//!
//! Feature views in `src/views/` import ONLY from `crate::ui::*` (enforced by
//! `cargo xtask check-arch`). Upgrading or replacing `gpui-component` touches only this module.

pub mod assets;
pub mod code_editor;
pub mod composer_triggers;
pub mod dag_canvas;
pub mod data;
pub mod dialog;
pub mod feedback;
pub mod file_prompt;
pub mod i18n;
pub mod icons;
pub mod layout;
pub mod menus;
pub mod model_picker;
pub mod pagination;
pub mod payload_viewer;
pub mod primitives;
pub mod process_chrome;
pub mod status;
pub mod syntax_theme;
pub mod theme;
pub mod widgets;

// Controlled re-exports of stateful headless/controller types from `gpui-component` so views
// never reference `gpui_kit::component` directly.
#[cfg(any(test, feature = "test-support"))]
pub use gpui_kit::component::Root;
pub use gpui_kit::component::{
    Disableable, Selectable, Size, WindowExt,
    chart::BarChart,
    input::{
        Backspace, Copy, Cut, EditorState, Enter, Escape, IndentInline, InlineToken, InputContent,
        InputEvent, InputState, MoveDown, MoveUp, Paste, TabSize, TextareaState,
    },
    popover::{Popover, PopoverState},
    progress::Progress,
    resizable::{h_resizable, resizable_panel, v_resizable},
    scroll::{ScrollableElement, Scrollbar},
    slider::{Slider, SliderEvent, SliderState},
    tab::{Tab, TabBar},
};
pub use gpui_kit::{Anchor, UniformListScrollHandle, uniform_list};

pub use assets::{APP_ICON_PNG_BYTES, SpanBayAssets};
pub use code_editor::{
    CodeEditorConfig, CodeEditorSurface, CodeLanguage, CodeSurfaceHeader, available_mono_fonts,
    code_editor_config, new_code_editor_state, sample_for, system_mono_font, update_code_prefs,
};
pub use composer_triggers::{
    ChipVisualKind, TriggerRowProps, borderless_multiline_with_tokens, chip_tooltip_overlay,
    inline_chip_element, measure_element_bounds, textarea_has_selection, textarea_is_composing,
    textarea_move_cursor_to_end, textarea_replace_utf8_range, trigger_category_crumb_bar,
    trigger_empty_state, trigger_folder_crumb_bar, trigger_group_header, trigger_loading_bar,
    trigger_no_dir_banner, trigger_popup_frame, trigger_popup_row, user_message_context_chip,
};
pub use dag_canvas::{DagEdgeDraw, ProcessGuideDraw, ProcessLaneDraw, process_stage_canvas};
pub use data::{
    ProxyModeChoice, auth_summary_label, choice_chip, currency_symbol, data_row, format_bytes,
    format_cost_micro, format_duration_ms, format_micro_money, format_tokens, format_tokens_int,
    kpi_card, kv_line, table_header,
};
pub use dialog::{
    DialogFocus, danger_confirm_modal, mcp_modal_dialog, modal_dialog, modal_dialog_tracked,
    modal_dialog_with_subtitle_tracked, responsive_modal_bounds, responsive_sheet_width,
    toned_modal_dialog, viewport_modal,
};
pub use feedback::{
    ToastQueue, alert_banner, copy_text, copy_with_feedback, dismissible_banner, empty_inline,
    empty_state, empty_state_with_actions, no_workspace_state, push_toast, take_toasts,
};
pub use file_prompt::{
    prompt_pick_file, prompt_pick_file_in, prompt_pick_folder, prompt_save_file,
    prompt_save_file_in,
};
pub use i18n::{active_language, apply_language, tr};
pub use icons::{UiIcon, app_icon, icon, icon_px, icon_xs};
pub use layout::{
    doc_tab, master_pane, meta_pill, number_field, number_field_disabled, pane_footer, pane_header,
    section_header, setting_row, setting_row_with_error, settings_section, settings_section_flush,
    settings_section_padded, settings_sub_well, stacked_field, subtab_strip, toolbar_strip,
};
pub use menus::{
    menu_divider, menu_group_label, menu_item, menu_item_disabled, menu_option, method_pill,
    pop_opt, popover_header,
};
pub use model_picker::{
    ModelPickerChoice, ModelPickerConfig, ModelPickerItem, ModelPickerSpecial, ModelPickerState,
    model_picker_popover, model_picker_popover_with_footer,
};
pub use pagination::{
    CursorPaginationBar, DEFAULT_PAGE_SIZES, PaginationBar, cursor_pagination_bar, page_slice,
    pagination_bar,
};
pub use payload_viewer::{
    PayloadBlockOptions, PayloadViewer, highlighter_for_format, payload_block,
    payload_format_picker,
};
pub use primitives::{
    BtnSize, ButtonSizeExt, Tone, app_title_bar, badge, btn_danger, btn_danger_link, btn_ghost,
    btn_icon, btn_primary, btn_secondary, btn_warning, card, code_editor, editor_line_count,
    field_row, form_input, form_input_readonly, form_input_with_prefix, form_select_trigger, h_row,
    inline_tag, inline_tag_mono, kbd_chip, kbd_chip_accent, list_nav_item, list_row, markdown_view,
    mcp_back_btn, mcp_disclosure_btn, method_badge, method_badge_raw, multiline_input,
    secret_input, section_heading, streaming_markdown_view, sync_editors_tab_size, text_input,
    text_input_mono, title_bar_options, toggle_switch, toggle_switch_md, v_col,
};
pub use process_chrome::{
    lane_draw_spec, process_edge_label_pill, process_lane_header, process_segmented_waterfall_bar,
    process_zoom_stepper,
};
use spanbay_desktop::state::{contains_ascii_case_insensitive, contains_case_insensitive};
pub use status::{
    WaitKind, status_badge, status_label, status_row, status_row_wait, status_visual,
    status_word_color, wait_kind,
};
#[cfg(any(test, feature = "test-support"))]
pub use theme::apply_palette;
pub use theme::{
    apply_theme, cached_base_palette, cached_preset_swatch_color, cached_syntax_preview,
    is_compact, mono_font_family, mono_font_size, palette, resolve_is_dark, sync_window_scale,
    syntax_palette, theme_prefs, to_hsla,
};
pub use widgets::{
    StatusShape, checkbox, code_lines_preview, collapsible_box, diff_lines_preview,
    disclosure_row_btn, exit_code_badge, filter_chip, image_actual, image_fit, image_thumb,
    kv_chip, labeled_divider, pill_btn, pill_search_input, popover, popover_full_trigger,
    popover_trigger_btn, progress_bar, round_icon_btn, search_input, search_input_with_kbd,
    segmented_toggle, select_dropdown, select_dropdown_lazy, select_dropdown_with_dot, select_pill,
    select_pill_with_dot, slider, spinner_xs, status_indicator, tab_bar_segmented,
    tab_bar_underline, tab_item, text_tooltip, titlebar_icon_btn, titlebar_pill_btn,
    top_accent_card, wrap_root,
};

/// Per-`App` prepainted bounds table populated by [`track_test_bounds`] under `test-support`.
///
/// Unlike GPUI's `debug_selector` / `VisualTestContext::debug_bounds` (which compiles to a no-op
/// when `debug_assertions` is off), this works identically in `--release` test builds.
#[cfg(feature = "test-support")]
#[derive(Default)]
pub struct TestBoundsRegistry(
    std::collections::HashMap<(gpui_kit::WindowId, String), gpui_kit::Bounds<gpui_kit::Pixels>>,
);

#[cfg(feature = "test-support")]
impl gpui_kit::Global for TestBoundsRegistry {}

#[cfg(feature = "test-support")]
impl TestBoundsRegistry {
    #[must_use]
    pub fn get(
        &self,
        window: gpui_kit::WindowId,
        key: &str,
    ) -> Option<gpui_kit::Bounds<gpui_kit::Pixels>> {
        self.0.get(&(window, key.to_owned())).copied()
    }

    /// Drops recorded bounds for `window` before a full repaint so removed elements are not kept
    /// stale across frames while other open windows keep theirs.
    pub fn clear_window(&mut self, window: gpui_kit::WindowId) {
        self.0.retain(|(wid, _), _| *wid != window);
    }
}

/// Records `element`'s prepainted window bounds under `key` when `test-support` is enabled;
/// zero-cost pass-through in production builds (never evaluates `key`).
pub fn track_test_bounds<T: gpui_kit::ParentElement>(
    element: T,
    key: impl FnOnce() -> String,
) -> T {
    #[cfg(feature = "test-support")]
    {
        use gpui_kit::component::ElementExt as _;
        let key = key();
        element.on_prepaint(move |bounds, window, cx| {
            let wid = window.window_handle().window_id();
            cx.default_global::<TestBoundsRegistry>()
                .0
                .insert((wid, key), bounds);
        })
    }

    #[cfg(not(feature = "test-support"))]
    {
        let _ = key;
        element
    }
}
