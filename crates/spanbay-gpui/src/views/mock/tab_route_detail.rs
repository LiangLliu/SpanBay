//! Response branches editor for HTTP mock routes: status, fault, body/file/SSE, and callbacks.

use gpui_kit::{
    AnyElement, Context, IntoElement, ParentElement as _, SharedString, Styled as _, div, px,
};
use spanbay_desktop::core::model::items::{
    MockBodySource, MockFault, MockRoute, MockServer, MockStream, MockStreamEnd, MockStreamEvent,
};
use spanbay_desktop::services::{FilePickerSpec, HostDialog as _, RfdDialog};

use crate::ui::{
    Tone, UiIcon, badge, btn_ghost, btn_icon, btn_secondary, card, choice_chip, code_editor,
    data_row, h_row, meta_pill, number_field, palette, section_header, segmented_toggle,
    text_input, to_hsla, v_col,
};

use super::state::MockView;
use super::tab_route_rules::{render_matching_rules, render_resp_headers};

pub fn render_response_branches(
    view: &MockView,
    srv: &MockServer,
    route: &MockRoute,
    cx: &mut Context<MockView>,
) -> AnyElement {
    let mk = crate::ui::Tr(view.lang).mock();
    let p = palette(cx);

    let mut branch_strip = h_row().gap(px(6.0)).flex_wrap();
    for resp in &route.responses {
        let rid = resp.id.clone();
        let active = view.selected_response_id.as_deref() == Some(resp.id.as_str());
        let label = if resp.is_default {
            format!("★ {} ({})", resp.status_code, resp.label)
        } else {
            format!("{} ({})", resp.status_code, resp.label)
        };
        branch_strip = branch_strip.child(
            choice_chip(
                SharedString::from(format!("mock-resp-tab-{}", resp.id)),
                label,
                active,
                cx,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.snapshot_inputs(cx);
                this.selected_response_id = Some(rid.clone());
                this.pending_sync = true;
                cx.notify();
            })),
        );
    }

    let branch_actions = h_row()
        .gap(px(4.0))
        .child(
            btn_secondary("mock-resp-add", mk.tab_route_detail_branch())
                .on_click(cx.listener(|this, _, _, cx| this.add_response(cx))),
        )
        .child(
            btn_ghost("mock-resp-dup", mk.menu_duplicate())
                .on_click(cx.listener(|this, _, _, cx| this.duplicate_selected_response(cx))),
        )
        .into_any_element();

    let mut box_el = card(cx)
        .p(px(14.0))
        .gap(px(12.0))
        .child(section_header(
            mk.tab_route_detail_response_branches(),
            Some(branch_actions),
            cx,
        ))
        .child(branch_strip);

    let Some(resp) = view.selected_response() else {
        return box_el.into_any_element();
    };
    let resp_id = resp.id.clone();
    let can_delete = route.responses.len() > 1;

    // Label, Status, Latency, Default & Delete
    let mut top_fields = h_row()
        .w_full()
        .gap(px(10.0))
        .items_end()
        .child(
            v_col()
                .flex_1()
                .min_w_0()
                .gap(px(4.0))
                .child(
                    div()
                        .text_xs()
                        .text_color(to_hsla(p.muted))
                        .child(mk.tab_route_detail_label()),
                )
                .child(text_input(&view.resp_label_input)),
        )
        .child(
            v_col()
                .w(px(90.0))
                .gap(px(4.0))
                .child(
                    div()
                        .text_xs()
                        .text_color(to_hsla(p.muted))
                        .child(mk.response_status()),
                )
                .child(number_field(&view.resp_status_input, None, 86.0, cx)),
        )
        .child(
            v_col()
                .w(px(120.0))
                .gap(px(4.0))
                .child(
                    div()
                        .text_xs()
                        .text_color(to_hsla(p.muted))
                        .child(mk.tab_route_detail_latency()),
                )
                .child(number_field(&view.resp_latency_input, Some("ms"), 86.0, cx)),
        );
    if !resp.is_default {
        let rid_def = resp_id.clone();
        top_fields = top_fields.child(
            btn_ghost("mock-resp-set-def", mk.tab_route_detail_set_default()).on_click(
                cx.listener(move |this, _, _, cx| {
                    if let Some(r) = this.selected_route_mut() {
                        for x in &mut r.responses {
                            x.is_default = x.id == rid_def;
                        }
                        this.dirty = true;
                        cx.notify();
                    }
                }),
            ),
        );
    }
    if can_delete {
        let rid_del = resp_id.clone();
        top_fields = top_fields.child(
            btn_icon("mock-resp-del", UiIcon::Trash)
                .tooltip(mk.tab_route_detail_delete_branch())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.snapshot_inputs(cx);
                    if let Some(r) = this.selected_route_mut() {
                        r.responses.retain(|x| x.id != rid_del);
                        if !r.responses.iter().any(|x| x.is_default)
                            && let Some(first) = r.responses.first_mut()
                        {
                            first.is_default = true;
                        }
                        this.dirty = true;
                        this.pending_sync = true;
                        cx.notify();
                    }
                })),
        );
    }
    box_el = box_el.child(top_fields);

    // Fault simulation + Body mode selectors
    let fault_idx = match resp.fault {
        None => 0,
        Some(MockFault::Hang) => 1,
        Some(MockFault::Drop) => 2,
    };
    let fault_labels = [
        mk.tab_route_detail_none(),
        mk.tab_route_detail_hang(),
        mk.tab_route_detail_drop(),
    ];
    let ent_fault = cx.entity().clone();
    let fault_row = h_row()
        .gap(px(8.0))
        .flex_wrap()
        .child(
            div()
                .text_xs()
                .text_color(to_hsla(p.muted))
                .child(mk.tab_route_detail_fault()),
        )
        .child(segmented_toggle(
            "mock-fault-seg",
            &fault_labels,
            fault_idx,
            move |idx, _, cx| {
                let next = match idx {
                    1 => Some(MockFault::Hang),
                    2 => Some(MockFault::Drop),
                    _ => None,
                };
                ent_fault.update(cx, |this, cx| {
                    if let Some(rp) = this.selected_response_mut() {
                        rp.fault = next;
                        this.dirty = true;
                        cx.notify();
                    }
                });
            },
            cx,
        ));

    let mode_idx = if resp.stream.is_some() {
        3
    } else if resp.body_source == Some(MockBodySource::File) {
        1
    } else if resp.body_source == Some(MockBodySource::Base64) {
        2
    } else {
        0
    };
    let body_mode_labels = [
        mk.tab_route_detail_template(),
        mk.tab_route_detail_file(),
        "Base64",
        mk.tab_route_detail_sse_stream(),
    ];
    let ent_bm = cx.entity().clone();
    let body_mode_row = h_row()
        .gap(px(8.0))
        .flex_wrap()
        .child(
            div()
                .text_xs()
                .text_color(to_hsla(p.muted))
                .child(mk.tab_route_detail_body()),
        )
        .child(segmented_toggle(
            "mock-bm-seg",
            &body_mode_labels,
            mode_idx,
            move |idx, _, cx| {
                ent_bm.update(cx, |this, cx| {
                    this.snapshot_inputs(cx);
                    if let Some(rp) = this.selected_response_mut() {
                        match idx {
                            1 => {
                                rp.body_source = Some(MockBodySource::File);
                                rp.stream = None;
                            }
                            2 => {
                                rp.body_source = Some(MockBodySource::Base64);
                                rp.stream = None;
                            }
                            3 => {
                                rp.body_source = None;
                                if rp.stream.is_none() {
                                    rp.stream = Some(MockStream {
                                        events: vec![MockStreamEvent {
                                            event: "message".into(),
                                            data: "{\"chunk\":1}".into(),
                                        }],
                                        interval_ms: 200,
                                        end: MockStreamEnd::Close,
                                    });
                                }
                            }
                            _ => {
                                rp.body_source = None;
                                rp.stream = None;
                            }
                        }
                        this.dirty = true;
                        this.pending_sync = true;
                        cx.notify();
                    }
                });
            },
            cx,
        ));

    box_el = box_el.child(fault_row).child(body_mode_row);

    // Body content section
    if mode_idx == 1 {
        box_el = box_el.child(
            h_row()
                .w_full()
                .gap(px(8.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(text_input(&view.resp_file_input)),
                )
                .child(
                    btn_secondary("mock-pick-body-file", mk.tab_route_detail_browse()).on_click(
                        cx.listener(|this, _, window, cx| {
                            if let Some(path) = RfdDialog.pick_file(&FilePickerSpec::default()) {
                                let s = path.display().to_string();
                                this.resp_file_input
                                    .update(cx, |inp, cx| inp.set_value(s.clone(), window, cx));
                                if let Some(rp) = this.selected_response_mut() {
                                    rp.body = s;
                                    this.dirty = true;
                                }
                                cx.notify();
                            }
                        }),
                    ),
                ),
        );
    } else if let Some(stream) = &resp.stream {
        box_el = box_el.child(render_sse_editor(view, stream, cx));
    } else {
        let body_val = view.resp_body_editor.read(cx).value().to_string();
        let json_valid =
            mode_idx == 0 && serde_json::from_str::<serde_json::Value>(&body_val).is_ok();
        box_el = box_el.child(
            v_col()
                .w_full()
                .gap(px(4.0))
                .child(
                    h_row()
                        .w_full()
                        .justify_between()
                        .gap(px(6.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(px(11.0))
                                .text_color(to_hsla(p.muted))
                                .truncate()
                                .child(if mode_idx == 2 {
                                    mk.tab_route_detail_base64_encoded_binary_payload()
                                } else {
                                    mk.tab_route_detail_templates()
                                }),
                        )
                        .children((mode_idx == 0 && !body_val.trim().is_empty()).then(|| {
                            badge(
                                if json_valid {
                                    "JSON ✓"
                                } else {
                                    mk.tab_route_detail_template_2()
                                },
                                if json_valid {
                                    Tone::Success
                                } else {
                                    Tone::Neutral
                                },
                                cx,
                            )
                        })),
                )
                .child(
                    div()
                        .w_full()
                        .h(px(180.0))
                        .child(code_editor(&view.resp_body_editor)),
                ),
        );
    }

    // Response Headers
    box_el = box_el.child(render_resp_headers(view, &resp.headers, cx));
    // Matching Rules
    box_el = box_el.child(render_matching_rules(view, resp, cx));
    // Attached Callbacks
    if !srv.callbacks.is_empty() {
        let mut cb_row = h_row().gap(px(6.0)).flex_wrap().child(
            div()
                .text_xs()
                .text_color(to_hsla(p.muted))
                .child(mk.tab_route_detail_callbacks()),
        );
        for cb in &srv.callbacks {
            let cid = cb.id.clone();
            let attached = resp.callback_ids.contains(&cb.id);
            cb_row = cb_row.child(
                choice_chip(
                    SharedString::from(format!("mock-rcb-{}", cb.id)),
                    cb.name.clone(),
                    attached,
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(rp) = this.selected_response_mut() {
                        if let Some(pos) = rp.callback_ids.iter().position(|x| x == &cid) {
                            rp.callback_ids.remove(pos);
                        } else {
                            rp.callback_ids.push(cid.clone());
                        }
                        this.dirty = true;
                        cx.notify();
                    }
                })),
            );
        }
        box_el = box_el.child(cb_row);
    }

    box_el.into_any_element()
}

fn render_sse_editor(
    view: &MockView,
    stream: &MockStream,
    cx: &mut Context<MockView>,
) -> AnyElement {
    let mk = crate::ui::Tr(view.lang).mock();
    let p = palette(cx);
    let mut box_el = v_col()
        .w_full()
        .gap(px(8.0))
        .p(px(10.0))
        .rounded(px(8.0))
        .bg(to_hsla(p.sunken));
    let top = h_row()
        .w_full()
        .justify_between()
        .gap(px(10.0))
        .child(
            h_row()
                .gap(px(8.0))
                .child(
                    div()
                        .text_xs()
                        .text_color(to_hsla(p.muted))
                        .child(mk.tab_route_detail_interval()),
                )
                .child(number_field(
                    &view.stream_interval_input,
                    Some("ms"),
                    76.0,
                    cx,
                )),
        )
        .child({
            let end_idx = match stream.end {
                MockStreamEnd::Close => 0,
                MockStreamEnd::Hang => 1,
                MockStreamEnd::Drop => 2,
            };
            let ent_end = cx.entity().clone();
            segmented_toggle(
                "mock-sse-end-seg",
                &["Close", "Hang", "Drop"],
                end_idx,
                move |idx, _, cx| {
                    let end = match idx {
                        1 => MockStreamEnd::Hang,
                        2 => MockStreamEnd::Drop,
                        _ => MockStreamEnd::Close,
                    };
                    ent_end.update(cx, |this, cx| {
                        if let Some(st) =
                            this.selected_response_mut().and_then(|r| r.stream.as_mut())
                        {
                            st.end = end;
                            this.dirty = true;
                            cx.notify();
                        }
                    });
                },
                cx,
            )
        });
    box_el = box_el.child(top);

    for (idx, ev) in stream.events.iter().enumerate() {
        box_el = box_el.child(
            data_row(cx)
                .child(meta_pill(
                    if ev.event.is_empty() {
                        "message"
                    } else {
                        &ev.event
                    },
                    cx,
                ))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_xs()
                        .text_color(to_hsla(p.ink))
                        .truncate()
                        .child(ev.data.clone()),
                )
                .child(
                    btn_icon(
                        SharedString::from(format!("mock-sse-rm-{idx}")),
                        UiIcon::Trash,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(st) =
                            this.selected_response_mut().and_then(|r| r.stream.as_mut())
                            && idx < st.events.len()
                        {
                            st.events.remove(idx);
                            this.dirty = true;
                            cx.notify();
                        }
                    })),
                ),
        );
    }

    box_el = box_el.child(
        h_row()
            .w_full()
            .gap(px(6.0))
            .child(
                div()
                    .w(px(120.0))
                    .child(text_input(&view.stream_ev_name_input)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(text_input(&view.stream_ev_data_input)),
            )
            .child(
                btn_secondary("mock-sse-add", mk.tab_route_detail_event()).on_click(cx.listener(
                    |this, _, window, cx| {
                        let ev = this.stream_ev_name_input.read(cx).value().to_string();
                        let data = this.stream_ev_data_input.read(cx).value().to_string();
                        if data.trim().is_empty() {
                            return;
                        }
                        if let Some(st) =
                            this.selected_response_mut().and_then(|r| r.stream.as_mut())
                        {
                            st.events.push(MockStreamEvent { event: ev, data });
                            this.dirty = true;
                        }
                        this.stream_ev_name_input
                            .update(cx, |s, cx| s.set_value("", window, cx));
                        this.stream_ev_data_input
                            .update(cx, |s, cx| s.set_value("", window, cx));
                        cx.notify();
                    },
                )),
            ),
    );
    box_el.into_any_element()
}
