//! Inline client policy editor (allow-list, unknown-name mapping, limits) for `GatewayView`.

use gpui_kit::{Context, Div, ParentElement as _, SharedString, Styled as _, div, px};
use spanbay_desktop::core::llm::records::GatewayClient;

use crate::ui::{
    PaginationBar, btn_primary, choice_chip, h_row, number_field, page_slice, pagination_bar,
    palette, to_hsla, toggle_switch, v_col,
};

use super::GatewayView;

pub fn render_client_policy_editor(
    view: &GatewayView,
    client: &GatewayClient,
    cx: &mut Context<GatewayView>,
) -> Div {
    let p = palette(cx);
    let pr = crate::ui::tr(cx).providers();
    let cid = client.id.clone();
    let save_cid = cid.clone();
    let cur_allow_all = client.allow_all;
    let cur_unknown = client.unknown_model_to_default;

    let mut box_el = v_col()
        .gap(px(8.0))
        .p(px(12.0))
        .mx(px(10.0))
        .mb(px(8.0))
        .rounded(px(8.0))
        .bg(to_hsla(p.pane))
        .border_1()
        .border_color(to_hsla(p.line.composite_over(p.pane)))
        .child(
            h_row()
                .gap(px(16.0))
                .flex_wrap()
                .child(
                    h_row()
                        .gap(px(6.0))
                        .child(
                            div()
                                .text_xs()
                                .child(pr.prov_gateway_backups_allow_all_models()),
                        )
                        .child(
                            toggle_switch(
                                SharedString::from(format!("cl-allow-all-{cid}")),
                                cur_allow_all,
                            )
                            .on_click(cx.listener({
                                let cid2 = cid.clone();
                                move |this, _, _, cx| {
                                    this.toggle_client_allow_all(cid2.clone(), cx);
                                }
                            })),
                        ),
                )
                .child(
                    h_row()
                        .gap(px(6.0))
                        .child(
                            div()
                                .text_xs()
                                .child(pr.prov_gateway_backups_map_unknown_bare_models_to()),
                        )
                        .child(
                            toggle_switch(
                                SharedString::from(format!("cl-unknown-{cid}")),
                                cur_unknown,
                            )
                            .on_click(cx.listener({
                                let cid2 = cid.clone();
                                move |this, _, _, cx| {
                                    this.toggle_client_unknown_default(
                                        cid2.clone(),
                                        !cur_unknown,
                                        cx,
                                    );
                                }
                            })),
                        ),
                ),
        );

    if !cur_allow_all {
        const CLIENT_MODELS_PAGE_SIZE: usize = 40;
        let enabled_models: Vec<_> = view.models.iter().filter(|m| m.model.enabled).collect();
        let (page_models, clamped_page, _) = page_slice(
            &enabled_models,
            view.client_models_page,
            CLIENT_MODELS_PAGE_SIZE,
        );
        let mut chips = h_row().gap(px(4.0)).flex_wrap();
        for (i, mv) in page_models.iter().enumerate() {
            let mref = format!("{}/{}", mv.model.provider_id, mv.model.model_id);
            let disp = format!(
                "{}/{}",
                view.provider_name(&mv.model.provider_id),
                mv.model.model_id
            );
            let active = client.allowed_models.contains(&mref);
            let cid_m = cid.clone();
            chips = chips.child(
                choice_chip(
                    SharedString::from(format!("cl-am-{cid}-{clamped_page}-{i}")),
                    disp,
                    active,
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.toggle_client_allowed_model(cid_m.clone(), mref.clone(), cx);
                })),
            );
        }
        let mut section = v_col()
            .gap(px(4.0))
            .child(
                div()
                    .text_xs()
                    .text_color(to_hsla(p.muted))
                    .child(pr.prov_gateway_backups_allowed_models_for_this_client()),
            )
            .child(chips);
        if enabled_models.len() > CLIENT_MODELS_PAGE_SIZE {
            section = section.child(div().pt(px(4.0)).child(pagination_bar(
                PaginationBar {
                    id_prefix: "cl-am-pg",
                    page: clamped_page,
                    page_size: CLIENT_MODELS_PAGE_SIZE,
                    total: enabled_models.len(),
                    page_sizes: &[],
                    loading: false,
                    compact: false,
                },
                |this: &mut GatewayView, next_page, cx| {
                    this.client_models_page = next_page;
                    cx.notify();
                },
                None::<fn(&mut GatewayView, usize, &mut Context<GatewayView>)>,
                cx,
            )));
        }
        box_el = box_el.child(section);
    }

    box_el.child(
        h_row()
            .gap(px(8.0))
            .flex_wrap()
            .child(
                h_row()
                    .gap(px(4.0))
                    .child(div().text_xs().text_color(to_hsla(p.muted)).child("RPM"))
                    .child(number_field(&view.client_rpm_input, None, 104.0, cx)),
            )
            .child(
                h_row()
                    .gap(px(4.0))
                    .child(
                        div()
                            .text_xs()
                            .text_color(to_hsla(p.muted))
                            .child(pr.prov_gateway_backups_max_conc()),
                    )
                    .child(number_field(&view.client_conc_input, None, 104.0, cx)),
            )
            .child(
                btn_primary("cl-save-pol", pr.gwa_gateway_limits_save()).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.save_client_limits(save_cid.clone(), cx);
                    },
                )),
            ),
    )
}
