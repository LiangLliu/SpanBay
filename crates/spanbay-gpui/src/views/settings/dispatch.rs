//! Active settings section page dispatcher for [`SettingsView`].

use gpui_kit::{
    AnyElement, AppContext as _, Context, IntoElement as _, ParentElement as _, Styled as _,
    Window, div, px,
};
use spanbay_desktop::core::model::settings::Language;
use spanbay_desktop::state::SettingsSection;

use crate::ui::{ScrollableElement as _, palette, to_hsla, v_col};

use super::{
    SettingsView, about, agent, appearance, catalog, editor, page_advanced, page_data,
    page_general, page_mock, page_network, page_requests, page_routing, page_shortcuts,
};

pub(super) fn page_subtitle(section: SettingsSection, lang: Language) -> &'static str {
    match section {
        SettingsSection::General => crate::ui::Tr(lang)
            .settings()
            .dispatch_manage_interface_language_startup_session(),
        SettingsSection::Appearance => crate::ui::Tr(lang)
            .settings()
            .dispatch_configure_light_dark_mode_8(),
        SettingsSection::Editor => crate::ui::Tr(lang)
            .settings()
            .dispatch_configure_global_code_editor(),
        SettingsSection::Shortcuts => crate::ui::Tr(lang)
            .settings()
            .dispatch_search_and_rebind_desktop_keyboard(),
        SettingsSection::Requests => crate::ui::Tr(lang)
            .settings()
            .dispatch_set_default_http_transport_limits(),
        SettingsSection::Network => crate::ui::Tr(lang)
            .settings()
            .dispatch_configure_global_outbound_proxy_bypass(),
        SettingsSection::Mock => crate::ui::Tr(lang)
            .settings()
            .dispatch_configure_default_port_allocation_latency(),
        SettingsSection::Data => crate::ui::Tr(lang)
            .settings()
            .dispatch_inspect_local_sqlite_storage_clear(),
        SettingsSection::Agent => crate::ui::Tr(lang)
            .settings()
            .dispatch_set_default_chat_model_reasoning(),
        SettingsSection::Personalization => crate::ui::Tr(lang)
            .settings()
            .dispatch_provide_global_personal_preferences_append(),
        SettingsSection::Memory => crate::ui::Tr(lang)
            .settings()
            .dispatch_manage_folders_trusted_to_load(),
        SettingsSection::Subagents => crate::ui::Tr(lang)
            .settings()
            .dispatch_configure_sub_agent_concurrency_limits(),
        SettingsSection::Tools => crate::ui::Tr(lang)
            .settings()
            .dispatch_adjust_default_approval_policies_for(),
        SettingsSection::Permissions => crate::ui::Tr(lang)
            .settings()
            .dispatch_review_the_6_layer_permission(),
        SettingsSection::Mcp => crate::ui::Tr(lang)
            .settings()
            .dispatch_configure_external_mcp_tool_servers(),
        SettingsSection::Skills => crate::ui::Tr(lang)
            .settings()
            .dispatch_scan_import_and_toggle_local(),
        SettingsSection::Routing => crate::ui::Tr(lang)
            .settings()
            .dispatch_configure_shared_retry_counts_retry(),
        SettingsSection::Catalog => crate::ui::Tr(lang)
            .settings()
            .dispatch_sync_model_specs_and_pricing(),
        SettingsSection::Advanced => crate::ui::Tr(lang)
            .settings()
            .dispatch_tune_script_sandbox_budgets_console(),
        SettingsSection::About => crate::ui::Tr(lang)
            .settings()
            .dispatch_view_application_version_runtime_environme(),
    }
}

pub(super) fn render_page_body(
    view: &mut SettingsView,
    window: &mut Window,
    cx: &mut Context<SettingsView>,
) -> AnyElement {
    match view.active {
        SettingsSection::About => view
            .about_view
            .get_or_insert_with(|| cx.new(about::AboutSettingsView::new))
            .clone()
            .into_any_element(),
        SettingsSection::Agent
        | SettingsSection::Personalization
        | SettingsSection::Memory
        | SettingsSection::Subagents
        | SettingsSection::Tools
        | SettingsSection::Permissions
        | SettingsSection::Mcp
        | SettingsSection::Skills => {
            let sec = view.active;
            let ent = if let Some(existing) = &view.agent_view {
                existing.clone()
            } else {
                let created = cx.new(|cx| agent::AgentSettingsView::new(sec, window, cx));
                let sub = cx.observe(&created, |this, ent, cx| {
                    let av = ent.read(cx);
                    let next_state = (
                        av.has_error(cx),
                        av.has_unsaved(),
                        av.mcp_attention_count(),
                        av.mcp_sub_breadcrumb(cx),
                    );
                    if this.last_agent_chrome_state.as_ref() != Some(&next_state) {
                        this.last_agent_chrome_state = Some(next_state);
                        cx.notify();
                    }
                });
                view._subscriptions.push(sub);
                view.agent_view = Some(created.clone());
                created
            };
            if ent.read(cx).active != sec {
                ent.update(cx, |v, cx| v.set_section(sec, cx));
            }
            ent.into_any_element()
        }
        SettingsSection::Catalog => {
            let pending = view.pending_catalog_target.take();
            if let Some(existing) = &view.catalog_view {
                let ent = existing.clone();
                if let Some((tab, query)) = pending {
                    ent.update(cx, |v, cx| v.apply_target(tab, query, window, cx));
                }
                ent.into_any_element()
            } else {
                let created =
                    cx.new(|cx| catalog::CatalogSettingsView::new_with_target(pending, window, cx));
                let sub = cx.observe(&created, |_, _, cx| cx.notify());
                view._subscriptions.push(sub);
                view.catalog_view = Some(created.clone());
                created.into_any_element()
            }
        }
        SettingsSection::General => page_general::render_general(view, cx).into_any_element(),
        SettingsSection::Appearance => appearance::render_appearance(view, cx).into_any_element(),
        SettingsSection::Editor => editor::render_editor_bands(view, cx).into_any_element(),
        SettingsSection::Shortcuts => page_shortcuts::render_shortcuts(view, cx).into_any_element(),
        SettingsSection::Requests => page_requests::render_requests(view, cx).into_any_element(),
        SettingsSection::Network => page_network::render_network(view, cx).into_any_element(),
        SettingsSection::Mock => page_mock::render_mock(view, cx).into_any_element(),
        SettingsSection::Data => page_data::render_data(view, cx).into_any_element(),
        SettingsSection::Routing => page_routing::render_routing(view, cx).into_any_element(),
        SettingsSection::Advanced => page_advanced::render_advanced(view, cx).into_any_element(),
    }
}

/// Composes the right pane for the active settings page, pinning the unified live code preview
/// above the scrollable bands on `Settings › Code & Editor`.
pub(super) fn render_right_pane(
    view: &mut SettingsView,
    header_bar: gpui_kit::Div,
    flash_banner: Option<gpui_kit::Div>,
    page_hero: Option<gpui_kit::Div>,
    page_body: AnyElement,
    window: &mut Window,
    cx: &mut Context<SettingsView>,
) -> gpui_kit::Div {
    let p = palette(cx);
    if view.active == SettingsSection::Editor {
        let preview_dock = editor::render_preview_dock(view, window, cx);
        v_col()
            .flex_1()
            .h_full()
            .min_w_0()
            .bg(to_hsla(p.pane))
            .child(header_bar)
            .child(
                v_col()
                    .w_full()
                    .flex_shrink_0()
                    .px(px(24.0))
                    .pt(px(16.0))
                    .pb(px(12.0))
                    .border_b_1()
                    .border_color(to_hsla(p.line.composite_over(p.pane)))
                    .children(flash_banner)
                    .children(page_hero)
                    .child(preview_dock),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .px(px(24.0))
                    .pt(px(16.0))
                    .pb(px(36.0))
                    .overflow_y_scrollbar()
                    .child(div().w_full().child(page_body)),
            )
    } else {
        v_col()
            .flex_1()
            .h_full()
            .min_w_0()
            .bg(to_hsla(p.pane))
            .child(header_bar)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .px(px(24.0))
                    .pt(px(18.0))
                    .pb(px(36.0))
                    .overflow_y_scrollbar()
                    .child(
                        v_col()
                            .w_full()
                            .children(flash_banner)
                            .children(page_hero)
                            .child(div().w_full().child(page_body)),
                    ),
            )
    }
}
