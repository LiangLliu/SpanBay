//! Close/quit and workspace-switch confirmation dialog rendered by [`AppShell`].

use gpui_kit::{
    AnyElement, Context, IntoElement as _, ParentElement as _, SharedString, Styled as _, Window,
    div, px,
};

use crate::ui::{
    DialogFocus, ScrollableElement as _, StatusShape, Tone, btn_danger, btn_primary, btn_secondary,
    h_row, palette, section_heading, status_indicator, to_hsla, toned_modal_dialog, tr, v_col,
};

use super::AppShell;
use super::quit_guard::UnsavedItem;

/// Renders the full-window close/quit confirmation modal when active.
pub fn render_quit_confirm_modal(
    shell: &AppShell,
    window: &Window,
    cx: &mut Context<AppShell>,
) -> Option<AnyElement> {
    let state = shell.quit_confirm.as_ref()?;
    let p = palette(cx);
    let t = tr(cx);
    let sh = t.shell();
    let c = t.common();

    let destructive = state.is_destructive();
    let switching = state.switch_to.is_some();
    let title = if switching {
        sh.switch_ws_title()
    } else if destructive {
        sh.quit_title_danger()
    } else {
        sh.quit_title_services()
    };
    let description = if switching {
        sh.switch_ws_desc()
    } else if destructive {
        sh.quit_desc_danger()
    } else {
        sh.quit_desc_services()
    };

    let mut body = v_col().w_full().gap(px(12.0)).overflow_y_scrollbar().child(
        div()
            .text_xs()
            .text_color(to_hsla(p.ink_2))
            .child(description),
    );

    if !state.unsaved_items.is_empty() {
        let mut unsaved_list = v_col()
            .w_full()
            .gap(px(6.0))
            .p(px(10.0))
            .rounded(px(8.0))
            .bg(to_hsla(p.sunken))
            .border_1()
            .border_color(to_hsla(p.line_strong.composite_over(p.sunken)))
            .child(section_heading(sh.quit_section_unsaved(), cx));

        for item in &state.unsaved_items {
            let label = match item {
                UnsavedItem::Environment(name) => sh.quit_unsaved_env(name),
                UnsavedItem::Globals => sh.quit_unsaved_globals().to_owned(),
                UnsavedItem::ContainerSettings(name) => sh.quit_unsaved_container(name),
                UnsavedItem::Flow(name) => sh.quit_unsaved_flow(name),
                UnsavedItem::MockServer(name) => sh.quit_unsaved_mock(name),
                UnsavedItem::AgentInstructions => sh.quit_unsaved_instructions().to_owned(),
            };
            unsaved_list = unsaved_list.child(
                h_row()
                    .w_full()
                    .gap(px(8.0))
                    .child(status_indicator(StatusShape::Warn, cx))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .text_color(to_hsla(p.ink))
                            .truncate()
                            .child(SharedString::from(label)),
                    ),
            );
        }
        body = body.child(unsaved_list);
    }

    let rw = &state.running_work;
    let mut rows: Vec<(StatusShape, String)> = Vec::new();
    if switching {
        if rw.flow_runs > 0 {
            rows.push((StatusShape::Warn, sh.quit_run_flows(rw.flow_runs)));
        }
        if rw.collection_runs > 0 {
            rows.push((
                StatusShape::Warn,
                sh.quit_run_collections(rw.collection_runs),
            ));
        }
    } else if rw.any() {
        if rw.agent_runs > 0 {
            rows.push((StatusShape::Bad, sh.quit_run_agent(rw.agent_runs)));
        }
        if rw.subagents > 0 {
            rows.push((StatusShape::Bad, sh.quit_run_subagents(rw.subagents)));
        }
        if rw.background_processes > 0 {
            rows.push((
                StatusShape::Bad,
                sh.quit_run_bg_procs(rw.background_processes),
            ));
        }
        if rw.flow_runs > 0 {
            rows.push((StatusShape::Warn, sh.quit_run_flows(rw.flow_runs)));
        }
        if rw.collection_runs > 0 {
            rows.push((
                StatusShape::Warn,
                sh.quit_run_collections(rw.collection_runs),
            ));
        }
        if rw.bench_runs > 0 {
            rows.push((StatusShape::Warn, sh.quit_run_bench(rw.bench_runs)));
        }
        if rw.gateway_running {
            let label = match state.gateway_port {
                Some(port) => sh.quit_svc_gateway(port),
                None => sh.quit_svc_gateway_no_port().to_owned(),
            };
            rows.push((StatusShape::Live, label));
        }
        if rw.mock_servers > 0 {
            rows.push((StatusShape::Live, sh.quit_svc_mocks(rw.mock_servers)));
        }
        if rw.mcp_servers > 0 {
            rows.push((StatusShape::Live, sh.quit_svc_mcp(rw.mcp_servers)));
        }
    }

    if !rows.is_empty() {
        let mut running_list = v_col()
            .w_full()
            .gap(px(6.0))
            .p(px(10.0))
            .rounded(px(8.0))
            .bg(to_hsla(p.sunken))
            .border_1()
            .border_color(to_hsla(p.line_strong.composite_over(p.sunken)))
            .child(section_heading(sh.quit_section_running(), cx));

        for (shape, label) in rows {
            running_list = running_list.child(
                h_row()
                    .w_full()
                    .gap(px(8.0))
                    .child(status_indicator(shape, cx))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .text_color(to_hsla(p.ink))
                            .truncate()
                            .child(SharedString::from(label)),
                    ),
            );
        }
        body = body.child(running_list);
    }

    let confirm_btn = if switching {
        btn_danger("quit-confirm-ok", sh.switch_ws_btn())
    } else if destructive {
        btn_danger("quit-confirm-ok", sh.quit_btn_stop_quit())
    } else {
        btn_primary("quit-confirm-ok", sh.quit_btn_quit_services())
    }
    .on_click(cx.listener(|this, _, window, cx| this.confirm_guard_dialog(window, cx)));

    let footer = h_row()
        .gap(px(8.0))
        .child(
            btn_secondary("quit-confirm-cancel", c.cancel()).on_click(cx.listener(
                |this, _, _, cx| {
                    this.dismiss_quit_confirm(cx);
                },
            )),
        )
        .child(confirm_btn)
        .into_any_element();

    let ent = cx.entity().clone();
    Some(toned_modal_dialog(
        "quit-confirm-dialog",
        title,
        destructive.then_some(Tone::Danger),
        if destructive {
            DialogFocus::Cancel
        } else {
            DialogFocus::Primary
        },
        460.0,
        body.into_any_element(),
        footer,
        window,
        cx,
        move |_, _, cx| {
            ent.update(cx, |this, cx| {
                this.dismiss_quit_confirm(cx);
            });
        },
    ))
}
