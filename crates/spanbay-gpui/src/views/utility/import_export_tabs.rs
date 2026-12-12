//! Tab body renderers (`Import`, `Sanitized Export`, `Secrets Export`) for `ImportExportModal`.

use gpui_kit::{
    AnyElement, Context, IntoElement, ParentElement as _, SharedString, Styled as _, div, px,
};
use spanbay_desktop::core::app::ImportConflict;

use crate::ui::{
    Anchor, CodeEditorSurface, CodeLanguage, Disableable as _, Tone, UiIcon, alert_banner, badge,
    btn_danger, btn_primary, btn_secondary, card, checkbox, h_row, icon_xs, palette,
    section_heading, segmented_toggle, select_dropdown, select_dropdown_with_dot, to_hsla, tr,
    v_col,
};
use crate::views::global_ref_picker::env_color_hsla;

use super::import_export::{IMPORT_FORMATS, ImportExportModal};

pub(super) fn render_import_tab(
    modal: &ImportExportModal,
    cx: &mut Context<ImportExportModal>,
) -> AnyElement {
    let p = palette(cx);
    let u = tr(cx).utility();
    let fmt_opts: Vec<(SharedString, String)> = IMPORT_FORMATS
        .iter()
        .map(|&(id, label)| (SharedString::from(label), id.to_owned()))
        .collect();
    let fmt_lbl = IMPORT_FORMATS
        .iter()
        .find_map(|&(id, label)| (modal.io_format == id).then_some(label))
        .unwrap_or(IMPORT_FORMATS[0].1);
    let ent_fmt = cx.entity().clone();
    let fmt_row = h_row().child(
        select_dropdown(
            "uio-fmt",
            fmt_lbl,
            false,
            220.0,
            fmt_opts,
            modal.io_format.clone(),
            move |id_s, _, cx| {
                let lang = match id_s.as_str() {
                    "curl" => CodeLanguage::Bash,
                    "openapi" => CodeLanguage::Yaml,
                    _ => CodeLanguage::Json,
                };
                ent_fmt.update(cx, |this, cx| {
                    this.io_format = id_s;
                    this.io_preview = None;
                    this.payload_input.update(cx, |ed, cx| {
                        ed.set_highlighter(lang.highlighter_name(), cx);
                    });
                    cx.notify();
                });
            },
            cx,
        )
        .anchor(Anchor::TopLeft),
    );

    let cf_variants = [
        (ImportConflict::Update, u.io_conflict_update()),
        (ImportConflict::KeepBoth, u.io_conflict_keep_both()),
        (ImportConflict::Replace, u.io_conflict_replace()),
        (ImportConflict::Skip, u.io_conflict_skip()),
    ];
    let cf_labels = [
        cf_variants[0].1,
        cf_variants[1].1,
        cf_variants[2].1,
        cf_variants[3].1,
    ];
    let cf_active = cf_variants
        .iter()
        .position(|(c, _)| *c == modal.io_conflict)
        .unwrap_or(0);
    let ent_cf = cx.entity().clone();
    let conflict_row = h_row()
        .gap(px(8.0))
        .flex_wrap()
        .child(
            div()
                .text_xs()
                .text_color(to_hsla(p.muted))
                .child(u.io_conflicts_label()),
        )
        .child(segmented_toggle(
            "uio-cf",
            &cf_labels,
            cf_active,
            move |idx, _, cx| {
                let c = cf_variants
                    .get(idx)
                    .map_or(ImportConflict::Update, |(v, _)| *v);
                ent_cf.update(cx, |this, cx| {
                    this.io_conflict = c;
                    cx.notify();
                });
            },
            cx,
        ));

    // Every import lands in the active workspace; without one the import controls are disabled.
    let no_ws = modal.workspace_id.is_none();
    let mut col = v_col()
        .w_full()
        .gap(px(10.0))
        .children(
            no_ws.then(|| alert_banner(Tone::Warning, u.io_import_needs_workspace(), None, cx)),
        )
        .child(
            h_row()
                .w_full()
                .justify_between()
                .items_start()
                .gap(px(8.0))
                .child(div().flex_1().min_w_0().child(fmt_row))
                .child(
                    btn_secondary("uio-pick-file", u.io_load_file())
                        .icon(icon_xs(UiIcon::Upload))
                        .disabled(no_ws)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.pick_import_file(window, cx);
                        })),
                ),
        )
        .child(
            CodeEditorSurface::new(&modal.payload_input)
                .framed(true)
                .h_px(180.0),
        )
        .child(conflict_row);

    if let Some(prev) = &modal.io_preview {
        let mut pcard = card(cx)
            .p(px(12.0))
            .gap(px(6.0))
            .child(section_heading(u.io_preview_heading(), cx))
            .child(
                h_row()
                    .gap(px(6.0))
                    .flex_wrap()
                    .child(badge(prev.format.clone(), Tone::Accent, cx))
                    .children(
                        prev.name
                            .as_ref()
                            .map(|n| badge(SharedString::from(n.clone()), Tone::Neutral, cx)),
                    )
                    .children(
                        prev.requests
                            .map(|n| badge(u.io_preview_requests(n), Tone::Success, cx)),
                    )
                    .children(
                        prev.folders
                            .map(|n| badge(u.io_preview_folders(n), Tone::Neutral, cx)),
                    )
                    .children(
                        prev.variables
                            .map(|n| badge(u.io_preview_vars(n), Tone::Neutral, cx)),
                    ),
            );
        if !prev.warnings.is_empty() {
            pcard = pcard.child(alert_banner(
                Tone::Warning,
                prev.warnings.join(" · "),
                None,
                cx,
            ));
        }
        col = col.child(pcard);
    }

    col.into_any_element()
}

pub(super) fn render_export_tab(
    modal: &ImportExportModal,
    include_secrets: bool,
    cx: &mut Context<ImportExportModal>,
) -> AnyElement {
    let p = palette(cx);
    let u = tr(cx).utility();
    let can_export = !include_secrets || modal.io_ack_secrets;
    let mut col = v_col().w_full().gap(px(12.0));

    if include_secrets {
        col = col
            .child(alert_banner(
                Tone::Danger,
                u.io_export_secrets_warning(),
                None,
                cx,
            ))
            .child(
                h_row()
                    .gap(px(8.0))
                    .child(
                        checkbox("uio-exp-ack", modal.io_ack_secrets).on_click(cx.listener(
                            |this, _, _, cx| {
                                this.io_ack_secrets = !this.io_ack_secrets;
                                cx.notify();
                            },
                        )),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(to_hsla(p.ink))
                            .child(u.io_export_secrets_ack()),
                    ),
            );
    } else {
        col = col.child(alert_banner(
            Tone::Success,
            u.io_export_sanitized_notice(),
            None,
            cx,
        ));
    }

    let col_picker = if modal.collections.is_empty() {
        div()
            .text_xs()
            .text_color(to_hsla(p.muted))
            .child(u.io_export_no_cols())
    } else {
        let opts = modal
            .collections
            .iter()
            .map(|c| {
                (
                    SharedString::from(c.name.clone()),
                    Some(c.id.as_str().to_owned()),
                )
            })
            .collect();
        let lbl = modal
            .io_export_col_id
            .as_deref()
            .and_then(|id| modal.collections.iter().find(|c| c.id.as_str() == id))
            .map_or_else(|| "—".to_owned(), |c| c.name.clone());
        let ent = cx.entity().clone();
        h_row().child(
            select_dropdown(
                SharedString::from(format!("uio-ecol-{include_secrets}")),
                lbl,
                modal.io_export_col_id.is_some(),
                260.0,
                opts,
                modal.io_export_col_id.clone(),
                move |cid, _, cx| {
                    ent.update(cx, |this, cx| {
                        this.io_export_col_id = cid;
                        cx.notify();
                    })
                },
                cx,
            )
            .anchor(Anchor::TopLeft),
        )
    };
    let has_col = modal.io_export_col_id.is_some();
    let col_btn = if include_secrets {
        btn_danger("uio-exp-col-sec", u.io_export_col_plaintext())
            .disabled(!can_export || !has_col)
            .on_click(cx.listener(|this, _, _, cx| this.export_collection(true, cx)))
    } else {
        btn_primary("uio-exp-col-safe", u.io_export_col_sanitized())
            .disabled(!has_col)
            .on_click(cx.listener(|this, _, _, cx| this.export_collection(false, cx)))
    };
    col = col.child(
        card(cx)
            .p(px(14.0))
            .gap(px(8.0))
            .child(section_heading(u.io_export_col_heading(), cx))
            .child(col_picker)
            .child(col_btn),
    );

    let env_picker = if modal.environments.is_empty() {
        div()
            .text_xs()
            .text_color(to_hsla(p.muted))
            .child(u.io_export_no_envs())
    } else {
        let opts = modal
            .environments
            .iter()
            .map(|e| {
                (
                    Some(env_color_hsla(e.color, cx)),
                    SharedString::from(e.name.clone()),
                    Some(e.id.clone()),
                )
            })
            .collect();
        let active_env = modal
            .io_export_env_id
            .as_deref()
            .and_then(|id| modal.environments.iter().find(|e| e.id == id));
        let (dot, lbl) = active_env.map_or_else(
            || (None, SharedString::from("—")),
            |e| (Some(env_color_hsla(e.color, cx)), e.name.clone().into()),
        );
        let ent = cx.entity().clone();
        h_row().child(
            select_dropdown_with_dot(
                SharedString::from(format!("uio-eenv-{include_secrets}")),
                dot,
                lbl,
                modal.io_export_env_id.is_some(),
                260.0,
                opts,
                modal.io_export_env_id.clone(),
                move |eid, _, cx| {
                    ent.update(cx, |this, cx| {
                        this.io_export_env_id = eid;
                        cx.notify();
                    })
                },
                cx,
            )
            .anchor(Anchor::TopLeft),
        )
    };
    let has_env = modal.io_export_env_id.is_some();
    let env_btn = if include_secrets {
        btn_danger("uio-exp-env-sec", u.io_export_env_plaintext())
            .disabled(!can_export || !has_env)
            .on_click(cx.listener(|this, _, _, cx| this.export_environment(true, cx)))
    } else {
        btn_primary("uio-exp-env-safe", u.io_export_env_sanitized())
            .disabled(!has_env)
            .on_click(cx.listener(|this, _, _, cx| this.export_environment(false, cx)))
    };
    col = col.child(
        card(cx)
            .p(px(14.0))
            .gap(px(8.0))
            .child(section_heading(u.io_export_env_heading(), cx))
            .child(env_picker)
            .child(env_btn),
    );

    col.into_any_element()
}
