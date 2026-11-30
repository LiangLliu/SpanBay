//! Sole `gpui-kit` component isolation boundary and unified SpanBay Design System.
//!
//! Feature views in `src/views/` import ONLY from `crate::ui::*` (enforced by
//! `cargo xtask check-arch`). Upgrading or replacing `gpui-component` touches only this module.

pub mod assets;
pub mod composer_triggers;
pub mod dag_canvas;
pub mod data;
pub mod dialog;
pub mod feedback;
pub mod i18n;
pub mod icons;
pub mod layout;
pub mod menus;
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
pub use gpui_kit::Anchor;
pub use gpui_kit::component::{
    Disableable, Root, Selectable, Sizable, Size, StyledExt, WindowExt,
    button::{ButtonRounded, ButtonVariants},
    chart::{AreaChart, BarChart, LineChart},
    checkbox::Checkbox,
    collapsible::Collapsible,
    dialog::{AlertDialog, Dialog, DialogButtonProps},
    diff::{Diff, DiffFile, DiffState},
    input::{
        Backspace, Copy, Cut, EditorState, Enter, Escape, IndentInline, InlineToken,
        InlineTokenContext, InlineTokenHoverEvent, InlineTokenSpan, InputContent, InputEvent,
        InputState, MoveDown, MoveUp, Paste, TextareaState,
    },
    popover::{Popover, PopoverState},
    progress::Progress,
    resizable::{ResizablePanelGroup, h_resizable, resizable_panel, v_resizable},
    scroll::ScrollableElement,
    sheet::Sheet,
    slider::{Slider, SliderEvent, SliderState, SliderValue},
    spinner::Spinner,
    tab::{Tab, TabBar},
    table::{Column, ColumnSort, TableDelegate, TableEvent, TableState},
};

pub use assets::{APP_ICON_PNG_BYTES, SpanBayAssets};
pub use composer_triggers::{
    ChipVisualKind, TRIGGER_LIST_MAX_HEIGHT_PX, TriggerRowProps, borderless_multiline_with_tokens,
    chip_tooltip_overlay, highlighted_label, inline_chip_element, measure_element_bounds,
    textarea_has_selection, textarea_is_composing, textarea_move_cursor_to_end,
    textarea_replace_utf8_range, textarea_set_cursor_utf8, trigger_category_crumb_bar,
    trigger_empty_state, trigger_folder_crumb_bar, trigger_group_header, trigger_loading_bar,
    trigger_no_dir_banner, trigger_popup_frame, trigger_popup_row, user_message_context_chip,
};
pub use dag_canvas::{
    DagEdgeDraw, ProcessGuideDraw, ProcessLaneDraw, dag_edge_canvas, process_stage_canvas,
};
pub use data::{choice_chip, data_row, kpi_card, kv_line, table_header};
pub use dialog::{
    modal_dialog, responsive_modal_bounds, responsive_sheet_width, viewport_modal,
    viewport_modal_bounds,
};
pub use feedback::{
    alert_banner, dismissible_banner, empty_inline, empty_state, empty_state_with_actions,
};
pub use i18n::{SpanBayLanguage, Tr, active_language, apply_language, tr};
pub use icons::{UiIcon, app_icon, icon, icon_sized, icon_xs, spanmark};
pub use layout::{
    doc_tab, master_pane, meta_pill, number_field, pane_footer, pane_header, section_header,
    setting_row, settings_section, settings_section_flush, settings_section_padded,
    settings_sub_well, subtab_strip, toolbar_strip,
};
pub use menus::{menu_divider, menu_item, menu_option, method_color, method_pill, popover_header};
pub use pagination::{
    CursorPaginationBar, DEFAULT_PAGE_SIZES, PaginationBar, cursor_pagination_bar, page_slice,
    pagination_bar,
};
pub use payload_viewer::{
    PayloadBlockOptions, PayloadViewer, format_payload_bytes, highlighter_for_format,
    payload_block, payload_format_picker,
};
pub use primitives::{
    GuardedEditor, Tone, app_title_bar, badge, btn_danger, btn_ghost, btn_icon, btn_primary,
    btn_secondary, card, code_editor, field_row, h_row, ime_escape_guarded, kbd_chip, list_row,
    markdown_view, method_badge, multiline_input, pane_box, secret_input, section_heading,
    status_dot, streaming_markdown_view, table_column, text_input, title_bar_options,
    toggle_switch, v_col, virtual_table,
};
pub use process_chrome::{
    lane_draw_spec, process_edge_label_pill, process_lane_header, process_segmented_waterfall_bar,
};
pub use status::{
    WaitKind, run_status_meta, status_badge, status_label, status_row, status_row_wait,
    status_visual, status_word_color, wait_kind,
};
pub use theme::{
    SpanBayPalette, apply_palette, apply_theme, is_compact, mono_font_family, mono_font_size,
    palette, resolve_is_dark, sync_window_scale, syntax_palette, theme_prefs, to_hsla,
};
pub use widgets::{
    StatusShape, borderless_multiline, checkbox, code_lines_preview, collapsible_box,
    diff_lines_preview, exit_code_badge, filter_chip, image_actual, image_fit, image_thumb,
    kv_chip, labeled_divider, metric_datum, pill_btn, popover, popover_full_trigger,
    popover_trigger_btn, progress_bar, round_icon_btn, search_input, select_pill,
    select_pill_with_dot, slider, spinner_xs, status_indicator, tab_bar_segmented,
    tab_bar_underline, tab_item, text_tooltip, titlebar_icon_btn, titlebar_pill_btn,
    top_accent_card, wrap_root,
};
