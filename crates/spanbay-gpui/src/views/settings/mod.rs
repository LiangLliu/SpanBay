//! Settings module (`NavModule::Settings`) hosting pages across their categories with
//! bilingual keyword search, live `SettingsEvent` sync, instant OKLCH palette preview,
//! full validation & undoable reset, and direct `spanbay-core` services.

pub mod about;
pub mod actions_core;
pub mod actions_data;
mod actions_network;
pub mod actions_sync;
pub mod agent;
pub mod appearance;
pub mod catalog;
mod dispatch;
pub mod editor;
mod input_subs;
pub mod modals;
mod nav;
pub mod page_advanced;
pub mod page_data;
mod page_data_retention;
pub mod page_general;
pub mod page_mock;
pub mod page_network;
pub mod page_requests;
pub mod page_routing;
pub mod page_shortcuts;
pub mod state_inputs;

use gpui_kit::{
    AppContext as _, Context, Entity, FocusHandle, IntoElement, ParentElement as _, Render,
    Styled as _, Subscription, Task, Window, div, px,
};
use spanbay_desktop::core::agent::mcp::AgentMcpServerView;
use spanbay_desktop::core::app::{
    CaBundleInfoDto, ProxyTestDto, StorageUsageDto, SyncFolderInfoDto, agent_mcp_server_list,
    settings_get, settings_registry_get, settings_subscribe,
};
use spanbay_desktop::core::model::settings::registry::SettingsRegistryDto;
use spanbay_desktop::core::model::settings::{
    Settings, SettingsEvent, SettingsSection as CoreSection,
};
use spanbay_desktop::core::sync::SyncStatus;
use spanbay_desktop::state::{SettingsGroup, SettingsSection};
use spanbay_desktop::theme::{
    AccentChoice, PaletteId, ResolvedPalette, SyntaxThemeId, ThemePreferences, format_hex_rgb,
    parse_hex_rgb, resolve_palette_with_accent,
};
use std::cell::{Cell, RefCell};
use std::sync::Arc;

use crate::bridge::{TaskBag, runtime, spawn_blocking_into, subscribe_stream_resilient};
use crate::ui::{
    CodeLanguage, EditorState, InputEvent, InputState, SliderEvent, Tone, UiIcon, btn_secondary,
    dismissible_banner, h_row, icon_xs, new_code_editor_state, palette, sample_for, to_hsla, v_col,
};

use state_inputs::{ProxyModeChoice, RoutingUiState, SettingsInputs, SettingsModal};

pub struct SettingsView {
    pub active: SettingsSection,
    pub settings: Settings,
    pub theme_prefs: ThemePreferences,
    pub editor_preview: Entity<EditorState>,
    pub editor_preview_lang: CodeLanguage,
    pub editor_preview_readonly: bool,
    pub editor_preview_user_edited: bool,
    pub(super) editor_preview_last_indent: String,
    pub mcp_servers: Vec<AgentMcpServerView>,
    pub flash: Option<(Tone, String)>,
    pub last_save_error: bool,
    pub can_undo_reset_all: bool,
    pub inputs: SettingsInputs,
    pub modal: Option<SettingsModal>,
    pub proxy_mode: ProxyModeChoice,
    pub proxy_testing: bool,
    pub(super) proxy_test_gen: u64,
    pub proxy_test_result: Option<ProxyTestDto>,
    pub ca_testing: bool,
    pub(super) ca_test_gen: u64,
    pub ca_test_result: Option<CaBundleInfoDto>,
    pub shortcut_recorder: Option<page_shortcuts::ShortcutRecorderState>,
    pub recorder_focus: FocusHandle,
    pub storage_usage: Option<StorageUsageDto>,
    pub data_dir_path: Option<String>,
    pub storage_loading: bool,
    pub data_busy: bool,
    pub chat_retention_preview: Option<u64>,
    pub usage_retention_preview: Option<(u64, u64)>,
    pub sync_status: Option<SyncStatus>,
    pub sync_folder_info: Option<SyncFolderInfoDto>,
    pub sync_busy: bool,
    pub routing_ui: RoutingUiState,
    pub registry: SettingsRegistryDto,
    pub(crate) pending_sync_inputs: bool,
    pub(crate) pending_catalog_target: Option<(catalog::CatalogTab, Option<String>)>,
    pub(crate) about_view: Option<Entity<about::AboutSettingsView>>,
    pub(crate) agent_view: Option<Entity<agent::AgentSettingsView>>,
    pub(crate) catalog_view: Option<Entity<catalog::CatalogSettingsView>>,
    pub(super) search_input: Entity<InputState>,
    last_accent_hex_sync: Option<(PaletteId, AccentChoice, bool)>,
    #[expect(
        clippy::type_complexity,
        reason = "caches light/dark resolved palette pair keyed by (PaletteId, AccentChoice)"
    )]
    mode_preview_cache: RefCell<
        Option<(
            (PaletteId, AccentChoice),
            (Arc<ResolvedPalette>, Arc<ResolvedPalette>),
        )>,
    >,
    last_agent_chrome_state: Option<(bool, bool, usize, Option<String>)>,
    pending_theme_prefs: Cell<Option<ThemePreferences>>,
    pub(super) pending_back: Cell<bool>,
    pub(super) pending_sync_imported: Cell<bool>,
    _subscriptions: Vec<Subscription>,
    _settings_stream_task: Task<()>,
    pub(super) aux_reload_task: Option<Task<()>>,
    pub(super) data_refresh_task: Option<Task<()>>,
    pub(super) usage_preview_task: Option<Task<()>>,
    pub(super) chat_preview_task: Option<Task<()>>,
    pub(super) pending_tasks: TaskBag,
}

impl SettingsView {
    /// Refreshes the mounted Agent / MCP settings view after a global context or profile change.
    pub fn refresh_agent_mcp(&mut self, cx: &mut Context<Self>) {
        if let Some(av) = &self.agent_view {
            av.update(cx, |a, cx| {
                a.reload_all(cx);
                a.mcp_view.update(cx, |m, cx| m.reload(cx));
            });
        }
    }

    pub fn new(
        initial_section: SettingsSection,
        theme_prefs: ThemePreferences,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let rt = runtime(cx);
        let settings = settings_get(rt.state());
        let registry = settings_registry_get();
        let search_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(crate::ui::tr(cx).settings().nav_search_placeholder())
        });
        let inputs = SettingsInputs::new(&settings, window, cx);
        let initial_dark = palette(cx).is_dark;
        let cur_accent_hex = {
            let resolved =
                resolve_palette_with_accent(theme_prefs.palette, theme_prefs.accent, initial_dark);
            format_hex_rgb(resolved.accent)
        };
        inputs
            .accent_hex
            .update(cx, |i, cx| i.set_value(cur_accent_hex, window, cx));
        let proxy_mode = ProxyModeChoice::from_proxy_url(&settings.network.proxy_url);

        let initial_indent = settings.editor.indent_unit();
        let editor_preview = new_code_editor_state(CodeLanguage::Json, window, cx);
        let initial_sample = sample_for(CodeLanguage::Json, &initial_indent);
        editor_preview.update(cx, |ed, cx| ed.set_value(initial_sample, window, cx));
        let preview_sub = cx.subscribe(&editor_preview, |this, _, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change) {
                this.editor_preview_user_edited = true;
                cx.notify();
            }
        });

        let search_sub = cx.subscribe(&search_input, |_, _, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change) {
                cx.notify();
            }
        });
        let accent_hex_sub = cx.subscribe(&inputs.accent_hex, |this, _, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::PressEnter { .. }) {
                this.apply_custom_accent_hex(cx);
            }
        });
        let sc_filter_sub = cx.subscribe(&inputs.shortcut_filter, |_, _, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change) {
                cx.notify();
            }
        });
        let ui_slider_sub =
            cx.subscribe(&inputs.ui_font_slider, |this, _, ev: &SliderEvent, cx| {
                let val = match ev {
                    SliderEvent::Release(v) | SliderEvent::Change(v) => v.end().round() as u8,
                };
                if matches!(ev, SliderEvent::Change(_)) {
                    cx.notify();
                } else if val != this.settings.appearance.ui_font_size {
                    this.patch_section(
                        CoreSection::Appearance,
                        serde_json::json!({ "ui_font_size": val }),
                        cx,
                    );
                }
            });
        let mono_slider_sub =
            cx.subscribe(&inputs.mono_font_slider, |this, _, ev: &SliderEvent, cx| {
                let val = match ev {
                    SliderEvent::Release(v) | SliderEvent::Change(v) => v.end().round() as u8,
                };
                if matches!(ev, SliderEvent::Change(_)) {
                    cx.notify();
                } else if val != this.settings.appearance.mono_font_size {
                    this.patch_section(
                        CoreSection::Appearance,
                        serde_json::json!({ "mono_font_size": val }),
                        cx,
                    );
                }
            });

        let line_height_slider_sub = cx.subscribe(
            &inputs.line_height_slider,
            |this, _, ev: &SliderEvent, cx| {
                let val = match ev {
                    SliderEvent::Release(v) | SliderEvent::Change(v) => {
                        (v.end().round() as u8).clamp(120, 200)
                    }
                };
                if matches!(ev, SliderEvent::Change(_)) {
                    cx.notify();
                } else if val != this.settings.editor.line_height_percent {
                    this.patch_section(
                        CoreSection::Editor,
                        serde_json::json!({ "line_height_percent": val }),
                        cx,
                    );
                }
            },
        );

        let tab_slider_sub =
            cx.subscribe(&inputs.tab_size_slider, |this, _, ev: &SliderEvent, cx| {
                let val = match ev {
                    SliderEvent::Release(v) | SliderEvent::Change(v) => {
                        (v.end().round() as u8).clamp(1, 8)
                    }
                };
                if matches!(ev, SliderEvent::Change(_)) {
                    cx.notify();
                } else if val != this.settings.editor.tab_size {
                    this.patch_section(
                        CoreSection::Editor,
                        serde_json::json!({ "tab_size": val }),
                        cx,
                    );
                }
            });

        // Subscribe to core SettingsEvent stream so edits from Agent, Catalog, Command Palette,
        // or Sync Import keep every page and input synchronized.
        let resync = |this: &mut Self, cx: &mut Context<Self>| {
            let latest = settings_get(runtime(cx).state());
            if latest != this.settings {
                this.apply_updated_settings(latest, cx);
                cx.notify();
            }
        };
        let settings_task = subscribe_stream_resilient(
            cx,
            "settings page",
            8,
            settings_subscribe,
            move |this, _: Vec<SettingsEvent>, cx| resync(this, cx),
            resync,
        );

        let mut subscriptions = vec![
            preview_sub,
            search_sub,
            accent_hex_sub,
            sc_filter_sub,
            ui_slider_sub,
            mono_slider_sub,
            line_height_slider_sub,
            tab_slider_sub,
        ];
        subscriptions.extend(input_subs::subscribe_core_inputs(&inputs, window, cx));

        let mut view = Self {
            active: initial_section,
            settings,
            theme_prefs,
            editor_preview,
            editor_preview_lang: CodeLanguage::Json,
            editor_preview_readonly: false,
            editor_preview_user_edited: false,
            editor_preview_last_indent: initial_indent,
            mcp_servers: Vec::new(),
            flash: None,
            last_save_error: false,
            can_undo_reset_all: false,
            inputs,
            modal: None,
            proxy_mode,
            proxy_testing: false,
            proxy_test_gen: 0,
            proxy_test_result: None,
            ca_testing: false,
            ca_test_gen: 0,
            ca_test_result: None,
            shortcut_recorder: None,
            recorder_focus: cx.focus_handle(),
            storage_usage: None,
            data_dir_path: None,
            storage_loading: false,
            data_busy: false,
            chat_retention_preview: None,
            usage_retention_preview: None,
            sync_status: None,
            sync_folder_info: None,
            sync_busy: false,
            routing_ui: RoutingUiState::default(),
            registry,
            pending_sync_inputs: false,
            pending_catalog_target: None,
            about_view: None,
            agent_view: None,
            catalog_view: None,
            search_input,
            last_accent_hex_sync: Some((theme_prefs.palette, theme_prefs.accent, initial_dark)),
            mode_preview_cache: RefCell::new(None),
            last_agent_chrome_state: None,
            pending_theme_prefs: Cell::new(None),
            pending_back: Cell::new(false),
            pending_sync_imported: Cell::new(false),
            _subscriptions: subscriptions,
            _settings_stream_task: settings_task,
            aux_reload_task: None,
            data_refresh_task: None,
            usage_preview_task: None,
            chat_preview_task: None,
            pending_tasks: TaskBag::default(),
        };
        view.reload_aux(cx);
        view.refresh_data_and_sync(cx);
        view
    }

    pub fn reload_aux(&mut self, cx: &mut Context<Self>) {
        self.aux_reload_task = Some(spawn_blocking_into(
            cx,
            |state| agent_mcp_server_list(state).unwrap_or_default(),
            |this, mcp, cx| {
                this.aux_reload_task = None;
                let latest = settings_get(runtime(cx).state());
                if latest != this.settings {
                    this.apply_updated_settings(latest, cx);
                }
                this.mcp_servers = mcp;
                cx.notify();
            },
        ));
    }
    pub fn set_section(&mut self, section: SettingsSection, cx: &mut Context<Self>) {
        let reselected_catalog =
            self.active == SettingsSection::Catalog && section == SettingsSection::Catalog;
        self.active = section;
        self.shortcut_recorder = None;
        self.routing_ui.field_errors.clear();
        self.revert_invalid_fields(cx);
        if section == SettingsSection::About
            && let Some(about) = &self.about_view
        {
            about.update(cx, |v, cx| v.refresh(cx));
        }
        if section == SettingsSection::Catalog
            && let Some(cat) = &self.catalog_view
        {
            cat.update(cx, |v, cx| {
                if reselected_catalog && v.is_sub_route() {
                    v.back_to_list(cx);
                } else {
                    v.reload_all(cx);
                }
            });
        }
        if section.group() == SettingsGroup::Agent
            && let Some(ag) = &self.agent_view
        {
            ag.update(cx, |v, cx| v.set_section(section, cx));
        }
        if section == SettingsSection::Data {
            self.refresh_data_and_sync(cx);
        }
        cx.notify();
    }

    pub fn has_pending_shell_signal(&self) -> bool {
        self.pending_theme_prefs.get().is_some()
            || self.pending_back.get()
            || self.pending_sync_imported.get()
    }

    pub fn open_catalog_target(
        &mut self,
        tab: catalog::CatalogTab,
        query: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.active = SettingsSection::Catalog;
        self.shortcut_recorder = None;
        self.routing_ui.field_errors.clear();
        self.revert_invalid_fields(cx);
        if let Some(cat) = &self.catalog_view {
            self.pending_catalog_target = None;
            cat.update(cx, |v, cx| v.apply_target(tab, query, window, cx));
        } else {
            self.pending_catalog_target = Some((tab, query));
        }
        cx.notify();
    }

    pub fn dismiss_modal_if_open(&mut self, cx: &mut Context<Self>) -> bool {
        if self.shortcut_recorder.take().is_some() {
            cx.notify();
            return true;
        }
        if self.modal.take().is_some() {
            cx.notify();
            return true;
        }
        if let Some(agent) = self.agent_view.clone()
            && agent.update(cx, |v, cx| v.dismiss_mcp_modal_if_open(cx))
        {
            return true;
        }
        if self.active == SettingsSection::Catalog
            && let Some(cat) = self.catalog_view.clone()
            && cat.update(cx, |v, cx| v.dismiss_modal_or_route(cx))
        {
            return true;
        }
        false
    }

    pub fn choose_palette(&mut self, pid: PaletteId, window: &mut Window, cx: &mut Context<Self>) {
        self.theme_prefs.palette = pid;
        self.sync_accent_hex_input(window, cx);
        self.pending_theme_prefs.set(Some(self.theme_prefs));
        cx.notify();
    }

    pub fn choose_accent(
        &mut self,
        accent: AccentChoice,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.theme_prefs.accent = accent;
        self.sync_accent_hex_input(window, cx);
        self.pending_theme_prefs.set(Some(self.theme_prefs));
        cx.notify();
    }

    pub fn apply_custom_accent_hex(&mut self, cx: &mut Context<Self>) {
        let raw = self.inputs.accent_hex.read(cx).value().to_string();
        if let Some(rgb) = parse_hex_rgb(&raw) {
            self.theme_prefs.accent = AccentChoice::Custom(rgb);
            self.pending_theme_prefs.set(Some(self.theme_prefs));
            cx.notify();
        } else {
            self.set_flash(
                Tone::Warning,
                crate::ui::tr(cx).settings().appearance_accent_invalid_hex(),
                cx,
            );
        }
    }

    pub fn choose_syntax_theme(&mut self, st: SyntaxThemeId, cx: &mut Context<Self>) {
        self.theme_prefs.syntax_theme = st;
        self.pending_theme_prefs.set(Some(self.theme_prefs));
        cx.notify();
    }

    /// Resets only Band 1 (Appearance Mode, Surface Palette, and Theme Accent), leaving Code
    /// Syntax Theme, Typography, and Workspace Layout untouched.
    pub fn reset_theme_band(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.theme_prefs.palette = PaletteId::Ming;
        self.theme_prefs.accent = AccentChoice::FollowPalette;
        self.sync_accent_hex_input(window, cx);
        self.pending_theme_prefs.set(Some(self.theme_prefs));
        self.reset_keys(CoreSection::Appearance, Some(vec!["theme".to_owned()]), cx);
    }

    pub(super) fn sync_accent_hex_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let is_dark = palette(cx).is_dark;
        let resolved =
            resolve_palette_with_accent(self.theme_prefs.palette, self.theme_prefs.accent, is_dark);
        let hex = format_hex_rgb(resolved.accent);
        self.last_accent_hex_sync =
            Some((self.theme_prefs.palette, self.theme_prefs.accent, is_dark));
        self.inputs
            .accent_hex
            .update(cx, |i, cx| i.set_value(hex, window, cx));
    }
}

impl Render for SettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.pending_sync_inputs {
            self.pending_sync_inputs = false;
            let snapshot = self.settings.clone();
            self.inputs.sync_from_settings(&snapshot, window, cx);
        }

        let p = palette(cx);
        let accent_key = (self.theme_prefs.palette, self.theme_prefs.accent, p.is_dark);
        if self.last_accent_hex_sync != Some(accent_key) {
            self.sync_accent_hex_input(window, cx);
        }
        let lang = crate::ui::active_language(cx);
        let left = nav::render_settings_sidebar(self, cx);
        let page_lbl = self.active.label(lang);
        let page_sub = dispatch::page_subtitle(self.active, lang);
        let page_body = dispatch::render_page_body(self, window, cx);
        let header_bar = nav::render_settings_header(self, lang, cx);
        let flash_banner = self.flash.clone().map(|(tone, msg)| {
            h_row()
                .w_full()
                .gap(px(8.0))
                .pb(px(12.0))
                .child(div().flex_1().min_w_0().child(dismissible_banner(
                    "settings-flash-close",
                    tone,
                    msg,
                    cx.listener(|this, _, _, cx| {
                        this.flash = None;
                        this.last_save_error = false;
                        cx.notify();
                    }),
                    cx,
                )))
                .children(self.can_undo_reset_all.then(|| {
                    btn_secondary("settings-flash-undo", crate::ui::tr(cx).common().undo())
                        .icon(icon_xs(UiIcon::RotateCcw))
                        .on_click(cx.listener(|this, _, _, cx| this.undo_last_reset(cx)))
                }))
        });

        let catalog_in_sub_route = self.active == SettingsSection::Catalog
            && self
                .catalog_view
                .as_ref()
                .is_some_and(|c| c.read(cx).is_sub_route());
        let page_hero = (!matches!(self.active, SettingsSection::About | SettingsSection::Mcp)
            && !catalog_in_sub_route)
            .then(|| {
                v_col()
                    .w_full()
                    .gap(px(3.0))
                    .px(px(2.0))
                    .pb(px(16.0))
                    .child(
                        div()
                            .text_size(px(18.0))
                            .font_weight(gpui_kit::FontWeight::BOLD)
                            .text_color(to_hsla(p.ink))
                            .child(page_lbl),
                    )
                    .child(
                        div()
                            .text_size(px(12.5))
                            .text_color(to_hsla(p.muted))
                            .child(page_sub),
                    )
            });

        let right = dispatch::render_right_pane(
            self,
            header_bar,
            flash_banner,
            page_hero,
            page_body,
            window,
            cx,
        );

        h_row()
            .size_full()
            .items_start()
            .child(left)
            .child(right)
            .children(modals::render_settings_modal(self, window, cx))
    }
}
