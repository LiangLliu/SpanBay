//! Topology, Swimlane, Upstream Dependencies, and Multi-Exit Conditional Branches inspector tab
//! for `FlowsView`.

use gpui_kit::{
    AnyElement, Context, IntoElement, ParentElement as _, SharedString, Styled as _, div, px,
};
use spanbay_desktop::core::model::items::{FlowStep, FlowStepKind};
use spanbay_desktop::i18n::Tr;

use crate::ui::{
    Anchor, Tone, UiIcon, badge, btn_icon, btn_secondary, card, choice_chip, data_row,
    empty_inline, h_row, icon_xs, meta_pill, palette, section_header, segmented_toggle,
    select_dropdown, text_input, to_hsla, v_col,
};

use super::state::FlowsView;

pub fn render_topology_tab(
    view: &FlowsView,
    step: &FlowStep,
    cx: &mut Context<FlowsView>,
) -> AnyElement {
    let p = palette(cx);
    let fl = Tr(view.lang).flows();
    let Some(flow) = &view.draft else {
        return div().into_any_element();
    };

    // 1. Node Archetype / Kind switcher.
    let kinds = [
        (FlowStepKind::Request, fl.kind_request()),
        (FlowStepKind::Condition, fl.kind_condition()),
        (FlowStepKind::Join, fl.kind_join()),
    ];
    let kind_active = kinds
        .iter()
        .position(|(k, _)| *k == step.step_kind)
        .unwrap_or(0);
    let kind_labels = [kinds[0].1, kinds[1].1, kinds[2].1];
    let ent_sk = cx.entity().clone();
    let kind_row = segmented_toggle(
        "flow-skind",
        &kind_labels,
        kind_active,
        move |idx, _, cx| {
            let k = match idx {
                1 => FlowStepKind::Condition,
                2 => FlowStepKind::Join,
                _ => FlowStepKind::Request,
            };
            ent_sk.update(cx, |this, cx| this.set_selected_step_kind(k, cx));
        },
        cx,
    );

    let sid_fork = step.id.clone();
    let kind_card = card(cx)
        .p(px(12.0))
        .gap(px(8.0))
        .child(section_header(fl.topo_node_kind(), None, cx))
        .child(
            h_row()
                .w_full()
                .justify_between()
                .gap(px(8.0))
                .flex_wrap()
                .child(kind_row)
                .child(
                    btn_secondary("flow-topo-fork", fl.graph_add_parallel())
                        .icon(icon_xs(UiIcon::Branch))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.add_parallel_sibling(&sid_fork, cx);
                        })),
                ),
        );

    // 2. Swimlane assignment.
    let mut lane_opts: Vec<(SharedString, Option<String>)> =
        vec![(SharedString::from(fl.topo_lane_none()), None)];
    for lane in &flow.options.lanes {
        lane_opts.push((
            SharedString::from(lane.title.clone()),
            Some(lane.id.clone()),
        ));
    }
    let lane_cur_lbl = step
        .lane
        .as_deref()
        .and_then(|lid| {
            flow.options
                .lanes
                .iter()
                .find(|l| l.id == lid)
                .map(|l| l.title.clone())
        })
        .unwrap_or_else(|| fl.topo_lane_none().to_owned());
    let ent_lane = cx.entity().clone();
    let lane_row = h_row().child(
        select_dropdown(
            "flow-lane-pick",
            lane_cur_lbl,
            step.lane.is_some(),
            200.0,
            lane_opts,
            step.lane.clone(),
            move |lid, _, cx| {
                ent_lane.update(cx, |this, cx| this.set_selected_step_lane(lid, cx));
            },
            cx,
        )
        .anchor(Anchor::TopLeft),
    );
    let lane_card = card(cx)
        .p(px(12.0))
        .gap(px(8.0))
        .child(section_header(fl.topo_lane_heading(), None, cx))
        .child(lane_row)
        .children(flow.options.lanes.is_empty().then(|| {
            div()
                .text_xs()
                .text_color(to_hsla(p.muted))
                .child(fl.topo_lane_hint())
        }));

    // 3. Upstream dependencies (`depends_on`) multi-select chips (cycle-guarded).
    let mut deps_row = h_row().gap(px(5.0)).flex_wrap();
    let other_steps: Vec<&FlowStep> = flow.steps.iter().filter(|s| s.id != step.id).collect();
    if other_steps.is_empty() {
        deps_row = deps_row.child(
            div()
                .text_xs()
                .text_color(to_hsla(p.muted))
                .child(fl.topo_no_other_steps()),
        );
    } else {
        for other in &other_steps {
            let oid = other.id.clone();
            let active = step.depends_on.iter().any(|d| d == &other.id);
            deps_row = deps_row.child(
                choice_chip(
                    SharedString::from(format!("flow-dep-{}", other.id)),
                    format!("#{} {}", other.position + 1, other.name),
                    active,
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.toggle_selected_step_dependency(oid.clone(), cx);
                })),
            );
        }
    }
    let deps_card = card(cx)
        .p(px(12.0))
        .gap(px(8.0))
        .child(section_header(fl.topo_depends_on(), None, cx))
        .child(
            div()
                .text_xs()
                .text_color(to_hsla(p.muted))
                .child(fl.topo_depends_on_hint()),
        )
        .child(deps_row);

    let mut root = v_col()
        .w_full()
        .gap(px(10.0))
        .child(kind_card)
        .child(lane_card)
        .child(deps_card);

    // 4. Conditional multi-exit branches editor (visible when `FlowStepKind::Condition`).
    if step.step_kind == FlowStepKind::Condition {
        let mut br_card = card(cx).p(px(12.0)).gap(px(8.0)).child(section_header(
            fl.topo_branches_heading(),
            None,
            cx,
        ));
        if step.branches.is_empty() {
            br_card = br_card.child(empty_inline(fl.topo_no_branches(), None, None, cx));
        } else {
            for br in &step.branches {
                let bid_rm = br.id.clone();
                let mut target_chips = h_row().gap(px(4.0)).flex_wrap();
                for other in &other_steps {
                    let bid_t = br.id.clone();
                    let oid = other.id.clone();
                    let linked = br.target_step_ids.iter().any(|t| t == &other.id);
                    target_chips = target_chips.child(
                        choice_chip(
                            SharedString::from(format!("flow-brt-{}-{}", br.id, other.id)),
                            format!("→ #{} {}", other.position + 1, other.name),
                            linked,
                            cx,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.toggle_branch_target(&bid_t, oid.clone(), cx);
                        })),
                    );
                }
                br_card = br_card.child(
                    v_col()
                        .w_full()
                        .gap(px(5.0))
                        .p(px(8.0))
                        .rounded(px(6.0))
                        .bg(to_hsla(p.sunken))
                        .child(
                            data_row(cx)
                                .child(badge(br.label.clone(), Tone::Accent, cx))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_xs()
                                        .text_color(to_hsla(p.ink_2))
                                        .truncate()
                                        .child(if br.expression.trim().is_empty() {
                                            fl.branch_default_else().to_owned()
                                        } else {
                                            br.expression.clone()
                                        }),
                                )
                                .child(meta_pill(format!("→ {}", br.target_step_ids.len()), cx))
                                .child(
                                    btn_icon(
                                        SharedString::from(format!("flow-br-rm-{}", br.id)),
                                        UiIcon::Trash,
                                    )
                                    .on_click(cx.listener(
                                        move |this, _, _, cx| {
                                            this.remove_branch_from_selected(&bid_rm, cx);
                                        },
                                    )),
                                ),
                        )
                        .child(target_chips),
                );
            }
        }
        br_card = br_card.child(
            h_row()
                .w_full()
                .gap(px(6.0))
                .child(
                    div()
                        .w(px(110.0))
                        .child(text_input(&view.branch_label_input)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(text_input(&view.branch_expr_input)),
                )
                .child(btn_secondary("flow-br-add", fl.topo_add_branch()).on_click(
                    cx.listener(|this, _, window, cx| this.add_branch_to_selected(window, cx)),
                )),
        );
        root = root.child(br_card);
    }

    root.into_any_element()
}
