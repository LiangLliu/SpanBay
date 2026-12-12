//! One tool call's detail inside the node inspector (audit badges, linked file change, arguments,
//! output and the full-output link) and the shared collapsible text block.

use gpui_kit::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use spanbay_desktop::core::agent::dto::TopologyToolStep;
use spanbay_desktop::state::map_tool_status;

use crate::ui::{
    PayloadBlockOptions, Tone, UiIcon, badge, btn_ghost, btn_secondary, exit_code_badge, h_row,
    icon_xs, palette, payload_block, section_heading, to_hsla, v_col,
};

use super::modal::WorkflowMonitorModal;

pub(super) fn render_tool_payload(
    mut col: gpui_kit::Div,
    view: &WorkflowMonitorModal,
    step: &TopologyToolStep,
    key_prefix: &str,
    cx: &mut Context<WorkflowMonitorModal>,
) -> gpui_kit::Div {
    let p = palette(cx);
    let ch = crate::ui::tr(cx).chat();

    // Audit badges: exit code, risk, permission decision.
    let mut audit_row = h_row().w_full().gap(px(4.0)).flex_wrap();
    let mut has_audit = false;
    if let Some(code) = step.exit_code {
        has_audit = true;
        audit_row = audit_row.child(if code == 0 {
            badge(ch.trace_exit_code(code), Tone::Neutral, cx)
        } else {
            exit_code_badge(code, cx)
        });
    }
    if let Some(risk) = &step.risk {
        has_audit = true;
        let (label, rtone) = match risk.as_str() {
            "high" => (ch.approval_risk_high(), Tone::Danger),
            "medium" => (ch.approval_risk_medium(), Tone::Warning),
            "low" => (ch.approval_risk_low(), Tone::Neutral),
            other => (other, Tone::Neutral),
        };
        audit_row = audit_row.child(badge(label.to_owned(), rtone, cx));
    }
    if let Some(dec) = &step.decision {
        has_audit = true;
        let lbl = match &step.decided_by {
            Some(by) if !by.is_empty() => format!("{dec} ({by})"),
            _ => dec.clone(),
        };
        audit_row = audit_row.child(badge(lbl, Tone::Neutral, cx));
    }
    if has_audit {
        col = col.child(
            v_col()
                .w_full()
                .gap(px(4.0))
                .child(section_heading(ch.graph_inspector_audit(), cx))
                .child(audit_row),
        );
    }

    // Linked file change shortcut (Edit / Write tools).
    if let Some(fc_id) = &step.file_change_id {
        let cid = fc_id.clone();
        let fpath = step
            .file_path
            .clone()
            .unwrap_or_else(|| step.summary.clone());
        col = col.child(
            v_col()
                .w_full()
                .gap(px(6.0))
                .p(px(9.0))
                .rounded(px(7.0))
                .bg(to_hsla(p.surface))
                .border_1()
                .border_color(to_hsla(p.line.composite_over(p.surface)))
                .child(
                    h_row()
                        .w_full()
                        .justify_between()
                        .gap(px(6.0))
                        .child(
                            h_row()
                                .flex_1()
                                .min_w_0()
                                .gap(px(5.0))
                                .child(icon_xs(UiIcon::FileDiff))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_xs()
                                        .text_color(to_hsla(p.ink))
                                        .truncate()
                                        .child(SharedString::from(fpath.clone())),
                                ),
                        )
                        .child(
                            h_row()
                                .gap(px(5.0))
                                .text_xs()
                                .child(
                                    div()
                                        .text_color(to_hsla(p.ok))
                                        .child(format!("+{}", step.file_added)),
                                )
                                .child(
                                    div()
                                        .text_color(to_hsla(p.bad))
                                        .child(format!("-{}", step.file_removed)),
                                ),
                        ),
                )
                .child(
                    btn_secondary(
                        SharedString::from(format!("wf-t-diff-{}", step.call_id)),
                        ch.graph_inspector_open_changes(),
                    )
                    .on_click({
                        let path = fpath.clone();
                        cx.listener(move |this, _, _, cx| {
                            this.open_change_diff(cid.clone(), path.clone(), cx);
                        })
                    }),
                ),
        );
    }

    // Arguments / Command block with Copy.
    if let Some(args) = &step.args_preview {
        col = col.child(collapsible_text_block(
            view,
            format!("args-{key_prefix}"),
            ch.graph_inspector_args(),
            args,
            true,
            true,
            cx,
        ));
    } else if !step.summary.is_empty() {
        col = col.child(
            div()
                .w_full()
                .p(px(9.0))
                .rounded(px(7.0))
                .bg(to_hsla(p.sunken))
                .text_xs()
                .text_color(to_hsla(p.ink_2))
                .child(SharedString::from(step.summary.clone())),
        );
    }

    // Output preview (default expanded for exec/errors, collapsible for bulky read/search tools).
    let default_open_out =
        step.class == "exec" || map_tool_status(&step.status).is_warning_or_error();
    if let Some(out) = &step.output_preview {
        col = col.child(collapsible_text_block(
            view,
            format!("out-{key_prefix}"),
            ch.graph_inspector_output(),
            out,
            default_open_out,
            true,
            cx,
        ));
    }

    if step.truncated || step.output_bytes > 4_096 {
        let cid = step.call_id.clone();
        let name = step.name.clone();
        let fallback_out = step.output_preview.clone();
        let is_trunc = step.truncated;
        col = col.child(
            h_row()
                .w_full()
                .justify_between()
                .gap(px(6.0))
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(to_hsla(p.muted))
                        .child(SharedString::from(
                            ch.graph_inspector_truncated(step.output_bytes),
                        )),
                )
                .child(
                    btn_ghost(
                        SharedString::from(format!("wf-full-out-{}", step.call_id)),
                        ch.trace_view_full_output(),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if is_trunc {
                            this.open_full_tool_output(cid.clone(), name.clone(), cx);
                        } else if let Some(txt) = &fallback_out {
                            this.open_text_dialog(name.clone(), txt.clone(), cx);
                        }
                    })),
                ),
        );
    }
    col
}

pub(super) fn collapsible_text_block(
    view: &WorkflowMonitorModal,
    key: String,
    heading: &'static str,
    content: &str,
    default_open: bool,
    with_copy: bool,
    cx: &mut Context<WorkflowMonitorModal>,
) -> AnyElement {
    let toggled = view.expanded_sections.contains(&key);
    let open = if default_open { !toggled } else { toggled };
    let k_click = key.clone();

    let mut box_col = v_col().w_full().gap(px(4.0)).child(
        h_row()
            .id(SharedString::from(format!("wf-sec-{key}")))
            .w_full()
            .gap(px(4.0))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.toggle_section(k_click.clone(), cx);
            }))
            .child(icon_xs(if open {
                UiIcon::ChevronDown
            } else {
                UiIcon::ChevronRight
            }))
            .child(section_heading(heading, cx)),
    );

    if open {
        box_col = box_col.child(payload_block(
            format!("wf-pb-{key}"),
            content,
            PayloadBlockOptions {
                max_height_px: Some(260.0),
                show_copy: with_copy,
                ..Default::default()
            },
            cx,
        ));
    }
    box_col.into_any_element()
}
