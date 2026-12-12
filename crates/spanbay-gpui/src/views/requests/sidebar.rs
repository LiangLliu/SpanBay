//! Resizable Requests sidebar: unified `master_pane` header, search, agent-touched filter,
//! undo banner, collections/unfiled/AI tree, polished empty states, and footer.

use std::collections::HashSet;
use std::rc::Rc;

use gpui_kit::{
    Context, InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, div, list, px,
};

use crate::ui::{
    Anchor, Popover, ScrollableElement as _, Tone, UiIcon, alert_banner, btn_ghost, btn_primary,
    btn_secondary, empty_inline, filter_chip, h_row, icon_xs, kbd_chip, master_pane, menu_divider,
    menu_group_label, menu_item_disabled, menu_option, palette, pane_footer, pane_header, popover,
    search_input, section_heading, to_hsla, v_col,
};

use super::RequestsView;
use super::model::{NewMenuEntry, OpenTab, RequestsHandoff};
use super::sidebar_nodes::{render_collection_row, render_folder_row, render_request_row};
use super::sidebar_tree::{SidebarRow, VisibleTree};

fn render_empty(cx: &mut Context<RequestsView>) -> gpui_kit::Div {
    empty_inline(
        crate::ui::tr(cx).requests().sidebar_no_collections_yet(),
        Some(SharedString::from(
            crate::ui::tr(cx)
                .requests()
                .sidebar_create_a_collection_or_import(),
        )),
        Some(
            h_row()
                .gap(px(6.0))
                .flex_wrap()
                .justify_center()
                .child(
                    btn_secondary(
                        "req-empty-new-col",
                        crate::ui::tr(cx).requests().sidebar_new_col(),
                    )
                    .icon(icon_xs(UiIcon::Folder))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.focus_handle.focus(window, cx);
                        this.open_create_collection_modal(window, cx);
                    })),
                )
                .child(
                    btn_secondary(
                        "req-empty-import",
                        crate::ui::tr(cx).requests().state_empty_tree_import(),
                    )
                    .icon(icon_xs(UiIcon::Upload))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.pending_handoff
                            .set(Some(RequestsHandoff::OpenImportExport {
                                export_collection_id: None,
                            }));
                        cx.notify();
                    })),
                )
                .into_any_element(),
        ),
        cx,
    )
}

fn render_no_matches(cx: &mut Context<RequestsView>) -> gpui_kit::Div {
    empty_inline(
        crate::ui::tr(cx).requests().sidebar_no_matching_requests(),
        None,
        Some(
            btn_secondary(
                "req-clear-filter",
                crate::ui::tr(cx).common().list_clear_filter(),
            )
            .on_click(cx.listener(|this, _, window, cx| {
                this.agent_touched_only = false;
                this.search_input
                    .update(cx, |i, cx| i.set_value("", window, cx));
                cx.notify();
            }))
            .into_any_element(),
        ),
        cx,
    )
}

pub fn render_sidebar(view: &RequestsView, cx: &mut Context<RequestsView>) -> impl IntoElement {
    let p = palette(cx);
    let search = view.search_input.read(cx);
    let raw_query = search.value();
    let query = raw_query.trim();
    let agent_touched_count = view.tree_index.agent_touched_count;
    let active_req_id = view.active_req().and_then(|t| t.saved_request_id.clone());
    let dirty_req_ids: HashSet<String> = view
        .tabs
        .iter()
        .filter_map(|t| match t {
            OpenTab::Request(r) if r.dirty => r.saved_request_id.clone(),
            _ => None,
        })
        .collect();
    let mut body = v_col().size_full();

    let rows = {
        let mut cache = view.sidebar_cache.borrow_mut();
        let undo_label = view.last_undo.as_ref().map(|(_, label)| label.as_str());
        let metrics = (crate::ui::active_language(cx), crate::ui::is_compact(cx));
        if cache.metrics != Some(metrics) {
            view.sidebar_list_state.remeasure_items(0..cache.rows.len());
            cache.metrics = Some(metrics);
        }
        if cache.query.as_deref() != Some(query)
            || cache.touched_only != view.agent_touched_only
            || cache.undo_label.as_deref() != undo_label
        {
            let tree = VisibleTree {
                folders: &view.folders,
                requests: &view.requests,
                index: &view.tree_index,
                collapsed: &view.collapsed_nodes,
                query,
                touched_only: view.agent_touched_only,
            };
            let (mut rows, visible_total) = tree.build(&view.collections);
            if undo_label.is_some() {
                rows.insert(0, SidebarRow::Undo);
            }
            if view.collections.is_empty() && view.requests.is_empty() {
                rows.push(SidebarRow::Empty);
            } else if visible_total == 0 && (!query.is_empty() || view.agent_touched_only) {
                rows.push(SidebarRow::NoMatches);
            }
            if cache.rows.as_ref() != rows.as_slice() {
                let prefix = cache
                    .rows
                    .iter()
                    .zip(&rows)
                    .take_while(|(a, b)| a == b)
                    .count();
                let suffix = cache.rows[prefix..]
                    .iter()
                    .rev()
                    .zip(rows[prefix..].iter().rev())
                    .take_while(|(a, b)| a == b)
                    .count();
                view.sidebar_list_state.splice(
                    prefix..cache.rows.len() - suffix,
                    rows.len() - prefix - suffix,
                );
            }
            if undo_label.is_some() {
                view.sidebar_list_state.remeasure_items(0..1);
            }
            cache.query = Some(query.to_owned());
            cache.touched_only = view.agent_touched_only;
            cache.undo_label = undo_label.map(str::to_owned);
            cache.rows = rows.into();
        }
        Rc::clone(&cache.rows)
    };
    let query_empty = query.is_empty();
    let tree = list(
        view.sidebar_list_state.clone(),
        cx.processor(move |this, index: usize, _, cx| {
            let Some(&row) = rows.get(index) else {
                return div().into_any_element();
            };
            let element = match row {
                SidebarRow::Undo => match &this.last_undo {
                    Some((_, label)) => div()
                        .mb(px(6.0))
                        .child(alert_banner(
                            Tone::Warning,
                            crate::ui::tr(cx).requests().sidebar_deleted(label.clone()),
                            Some(
                                btn_ghost("req-undo-del", crate::ui::tr(cx).common().undo())
                                    .on_click(
                                        cx.listener(|this, _, _, cx| this.undo_last_delete(cx)),
                                    )
                                    .into_any_element(),
                            ),
                            cx,
                        ))
                        .into_any_element(),
                    None => div().into_any_element(),
                },
                SidebarRow::Collection(i) => this.collections.get(i).map_or_else(
                    || div().into_any_element(),
                    |collection| {
                        render_collection_row(this, collection, query_empty, cx).into_any_element()
                    },
                ),
                SidebarRow::Folder(i, depth) => this.folders.get(i).map_or_else(
                    || div().into_any_element(),
                    |folder| {
                        render_folder_row(this, folder, depth, query_empty, cx).into_any_element()
                    },
                ),
                SidebarRow::Request(i, depth) => this.requests.get(i).map_or_else(
                    || div().into_any_element(),
                    |request| {
                        render_request_row(
                            request,
                            depth,
                            active_req_id.as_deref(),
                            &dirty_req_ids,
                            cx,
                        )
                        .into_any_element()
                    },
                ),
                SidebarRow::Section(ai) => div()
                    .px(px(8.0))
                    .pt(px(10.0))
                    .pb(px(3.0))
                    .child(section_heading(
                        if ai {
                            crate::ui::tr(cx).requests().sidebar_ai_requests()
                        } else {
                            crate::ui::tr(cx).requests().sidebar_unfiled()
                        },
                        cx,
                    ))
                    .into_any_element(),
                SidebarRow::Empty => render_empty(cx).into_any_element(),
                SidebarRow::NoMatches => render_no_matches(cx).into_any_element(),
            };
            div()
                .pb(if index + 1 < rows.len() {
                    px(2.0)
                } else {
                    px(0.0)
                })
                .child(element)
                .into_any_element()
        }),
    )
    .size_full()
    .p(px(8.0));
    body = body.child(
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(tree)
            .vertical_scrollbar(&view.sidebar_list_state),
    );

    let col_cnt = view.collections.len();
    let req_cnt = view.requests.len();
    let footer_stats = crate::ui::tr(cx)
        .requests()
        .sidebar_col_req(col_cnt, req_cnt);

    let mut filter_slot = v_col()
        .w_full()
        .gap(px(6.0))
        .child(search_input(&view.search_input, cx));
    if agent_touched_count > 0 {
        filter_slot = filter_slot.child(
            filter_chip(
                "req-agent-filter",
                crate::ui::tr(cx)
                    .requests()
                    .sidebar_agent_modified(agent_touched_count),
                Some(UiIcon::Sparkles),
                view.agent_touched_only,
                cx,
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.agent_touched_only = !this.agent_touched_only;
                cx.notify();
            })),
        );
    }

    let header = pane_header(
        crate::ui::tr(cx).requests().title(),
        Some(render_new_menu_popover(view, cx).into_any_element()),
        Some(filter_slot.into_any_element()),
        cx,
    );

    let footer = pane_footer(
        div()
            .text_size(px(11.0))
            .text_color(to_hsla(p.muted))
            .truncate()
            .child(SharedString::from(footer_stats)),
        Some(
            div()
                .id("req-sidebar-io")
                .cursor_pointer()
                .text_size(px(11.5))
                .font_weight(gpui_kit::FontWeight::MEDIUM)
                .text_color(to_hsla(p.accent_ink))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.pending_handoff
                        .set(Some(RequestsHandoff::OpenImportExport {
                            export_collection_id: None,
                        }));
                    cx.notify();
                }))
                .child(crate::ui::tr(cx).requests().sidebar_import_export())
                .into_any_element(),
        ),
        cx,
    );

    master_pane(header, body, Some(footer.into_any_element()), cx)
}

/// Anchored Postman-style `+ New` dropdown menu with grouped Request / Organize actions and
/// `↑`/`↓`/`Enter`/`Esc` keyboard navigation.
fn render_new_menu_popover(view: &RequestsView, cx: &mut Context<RequestsView>) -> Popover {
    let ent_open = cx.entity().clone();
    let ent_body = cx.entity().clone();
    let trigger = btn_primary(
        "req-sidebar-new",
        crate::ui::tr(cx).requests().sidebar_new(),
    )
    .icon(icon_xs(UiIcon::Plus))
    .dropdown_caret(true)
    .tooltip(crate::app::actions::label_with_shortcut(
        crate::ui::tr(cx).requests().sidebar_new(),
        "edit.new",
        cx,
    ));

    popover("req-sidebar-new-pop")
        .anchor(Anchor::TopLeft)
        .open(view.new_menu_open && view.active_modal.is_none())
        .track_focus(&view.new_menu_focus)
        .on_open_change(move |open, _, cx| {
            ent_open.update(cx, |this, cx| {
                this.new_menu_open = *open;
                if *open {
                    this.new_menu_idx = 0;
                }
                cx.notify();
            });
        })
        .trigger(trigger)
        .content(move |_, _, pop_cx| {
            let pop_h = pop_cx.entity().clone();
            let (selected_idx, has_collections, menu_focus) = {
                let v = ent_body.read(pop_cx);
                (
                    v.new_menu_idx,
                    !v.collections.is_empty(),
                    v.new_menu_focus.clone(),
                )
            };
            let r = crate::ui::tr(pop_cx).requests();
            let new_tab_kbd = crate::app::actions::live_shortcut_label("req.new_tab", pop_cx);

            let ent_key = ent_body.clone();
            let pop_key = pop_h.clone();

            let make_row = |id: &'static str,
                            entry: NewMenuEntry,
                            glyph: UiIcon,
                            label: &'static str,
                            trailing_kbd: Option<String>| {
                let idx = entry.index();
                let selected = selected_idx == idx;
                let ent_click = ent_body.clone();
                let ent_hover = ent_body.clone();
                let ph_click = pop_h.clone();
                let mut row = menu_option(id, selected, pop_cx, move |_, window, cx| {
                    ph_click.update(cx, |s, cx| s.dismiss(window, cx));
                    ent_click.update(cx, |this, cx| {
                        this.activate_new_menu_entry(entry, window, cx);
                    });
                })
                .on_hover(move |hovered, _, cx| {
                    if *hovered {
                        ent_hover.update(cx, |this, cx| {
                            if this.new_menu_idx != idx {
                                this.new_menu_idx = idx;
                                cx.notify();
                            }
                        });
                    }
                })
                .child(div().flex_shrink_0().child(icon_xs(glyph)))
                .child(div().flex_1().min_w_0().text_xs().truncate().child(label));
                if let Some(kbd) = trailing_kbd {
                    row = row.child(kbd_chip(kbd, pop_cx));
                }
                row
            };

            let mut m = div()
                .id("req-new-menu")
                .w(px(224.0))
                .flex()
                .flex_col()
                .gap(px(2.0))
                .track_focus(&menu_focus)
                .on_key_down(move |ev: &KeyDownEvent, window, cx| {
                    if ev.keystroke.modifiers.modified() {
                        return;
                    }
                    match ev.keystroke.key.as_str() {
                        "down" => {
                            ent_key.update(cx, |this, cx| this.step_new_menu_selection(1, cx));
                            cx.stop_propagation();
                        }
                        "up" => {
                            ent_key.update(cx, |this, cx| this.step_new_menu_selection(-1, cx));
                            cx.stop_propagation();
                        }
                        "enter" | "space" => {
                            if let Some(entry) = ent_key.read(cx).selected_enabled_new_menu_entry()
                            {
                                pop_key.update(cx, |s, cx| s.dismiss(window, cx));
                                ent_key.update(cx, |this, cx| {
                                    this.activate_new_menu_entry(entry, window, cx);
                                });
                            }
                            cx.stop_propagation();
                        }
                        "escape" => {
                            pop_key.update(cx, |s, cx| s.dismiss(window, cx));
                            ent_key.update(cx, |this, cx| this.close_new_menu(cx));
                            cx.stop_propagation();
                        }
                        _ => {}
                    }
                })
                .child(menu_group_label(r.new_menu_group_requests(), pop_cx))
                .child(make_row(
                    "req-new-http",
                    NewMenuEntry::Http,
                    UiIcon::Globe,
                    r.new_menu_http(),
                    new_tab_kbd,
                ))
                .child(make_row(
                    "req-new-graphql",
                    NewMenuEntry::Graphql,
                    UiIcon::Diamond,
                    r.new_menu_graphql(),
                    None,
                ))
                .child(make_row(
                    "req-new-ai",
                    NewMenuEntry::AiApi,
                    UiIcon::Sparkles,
                    r.new_menu_ai_api(),
                    None,
                ))
                .child(menu_divider(pop_cx))
                .child(menu_group_label(r.new_menu_group_organize(), pop_cx))
                .child(make_row(
                    "req-new-col",
                    NewMenuEntry::Collection,
                    UiIcon::Layers,
                    r.new_menu_collection(),
                    None,
                ));

            if has_collections {
                m = m.child(make_row(
                    "req-new-fld",
                    NewMenuEntry::Folder,
                    UiIcon::Folder,
                    r.new_menu_folder(),
                    None,
                ));
            } else {
                m = m.child(menu_item_disabled(
                    "req-new-fld-disabled",
                    UiIcon::Folder,
                    r.new_menu_folder(),
                    r.overlays_create_collection_first(),
                    pop_cx,
                ));
            }
            m
        })
}

#[cfg(test)]
#[cfg(feature = "test-support")]
mod ui_tests {
    use std::sync::Arc;
    use std::time::Duration;

    use gpui_kit::{TestAppContext, VisualTestContext};
    use spanbay_desktop::core::app::settings_get_impl;
    use spanbay_desktop::core::model::{Collection, Folder, Request, RequestBody, Workspace};
    use spanbay_desktop::runtime::DesktopRuntime;
    use spanbay_desktop::theme::PaletteId;

    use super::RequestsView;
    use crate::bridge::CoreBridge;
    use crate::ui::apply_palette;
    use crate::views::requests::model::TreeItemKind;
    use crate::views::requests::model::matches_sidebar_request;

    #[gpui_kit::test]
    fn sidebar_lazily_opens_full_requests_and_refreshes_after_edits(cx: &mut TestAppContext) {
        cx.background_executor.allow_parking();
        let rt = Arc::new(DesktopRuntime::open_in_memory().unwrap());
        let workspace = Workspace::new("sidebar-ui", "Sidebar").unwrap();
        let collection =
            Collection::new("sidebar-ui-col", workspace.id.as_str(), "Collection").unwrap();
        let folder = Folder::new("sidebar-ui-folder", collection.id.as_str(), "Folder").unwrap();
        let first = Request::new(
            "sidebar-ui-first",
            workspace.id.as_str(),
            "First",
            "https://example.test/first",
        )
        .unwrap();
        let url = format!("https://example.test/{}needle", "a".repeat(300));
        let mut second = Request::new("sidebar-ui-second", workspace.id.as_str(), "Second", &url)
            .unwrap()
            .with_collection(collection.id.as_str())
            .unwrap()
            .with_folder(folder.id.as_str())
            .unwrap();
        let body = format!("{{\"payload\":\"{}\"}}", "x".repeat(4096));
        second.body = RequestBody::Json {
            content: body.clone(),
        };
        {
            let store = rt.state().db().conn().unwrap();
            spanbay_desktop::core::store::write(&store, |tx| {
                spanbay_desktop::core::store::workspace::save_workspace(tx, &workspace)
            })
            .unwrap();
            spanbay_desktop::core::store::write(&store, |tx| {
                spanbay_desktop::core::store::workspace::save_collection(tx, &collection)
            })
            .unwrap();
            spanbay_desktop::core::store::write(&store, |tx| {
                spanbay_desktop::core::store::workspace::save_folder(tx, &folder)
            })
            .unwrap();
            spanbay_desktop::core::store::write(&store, |tx| {
                spanbay_desktop::core::store::workspace::save_request(tx, &first)
            })
            .unwrap();
            spanbay_desktop::core::store::write(&store, |tx| {
                spanbay_desktop::core::store::workspace::save_request(tx, &second)
            })
            .unwrap();
        }
        let settings = settings_get_impl(rt.state());
        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(CoreBridge::new(Arc::clone(&rt)));
            apply_palette(PaletteId::Slate, false, &settings.appearance, cx);
        });
        let (view, visual) = cx
            .add_window_view(|window, cx| RequestsView::new(Some("sidebar-ui".into()), window, cx));
        let wait_for = |visual: &mut VisualTestContext,
                        predicate: &dyn Fn(&RequestsView) -> bool| {
            for _ in 0..80 {
                visual
                    .background_executor
                    .advance_clock(Duration::from_millis(20));
                visual.run_until_parked();
                if visual.update(|_, cx| predicate(view.read(cx))) {
                    return true;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            false
        };
        assert!(wait_for(visual, &|v| v.requests.len() == 2
            && v.active_req().is_some()));
        let first_tab = visual.update(|_, cx| {
            let v = view.read(cx);
            assert!(matches_sidebar_request(
                v.requests
                    .iter()
                    .find(|r| r.id == "sidebar-ui-second")
                    .unwrap(),
                "needle",
                false
            ));
            v.active_tab_id.clone().unwrap()
        });

        visual.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.open_saved_request_by_id("sidebar-ui-second".into(), window, cx);
                v.switch_to_tab(&first_tab, window, cx);
            })
        });
        visual.run_until_parked();
        assert_eq!(
            visual.update(|_, cx| view.read(cx).active_tab_id.clone()),
            Some(first_tab)
        );

        visual.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.open_saved_request_by_id("sidebar-ui-second".into(), window, cx);
            })
        });
        assert!(wait_for(visual, &|v| v.active_req().is_some_and(|tab| tab
            .draft
            .id
            .as_str()
            == "sidebar-ui-second")));
        visual.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.pre_script_editor.update(cx, |editor, cx| {
                    editor.set_value("require('old')", window, cx)
                });
                v.pre_script_editor.update(cx, |editor, cx| {
                    editor.set_value("setTimeout(() => {}, 1)", window, cx)
                });
            })
        });
        assert!(wait_for(visual, &|v| v.script_compat_cache[0]
            .as_ref()
            .is_some_and(|issues| {
                issues.iter().any(|issue| issue.api == "setTimeout")
                    && !issues.iter().any(|issue| issue.api == "require")
            })));
        visual.update(|_, cx| {
            view.update(cx, |v, _| {
                v.active_req_mut().unwrap().draft.url = "https://{{MISSING}}/".into();
                assert_eq!(v.active_request_unresolved_vars(), ["MISSING"]);
                v.active_req_mut().unwrap().draft.url = "https://example.test/".into();
                assert!(v.active_request_unresolved_vars().is_empty());
            })
        });
        visual.update(|window, cx| {
            view.update(cx, |v, cx| {
                assert_eq!(
                    v.active_req().unwrap().draft.body,
                    RequestBody::Json {
                        content: body.clone()
                    }
                );
                v.name_input
                    .update(cx, |input, cx| input.set_value("Saved", window, cx));
                v.save_active_tab(false, window, cx);
            })
        });
        assert!(wait_for(visual, &|v| {
            v.requests
                .iter()
                .any(|row| row.id == "sidebar-ui-second" && row.name == "Saved")
        }));

        visual.update(|_, cx| {
            view.update(cx, |v, cx| {
                v.rename_tree_item(
                    TreeItemKind::Request,
                    "sidebar-ui-second".into(),
                    "Renamed".into(),
                    cx,
                );
            })
        });
        assert!(wait_for(visual, &|v| v.requests.iter().any(|row| row.id
            == "sidebar-ui-second"
            && row.name == "Renamed")));
        visual.update(|_, cx| {
            view.update(cx, |v, cx| {
                v.move_request_to("sidebar-ui-second".into(), None, None, cx);
            })
        });
        assert!(wait_for(visual, &|v| v
            .requests
            .iter()
            .any(|row| row.id == "sidebar-ui-second"
                && row.collection_id.is_none()
                && row.folder_id.is_none())));
        rt.shutdown_blocking();
    }

    #[gpui_kit::test]
    fn workspace_reload_no_window_preserves_pending_tab_restoration(cx: &mut TestAppContext) {
        cx.background_executor.allow_parking();
        let rt = Arc::new(DesktopRuntime::open_in_memory().unwrap());
        let workspace = Workspace::new("ws-restore", "Restore").unwrap();
        let req = Request::new(
            "req-restore",
            workspace.id.as_str(),
            "Restored Request",
            "https://example.test/restored",
        )
        .unwrap();
        {
            let store = rt.state().db().conn().unwrap();
            spanbay_desktop::core::store::write(&store, |tx| {
                spanbay_desktop::core::store::workspace::save_workspace(tx, &workspace)
            })
            .unwrap();
            spanbay_desktop::core::store::write(&store, |tx| {
                spanbay_desktop::core::store::workspace::save_request(tx, &req)
            })
            .unwrap();
        }
        let settings = settings_get_impl(rt.state());
        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(CoreBridge::new(Arc::clone(&rt)));
            apply_palette(PaletteId::Slate, false, &settings.appearance, cx);
        });
        let (view, visual) = cx
            .add_window_view(|window, cx| RequestsView::new(Some("ws-restore".into()), window, cx));
        let wait_for = |visual: &mut VisualTestContext,
                        predicate: &dyn Fn(&RequestsView) -> bool| {
            for _ in 0..80 {
                visual
                    .background_executor
                    .advance_clock(Duration::from_millis(20));
                visual.run_until_parked();
                if visual.update(|_, cx| predicate(view.read(cx))) {
                    return true;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            false
        };
        assert!(wait_for(visual, &|v| v.requests.len() == 1));
        visual.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.open_saved_request_by_id("req-restore".into(), window, cx);
            })
        });
        assert!(wait_for(visual, &|v| v.tabs.len() == 1));
        visual.update(|_, cx| {
            view.update(cx, |v, cx| {
                v.flush_tab_session_sync(cx).expect("flush tab session");
                v.set_workspace(None, cx);
                assert!(v.tabs.is_empty());
                v.set_workspace(Some("ws-restore".into()), cx);
                v.reload_workspace_no_window("ws-restore".into(), cx);
            })
        });
        assert!(wait_for(visual, &|v| {
            v.reload_task.is_none() && v.tabs.len() == 1
        }));
        visual.update(|_, cx| {
            let v = view.read(cx);
            assert!(matches!(
                v.tabs.first(),
                Some(crate::views::requests::model::OpenTab::Request(t))
                    if t.saved_request_id.as_deref() == Some("req-restore")
            ));
        });
        rt.shutdown_blocking();
    }

    #[gpui_kit::test]
    fn opening_a_request_from_another_workspace_hands_off_instead_of_switching(
        cx: &mut TestAppContext,
    ) {
        use crate::views::requests::model::RequestsHandoff;

        cx.background_executor.allow_parking();
        let rt = Arc::new(DesktopRuntime::open_in_memory().unwrap());
        let here = Workspace::new("ws-here", "Here").unwrap();
        let other = Workspace::new("ws-other", "Other").unwrap();
        let req = Request::new("req-other", "ws-other", "Elsewhere", "https://e.test").unwrap();
        {
            let store = rt.state().db().conn().unwrap();
            spanbay_desktop::core::store::write(&store, |tx| {
                spanbay_desktop::core::store::workspace::save_workspace(tx, &here)?;
                spanbay_desktop::core::store::workspace::save_workspace(tx, &other)?;
                spanbay_desktop::core::store::workspace::save_request(tx, &req)
            })
            .unwrap();
        }
        let settings = settings_get_impl(rt.state());
        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(CoreBridge::new(Arc::clone(&rt)));
            apply_palette(PaletteId::Slate, false, &settings.appearance, cx);
        });
        let (view, visual) =
            cx.add_window_view(|window, cx| RequestsView::new(Some("ws-here".into()), window, cx));
        visual.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.open_saved_request_by_id("req-other".into(), window, cx);
            });
        });
        let mut handoff = None;
        for _ in 0..80 {
            visual.run_until_parked();
            handoff = visual.update(|_, cx| view.read(cx).take_pending_handoff());
            if handoff.is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(matches!(
            handoff,
            Some(RequestsHandoff::OpenRequestInWorkspace { workspace_id, request_id })
                if workspace_id == "ws-other" && request_id == "req-other"
        ));
        visual.update(|_, cx| {
            let v = view.read(cx);
            assert_eq!(
                v.workspace_id.as_deref(),
                Some("ws-here"),
                "Requests must not switch workspace behind the shell's back"
            );
            assert!(v.tabs.iter().all(|t| t.tab_id() != "req-other"));
        });
        rt.shutdown_blocking();
    }
}
