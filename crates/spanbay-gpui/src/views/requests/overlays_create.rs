//! Creation, Code Snippets, Save As, and Move Request modal contents for `RequestsView`.

use gpui_kit::{Context, IntoElement, ParentElement as _, SharedString, Styled as _, div, px};
use spanbay_desktop::core::app::snippet_service::SnippetLanguage;
use spanbay_desktop::services::clipboard;

use crate::ui::{
    Disableable as _, Tone, UiIcon, alert_banner, btn_primary, code_editor, h_row, icon_xs,
    palette, section_heading, segmented_toggle, select_dropdown, text_input, to_hsla, v_col,
};

use super::RequestsView;
use super::model::ActiveModal;
use super::overlays::cancel_btn;

fn collection_dropdown(
    id_prefix: &'static str,
    include_unfiled: bool,
    target_col: &Option<String>,
    view: &RequestsView,
    on_select: impl Fn(Option<String>, &mut gpui_kit::Window, &mut gpui_kit::App) + Clone + 'static,
    cx: &gpui_kit::App,
) -> impl IntoElement {
    let unfiled_lbl = crate::ui::tr(cx).requests().tree_unfiled();
    let cur_label: SharedString = target_col
        .as_deref()
        .and_then(|id| view.collections.iter().find(|c| c.id.as_str() == id))
        .map(|c| SharedString::from(c.name.clone()))
        .unwrap_or_else(|| SharedString::from(unfiled_lbl));
    let mut opts: Vec<(SharedString, Option<String>)> = Vec::new();
    if include_unfiled {
        opts.push((SharedString::from(unfiled_lbl), None));
    }
    for c in &view.collections {
        opts.push((SharedString::from(c.name.clone()), Some(c.id.clone())));
    }
    select_dropdown(
        id_prefix,
        cur_label,
        target_col.is_some(),
        240.0,
        opts,
        target_col.clone(),
        on_select,
        cx,
    )
}

fn folder_dropdown(
    id_prefix: &'static str,
    root_label: &'static str,
    target_fld: &Option<String>,
    flds: &[&spanbay_desktop::core::model::Folder],
    on_select: impl Fn(Option<String>, &mut gpui_kit::Window, &mut gpui_kit::App) + Clone + 'static,
    cx: &gpui_kit::App,
) -> impl IntoElement {
    let cur_label: SharedString = target_fld
        .as_deref()
        .and_then(|id| flds.iter().find(|f| f.id.as_str() == id))
        .map(|f| SharedString::from(f.name.clone()))
        .unwrap_or_else(|| SharedString::from(root_label));
    let mut opts: Vec<(SharedString, Option<String>)> =
        vec![(SharedString::from(root_label), None)];
    for f in flds {
        opts.push((
            SharedString::from(f.name.clone()),
            Some(f.id.as_str().to_owned()),
        ));
    }
    select_dropdown(
        id_prefix,
        cur_label,
        target_fld.is_some(),
        240.0,
        opts,
        target_fld.clone(),
        on_select,
        cx,
    )
}

pub(super) fn render_create_collection(
    view: &RequestsView,
    cx: &mut Context<RequestsView>,
) -> (String, f32, gpui_kit::AnyElement, gpui_kit::Div) {
    let p = palette(cx);
    let r = crate::ui::tr(cx).requests();
    let mut body = v_col()
        .gap(px(10.0))
        .child(
            v_col()
                .gap(px(6.0))
                .child(section_heading(r.tree_name_label(), cx))
                .child(text_input(&view.modal_name_input)),
        )
        .child(
            div()
                .text_xs()
                .text_color(to_hsla(p.muted))
                .child(r.overlays_hint_collection()),
        );
    if let Some(err) = &view.modal_error {
        body = body.child(alert_banner(Tone::Danger, err.clone(), None, cx));
    }

    let footer = h_row()
        .gap(px(8.0))
        .child(cancel_btn(cx))
        .child(crate::ui::track_test_bounds(
            btn_primary("new-col-create", r.tree_create())
                .disabled(view.modal_submitting)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.confirm_create_collection(cx);
                })),
            || "new-col-create".to_owned(),
        ));

    (
        r.overlays_create_new_collection().into(),
        400.0,
        body.into_any_element(),
        footer,
    )
}

pub(super) fn render_create_folder(
    view: &RequestsView,
    target_col: Option<String>,
    target_fld: Option<String>,
    cx: &mut Context<RequestsView>,
) -> (String, f32, gpui_kit::AnyElement, gpui_kit::Div) {
    let p = palette(cx);
    let r = crate::ui::tr(cx).requests();
    let (resolved_col, resolved_fld) = view.resolve_folder_target(target_col, target_fld);
    let no_cols = resolved_col.is_none();
    let mut body = v_col().gap(px(10.0)).child(
        v_col()
            .gap(px(6.0))
            .child(section_heading(r.tree_name_label(), cx))
            .child(text_input(&view.modal_name_input)),
    );

    if !no_cols {
        let ent_col = cx.entity().clone();
        body = body.child(
            v_col()
                .gap(px(6.0))
                .child(section_heading(r.overlays_create_collection(), cx))
                .child(collection_dropdown(
                    "new-fld-col-pick",
                    false,
                    &resolved_col,
                    view,
                    move |picked, _, cx| {
                        ent_col.update(cx, |this, cx| {
                            if let Some(ActiveModal::CreateFolder {
                                target_collection_id,
                                target_folder_id,
                            }) = &mut this.active_modal
                            {
                                *target_collection_id = picked;
                                *target_folder_id = None;
                            }
                            cx.notify();
                        });
                    },
                    cx,
                )),
        );
        if let Some(cid_sel) = resolved_col.as_deref() {
            let flds: Vec<_> = view
                .folders
                .iter()
                .filter(|f| f.collection_id.as_str() == cid_sel)
                .collect();
            if !flds.is_empty() {
                let ent_fld = cx.entity().clone();
                body = body.child(
                    v_col()
                        .gap(px(6.0))
                        .child(section_heading(r.overlays_create_folder_optional(), cx))
                        .child(folder_dropdown(
                            "new-fld-parent-pick",
                            r.overlays_create_root(),
                            &resolved_fld,
                            &flds,
                            move |picked, _, cx| {
                                ent_fld.update(cx, |this, cx| {
                                    if let Some(ActiveModal::CreateFolder {
                                        target_folder_id,
                                        ..
                                    }) = &mut this.active_modal
                                    {
                                        *target_folder_id = picked;
                                    }
                                    cx.notify();
                                });
                            },
                            cx,
                        )),
                );
            }
        }
    }

    if no_cols {
        body = body.child(alert_banner(
            Tone::Warning,
            r.overlays_create_collection_first(),
            None,
            cx,
        ));
    }
    if let Some(err) = &view.modal_error {
        body = body.child(alert_banner(Tone::Danger, err.clone(), None, cx));
    }
    body = body.child(
        div()
            .text_xs()
            .text_color(to_hsla(p.muted))
            .child(r.overlays_hint_folder()),
    );

    let tc = resolved_col;
    let tf = resolved_fld;
    let footer = h_row().gap(px(8.0)).child(cancel_btn(cx)).child(
        btn_primary("new-fld-create", r.tree_create())
            .disabled(no_cols || view.modal_submitting)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.confirm_create_folder(tc.clone(), tf.clone(), cx);
            })),
    );

    (
        r.overlays_create_new_folder().into(),
        440.0,
        body.into_any_element(),
        footer,
    )
}

pub(super) fn render_code_snippets(
    view: &RequestsView,
    values_mode: bool,
    cx: &mut Context<RequestsView>,
) -> (String, f32, gpui_kit::AnyElement, gpui_kit::Div) {
    let p = palette(cx);
    let ent_lang = cx.entity().clone();
    let lang_opts: Vec<(SharedString, SnippetLanguage)> = SnippetLanguage::ALL
        .into_iter()
        .map(|l| (SharedString::from(l.label()), l))
        .collect();
    let lang_picker = select_dropdown(
        "snip-lang",
        view.snippet_lang.label(),
        false,
        210.0,
        lang_opts,
        view.snippet_lang,
        move |lang, window, cx| {
            ent_lang.update(cx, |this, cx| {
                this.refresh_snippet(lang, values_mode, window, cx);
            });
        },
        cx,
    );

    let ent_m = cx.entity().clone();
    let mode_labels = [
        crate::ui::tr(cx).requests().overlays_create_values(),
        crate::ui::tr(cx).requests().overlays_create_template(),
    ];
    let mode_seg = segmented_toggle(
        "snip-mode-seg",
        &mode_labels,
        usize::from(!values_mode),
        move |idx, window, cx| {
            let vm = idx == 0;
            ent_m.update(cx, |this, cx| {
                if let Some(ActiveModal::CodeSnippets { values_mode }) = &mut this.active_modal {
                    *values_mode = vm;
                }
                this.refresh_snippet(this.snippet_lang, vm, window, cx);
            });
        },
        cx,
    );

    let body = v_col()
        .gap(px(10.0))
        .child(
            h_row()
                .justify_between()
                .items_center()
                .gap(px(10.0))
                .child(lang_picker)
                .child(div().flex_shrink_0().child(mode_seg)),
        )
        .child(
            div()
                .h(px(300.0))
                .child(code_editor(&view.snippet_editor).readonly(true)),
        )
        .child(
            div()
                .text_size(px(11.0))
                .text_color(to_hsla(p.muted))
                .child(
                    crate::ui::tr(cx)
                        .requests()
                        .overlays_create_secrets_and_literal_credentials_are(),
                ),
        );

    let footer = h_row().gap(px(8.0)).child(cancel_btn(cx)).child(
        btn_primary(
            "snip-copy-ok",
            crate::ui::tr(cx).requests().overlays_create_copy_snippet(),
        )
        .icon(icon_xs(UiIcon::Copy))
        .on_click(cx.listener(|this, _, _, cx| {
            let code = this.snippet_editor.read(cx).value().to_string();
            let _ = clipboard::set_text(&code);
            this.status_msg = Some((
                Tone::Success,
                crate::ui::tr(cx)
                    .requests()
                    .overlays_copied_snippet()
                    .into(),
            ));
            this.active_modal = None;
            cx.notify();
        })),
    );

    (
        crate::ui::tr(cx)
            .requests()
            .overlays_create_generate_code_snippet()
            .into(),
        720.0,
        body.into_any_element(),
        footer,
    )
}

pub(super) fn render_save_as(
    view: &RequestsView,
    target_col: Option<String>,
    target_fld: Option<String>,
    cx: &mut Context<RequestsView>,
) -> (String, f32, gpui_kit::AnyElement, gpui_kit::Div) {
    let ent_col = cx.entity().clone();
    let mut body = v_col()
        .gap(px(12.0))
        .child(
            v_col()
                .gap(px(6.0))
                .child(section_heading(
                    crate::ui::tr(cx).requests().overlays_create_request_name(),
                    cx,
                ))
                .child(text_input(&view.modal_name_input)),
        )
        .child(
            v_col()
                .gap(px(6.0))
                .child(section_heading(
                    crate::ui::tr(cx).requests().overlays_create_save_to(),
                    cx,
                ))
                .child(collection_dropdown(
                    "saveas-col",
                    true,
                    &target_col,
                    view,
                    move |picked, _, cx| {
                        ent_col.update(cx, |this, cx| {
                            if let Some(ActiveModal::SaveAs {
                                target_collection_id,
                                target_folder_id,
                            }) = &mut this.active_modal
                            {
                                *target_collection_id = picked;
                                *target_folder_id = None;
                            }
                            cx.notify();
                        });
                    },
                    cx,
                )),
        );
    if let Some(cid_sel) = target_col.as_deref() {
        let flds: Vec<_> = view
            .folders
            .iter()
            .filter(|f| f.collection_id.as_str() == cid_sel)
            .collect();
        if !flds.is_empty() {
            let ent_fld = cx.entity().clone();
            body = body.child(
                v_col()
                    .gap(px(6.0))
                    .child(section_heading(
                        crate::ui::tr(cx).requests().overlays_create_folder_2(),
                        cx,
                    ))
                    .child(folder_dropdown(
                        "saveas-fld",
                        crate::ui::tr(cx).requests().overlays_create_root_2(),
                        &target_fld,
                        &flds,
                        move |picked, _, cx| {
                            ent_fld.update(cx, |this, cx| {
                                if let Some(ActiveModal::SaveAs {
                                    target_folder_id, ..
                                }) = &mut this.active_modal
                                {
                                    *target_folder_id = picked;
                                }
                                cx.notify();
                            });
                        },
                        cx,
                    )),
            );
        }
    }

    let footer = h_row().gap(px(8.0)).child(cancel_btn(cx)).child(
        btn_primary("saveas-ok", crate::ui::tr(cx).common().save()).on_click(cx.listener(
            move |this, _, window, cx| {
                let nm = this.modal_name_input.read(cx).value().to_string();
                this.save_active_as(nm, target_col.clone(), target_fld.clone(), window, cx);
            },
        )),
    );
    (
        crate::ui::tr(cx)
            .requests()
            .overlays_create_save_request_as()
            .into(),
        480.0,
        body.into_any_element(),
        footer,
    )
}

pub(super) fn render_move_request(
    view: &RequestsView,
    request_id: String,
    target_col: Option<String>,
    target_fld: Option<String>,
    cx: &mut Context<RequestsView>,
) -> (String, f32, gpui_kit::AnyElement, gpui_kit::Div) {
    let ent_col = cx.entity().clone();
    let mut body = v_col()
        .gap(px(8.0))
        .child(section_heading(
            crate::ui::tr(cx)
                .requests()
                .overlays_create_target_collection(),
            cx,
        ))
        .child(collection_dropdown(
            "mv-col",
            true,
            &target_col,
            view,
            move |picked, _, cx| {
                ent_col.update(cx, |this, cx| {
                    if let Some(ActiveModal::MoveRequest {
                        target_collection_id,
                        target_folder_id,
                        ..
                    }) = &mut this.active_modal
                    {
                        *target_collection_id = picked;
                        *target_folder_id = None;
                    }
                    cx.notify();
                });
            },
            cx,
        ));
    if let Some(cid_sel) = target_col.as_deref() {
        let flds: Vec<_> = view
            .folders
            .iter()
            .filter(|f| f.collection_id.as_str() == cid_sel)
            .collect();
        if !flds.is_empty() {
            let ent_fld = cx.entity().clone();
            body = body
                .child(section_heading(
                    crate::ui::tr(cx).requests().overlays_create_folder_2(),
                    cx,
                ))
                .child(folder_dropdown(
                    "mv-fld",
                    crate::ui::tr(cx).requests().overlays_create_root_2(),
                    &target_fld,
                    &flds,
                    move |picked, _, cx| {
                        ent_fld.update(cx, |this, cx| {
                            if let Some(ActiveModal::MoveRequest {
                                target_folder_id, ..
                            }) = &mut this.active_modal
                            {
                                *target_folder_id = picked;
                            }
                            cx.notify();
                        });
                    },
                    cx,
                ));
        }
    }
    let footer = h_row().gap(px(8.0)).child(cancel_btn(cx)).child(
        btn_primary("mv-ok", crate::ui::tr(cx).requests().tree_move_submit()).on_click(
            cx.listener(move |this, _, _, cx| {
                this.move_request_to(
                    request_id.clone(),
                    target_col.clone(),
                    target_fld.clone(),
                    cx,
                );
            }),
        ),
    );
    (
        crate::ui::tr(cx)
            .requests()
            .overlays_create_move_request()
            .into(),
        460.0,
        body.into_any_element(),
        footer,
    )
}
