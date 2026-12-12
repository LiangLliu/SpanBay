//! Gateway › Client setup tab (`GatewayTab::Setup`) matching the `setup` tab of
//! `docs/design/prototype/js/data-subtabs.js`: the gateway parameters (address, protocol entry
//! points, token, model), one segmented switch per client, and copyable blocks the user merges
//! into the tool's own config by hand. SpanBay never reads or writes those files (D-392).

use gpui_kit::{
    AppContext as _, Context, Entity, IntoElement as _, ParentElement as _, SharedString,
    Styled as _, Task, Window, div, px,
};

use spanbay_desktop::core::app::{
    FirstRequest, SnippetClient, SnippetSet, SnippetTone, TOKEN_PLACEHOLDER,
    llm_client_first_request_impl, llm_client_snippets_impl,
    llm_gateway_client_create_for_setup_impl,
};
use spanbay_desktop::services::clipboard;

use super::{GatewayHandoff, GatewayView};
use crate::bridge::spawn_blocking_into;
use crate::ui::{
    Anchor, Disableable as _, ModelPickerChoice, ModelPickerConfig, ModelPickerItem,
    ModelPickerState, PayloadBlockOptions, Tone, UiIcon, alert_banner, badge, btn_ghost, btn_icon,
    btn_primary, btn_secondary, h_row, icon_xs, inline_tag_mono, menu_option, model_picker_popover,
    palette, payload_block, popover, select_pill, setting_row, settings_section, tab_bar_segmented,
    tab_item, to_hsla, v_col,
};

/// What the setup tab shows; the revealed token lives only while the tab is open.
pub struct SetupState {
    pub client: SnippetClient,
    /// The chosen gateway root; `None` is the loopback address.
    pub address: Option<String>,
    /// The chosen model reference; `None` picks the first enabled model.
    pub model: Option<String>,
    /// Claude Code's background model; `None` uses `model`.
    pub fast_model: Option<String>,
    pub snippets: Option<SnippetSet>,
    pub error: Option<String>,
    /// `(client id, token)` of the token created here, spliced into the blocks.
    pub revealed: Option<(String, String)>,
    pub first_request: Option<FirstRequest>,
    pub busy: bool,
    pub fast_picker: Entity<ModelPickerState>,
    task: Option<Task<()>>,
}

impl SetupState {
    pub fn new(window: &mut Window, cx: &mut Context<GatewayView>) -> Self {
        Self {
            client: SnippetClient::ClaudeCode,
            address: None,
            model: None,
            fast_model: None,
            snippets: None,
            error: None,
            revealed: None,
            first_request: None,
            busy: false,
            fast_picker: cx.new(|cx| ModelPickerState::new(window, cx)),
            task: None,
        }
    }
}

impl GatewayView {
    fn loopback_root(&self) -> String {
        let port = self
            .overview
            .as_ref()
            .map(|o| o.status.port)
            .filter(|&p| p > 0)
            .unwrap_or(self.gateway_settings.port);
        format!("http://127.0.0.1:{port}")
    }

    /// The roots a client may use: loopback, then the LAN addresses while LAN serving is on,
    /// then the extra allowed hosts (containers, tunnels).
    fn setup_addresses(&self) -> Vec<String> {
        let loopback = self.loopback_root();
        let port = loopback.rsplit(':').next().unwrap_or_default().to_owned();
        let mut out = vec![loopback];
        if let Some(ov) = &self.overview {
            for host in ov.hosts.lan.iter().map(|a| &a.host).chain(&ov.hosts.extra) {
                let root = format!("http://{host}:{port}");
                if !out.contains(&root) {
                    out.push(root);
                }
            }
        }
        out
    }

    fn setup_address(&self) -> String {
        self.setup
            .address
            .clone()
            .filter(|a| self.setup_addresses().contains(a))
            .unwrap_or_else(|| self.loopback_root())
    }

    fn setup_models(&self) -> Vec<ModelPickerItem> {
        self.models
            .iter()
            .filter(|m| m.model.enabled)
            .map(|m| {
                ModelPickerItem::from_provider_model_view(
                    &self.provider_name(&m.model.provider_id),
                    m,
                )
            })
            .collect()
    }

    /// Re-renders the blocks for the current client, address and models.
    pub fn refresh_setup(&mut self, cx: &mut Context<Self>) {
        if self.setup.model.is_none() {
            self.setup.model = self.setup_models().first().map(|m| m.id.clone());
        }
        let (client, address) = (self.setup.client, self.setup_address());
        let (model, fast) = (self.setup.model.clone(), self.setup.fast_model.clone());
        self.setup.task = Some(spawn_blocking_into(
            cx,
            move |state| {
                llm_client_snippets_impl(state, client, &address, model.as_deref(), fast.as_deref())
            },
            |this, res, cx| {
                match res {
                    Ok(set) => {
                        this.setup.snippets = Some(set);
                        this.setup.error = None;
                    }
                    Err(err) => {
                        this.setup.snippets = None;
                        this.setup.error = Some(err.message().to_owned());
                    }
                }
                cx.notify();
            },
        ));
    }

    /// Forgets the token created on this tab (called when the tab is left).
    pub fn clear_setup_token(&mut self) {
        self.setup.revealed = None;
        self.setup.first_request = None;
    }

    fn create_setup_token(&mut self, cx: &mut Context<Self>) {
        if self.setup.busy {
            return;
        }
        self.setup.busy = true;
        let name = match self.setup.client {
            SnippetClient::GenericEnv => {
                crate::ui::tr(cx).providers().prov_gateway_setup_env_vars()
            }
            other => other.display_name(),
        };
        let model = self.setup.model.clone();
        self.track_blocking(
            cx,
            move |state| llm_gateway_client_create_for_setup_impl(state, name, model.as_deref()),
            |this, res, cx| {
                this.setup.busy = false;
                match res {
                    Ok(created) => {
                        this.setup.revealed = Some((created.client.id, created.token));
                        this.setup.first_request = None;
                        this.reload_all(cx);
                    }
                    Err(err) => this.status_msg = Some((Tone::Danger, err.message().to_owned())),
                }
                cx.notify();
            },
        );
    }

    /// Re-reads the first request of the token created here (on each gateway log batch).
    pub fn refresh_setup_first_request(&mut self, cx: &mut Context<Self>) {
        let Some((cid, _)) = self.setup.revealed.clone() else {
            return;
        };
        self.track_blocking(
            cx,
            move |state| llm_client_first_request_impl(state, &cid).ok().flatten(),
            |this, seen, cx| {
                if this.setup.revealed.is_some() {
                    this.setup.first_request = seen;
                    cx.notify();
                }
            },
        );
    }

    fn copy_text(&mut self, text: &str, cx: &mut Context<Self>) {
        self.status_msg = Some(match clipboard::set_text(text) {
            Ok(()) => (
                Tone::Success,
                crate::ui::tr(cx)
                    .providers()
                    .prov_gateway_setup_copied()
                    .into(),
            ),
            Err(e) => (Tone::Danger, e.message().to_owned()),
        });
        cx.notify();
    }
}

fn client_label(client: SnippetClient, cx: &Context<GatewayView>) -> &'static str {
    match client {
        SnippetClient::GenericEnv => crate::ui::tr(cx).providers().prov_gateway_setup_env_vars(),
        other => other.display_name(),
    }
}

fn mono_value(text: impl Into<SharedString>, cx: &Context<GatewayView>) -> gpui_kit::Div {
    let p = palette(cx);
    div()
        .px(px(8.0))
        .py(px(4.0))
        .rounded(px(6.0))
        .bg(to_hsla(p.sunken))
        .text_xs()
        .text_color(to_hsla(p.ink))
        .truncate()
        .child(text.into())
}

fn model_picker(
    view: &GatewayView,
    id: &'static str,
    current: Option<&str>,
    state: &Entity<ModelPickerState>,
    fast: bool,
    cx: &mut Context<GatewayView>,
) -> gpui_kit::AnyElement {
    let pr = crate::ui::tr(cx).providers();
    let items = view.setup_models();
    let label = current.map_or_else(
        || pr.prov_gateway_setup_pick_model().to_owned(),
        |id| {
            items
                .iter()
                .find(|m| m.id == id)
                .map_or_else(|| id.to_owned(), ModelPickerItem::display_label)
        },
    );
    let mut cfg = ModelPickerConfig::new(SharedString::from(format!("{id}-pop")), items);
    cfg.active_id = current.map(str::to_owned);
    cfg.empty_message = Some(pr.prov_gateway_setup_no_models().into());
    let ent = cx.entity().clone();
    model_picker_popover(
        cfg,
        select_pill(id, label, current.is_some(), cx),
        state,
        move |choice, _, cx| {
            if let ModelPickerChoice::Model(item) = choice {
                ent.update(cx, |this, cx| {
                    if fast {
                        this.setup.fast_model = Some(item.id);
                    } else {
                        this.setup.model = Some(item.id);
                    }
                    this.refresh_setup(cx);
                });
            }
        },
        cx,
    )
    .into_any_element()
}

fn render_params(
    view: &GatewayView,
    address: &str,
    cx: &mut Context<GatewayView>,
) -> gpui_kit::Div {
    let pr = crate::ui::tr(cx).providers();
    let ent = cx.entity().clone();
    let addresses = view.setup_addresses();
    let current = address.to_owned();
    let address_pick = popover("gw-setup-addr-pop")
        .anchor(Anchor::TopRight)
        .trigger(select_pill("gw-setup-addr", address.to_owned(), true, cx))
        .content(move |_, _, pop_cx| {
            let mut col = v_col().w(px(280.0)).gap(px(2.0)).p(px(4.0));
            for (i, root) in addresses.iter().enumerate() {
                let (e, ph, pick) = (ent.clone(), pop_cx.entity().clone(), root.clone());
                col = col.child(
                    menu_option(
                        ("gw-setup-addr-opt", i),
                        *root == current,
                        pop_cx,
                        move |_, window, cx| {
                            e.update(cx, |this, cx| {
                                this.setup.address = Some(pick.clone());
                                this.refresh_setup(cx);
                            });
                            ph.update(cx, |s, cx| s.dismiss(window, cx));
                        },
                    )
                    .child(div().text_xs().child(SharedString::from(root.clone()))),
                );
            }
            col
        });

    let loopback = view.loopback_root();
    let mut endpoints = v_col().gap(px(4.0)).items_end();
    for (i, row) in view.overview.iter().flat_map(|o| &o.base_urls).enumerate() {
        let url = row.url.replacen(&loopback, address, 1);
        let copy = url.clone();
        endpoints = endpoints.child(
            h_row()
                .gap(px(6.0))
                .child(inline_tag_mono(row.family.clone(), Tone::Neutral, cx))
                .child(mono_value(url, cx))
                .child(
                    btn_icon(("gw-setup-ep", i), UiIcon::Copy)
                        .on_click(cx.listener(move |this, _, _, cx| this.copy_text(&copy, cx))),
                ),
        );
    }

    let token_ctl = match &view.setup.revealed {
        Some((_, token)) => {
            let copy = token.clone();
            h_row()
                .gap(px(6.0))
                .child(mono_value(token.clone(), cx))
                .child(
                    btn_icon("gw-setup-tok-copy", UiIcon::Copy)
                        .on_click(cx.listener(move |this, _, _, cx| this.copy_text(&copy, cx))),
                )
        }
        None => h_row()
            .gap(px(6.0))
            .child(mono_value(TOKEN_PLACEHOLDER, cx))
            .child(
                btn_secondary("gw-setup-tok-new", pr.prov_gateway_setup_token_create())
                    .icon(icon_xs(UiIcon::Key))
                    .disabled(view.setup.busy)
                    .on_click(cx.listener(|this, _, _, cx| this.create_setup_token(cx))),
            ),
    };

    let mut rows = v_col()
        .child(setting_row(
            pr.prov_gateway_setup_address(),
            None,
            Some(pr.prov_gateway_setup_address_desc().into()),
            address_pick,
            cx,
        ))
        .child(setting_row(
            pr.prov_gateway_setup_endpoints(),
            None,
            Some(pr.prov_gateway_setup_endpoints_desc().into()),
            endpoints,
            cx,
        ))
        .child(setting_row(
            pr.prov_gateway_setup_token(),
            None,
            Some(pr.prov_gateway_setup_token_desc().into()),
            token_ctl,
            cx,
        ))
        .child(setting_row(
            pr.prov_gateway_setup_model(),
            None,
            Some(pr.prov_gateway_setup_model_desc().into()),
            model_picker(
                view,
                "gw-setup-model",
                view.setup.model.as_deref(),
                &view.model_picker,
                false,
                cx,
            ),
            cx,
        ));
    if view.setup.client == SnippetClient::ClaudeCode {
        rows = rows.child(setting_row(
            pr.prov_gateway_setup_fast_model(),
            None,
            Some(pr.prov_gateway_setup_fast_model_desc().into()),
            model_picker(
                view,
                "gw-setup-fast",
                view.setup.fast_model.as_deref(),
                &view.setup.fast_picker,
                true,
                cx,
            ),
            cx,
        ));
    }
    settings_section(pr.prov_gateway_setup_params(), None, rows, cx)
}

/// The banners of the states that stop a client from working.
fn render_states(view: &GatewayView, cx: &mut Context<GatewayView>) -> gpui_kit::Div {
    let pr = crate::ui::tr(cx).providers();
    let mut col = v_col().gap(px(8.0));
    if !view.overview.as_ref().is_some_and(|o| o.status.running) {
        col = col.child(alert_banner(
            Tone::Warning,
            pr.prov_gateway_setup_gateway_stopped(),
            Some(
                btn_primary("gw-setup-start", pr.prov_gateway_start_gateway())
                    .on_click(cx.listener(|this, _, _, cx| this.gateway_action("start", cx)))
                    .into_any_element(),
            ),
            cx,
        ));
    }
    if !view.gateway_settings.require_token {
        col = col.child(alert_banner(
            Tone::Neutral,
            pr.prov_gateway_setup_token_optional(),
            None,
            cx,
        ));
    } else if view.setup.revealed.is_none() && !view.gateway_clients.iter().any(|c| c.is_active()) {
        col = col.child(alert_banner(
            Tone::Warning,
            pr.prov_gateway_setup_no_token(),
            Some(
                btn_secondary("gw-setup-tok-banner", pr.prov_gateway_setup_token_create())
                    .disabled(view.setup.busy)
                    .on_click(cx.listener(|this, _, _, cx| this.create_setup_token(cx)))
                    .into_any_element(),
            ),
            cx,
        ));
    }
    if view.setup_models().is_empty() {
        col = col.child(alert_banner(
            Tone::Warning,
            pr.prov_gateway_setup_no_models(),
            Some(
                btn_secondary("gw-setup-providers", pr.prov_gateway_add_provider_btn())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.pending_handoff
                            .set(Some(GatewayHandoff::OpenProviders));
                        cx.notify();
                    }))
                    .into_any_element(),
            ),
            cx,
        ));
    }
    if let Some(err) = &view.setup.error {
        col = col.child(alert_banner(Tone::Danger, err.clone(), None, cx));
    }
    col
}

fn render_first_request(
    view: &GatewayView,
    cx: &mut Context<GatewayView>,
) -> Option<gpui_kit::Div> {
    view.setup.revealed.as_ref()?;
    let pr = crate::ui::tr(cx).providers();
    let (text, tone) = match &view.setup.first_request {
        None => (pr.prov_gateway_setup_waiting().to_owned(), Tone::Accent),
        Some(seen) if (200..300).contains(&seen.status) => {
            (pr.prov_gateway_setup_seen(seen.status), Tone::Success)
        }
        Some(seen) => (pr.prov_gateway_setup_rejected(seen.status), Tone::Danger),
    };
    Some(
        h_row()
            .justify_between()
            .child(badge(text, tone, cx))
            .child(
                btn_ghost("gw-setup-traffic", pr.prov_gateway_overview_view_traffic()).on_click(
                    cx.listener(|this, _, _, cx| this.set_tab(super::GatewayTab::Traffic, cx)),
                ),
            ),
    )
}

fn render_client_body(view: &GatewayView, cx: &mut Context<GatewayView>) -> gpui_kit::Div {
    let pr = crate::ui::tr(cx).providers();
    let mut col = v_col().gap(px(10.0));
    let Some(set) = &view.setup.snippets else {
        return col;
    };
    let manual = if set.files.is_empty() {
        pr.prov_gateway_setup_in_app_hint()
    } else {
        pr.prov_gateway_setup_manual_hint()
    };
    let files = (!set.files.is_empty()).then(|| {
        let mut row = h_row().gap(px(6.0)).flex_wrap();
        for file in &set.files {
            row = row.child(inline_tag_mono(file.clone(), Tone::Neutral, cx));
        }
        row.into_any_element()
    });
    col = col.child(alert_banner(Tone::Accent, manual, files, cx));
    for note in &set.notes {
        let text = match note.code.as_str() {
            "cursor_public_https" => pr.prov_gateway_setup_note_cursor(),
            "generic_docker" => pr.prov_gateway_setup_note_docker(),
            _ => note.text.as_str(),
        };
        let tone = match note.tone {
            SnippetTone::Warn => Tone::Warning,
            SnippetTone::Info => Tone::Neutral,
        };
        col = col.child(alert_banner(tone, text.to_owned(), None, cx));
    }
    let token = view.setup.revealed.as_ref().map(|(_, t)| t.as_str());
    for (i, block) in set.blocks.iter().enumerate() {
        let text = token.map_or_else(
            || block.text.clone(),
            |t| block.text.replace(TOKEN_PLACEHOLDER, t),
        );
        col = col.child(payload_block(
            SharedString::from(format!("gw-setup-block-{i}")),
            &text,
            PayloadBlockOptions {
                title: Some(block.title.as_str()),
                pretty: false,
                max_height_px: Some(320.0),
                ..Default::default()
            },
            cx,
        ));
    }
    col
}

pub fn render_setup_tab(view: &GatewayView, cx: &mut Context<GatewayView>) -> gpui_kit::Div {
    let address = view.setup_address();
    let ent = cx.entity().clone();
    let selected = SnippetClient::ALL
        .iter()
        .position(|c| *c == view.setup.client)
        .unwrap_or(0);
    let mut switch = tab_bar_segmented("gw-setup-clients").selected_index(selected);
    for client in SnippetClient::ALL {
        switch = switch.child(tab_item(client_label(client, cx)));
    }
    let switch = switch.on_click(move |idx, _, cx| {
        let next = SnippetClient::ALL
            .get(*idx)
            .copied()
            .unwrap_or(SnippetClient::ClaudeCode);
        ent.update(cx, |this, cx| {
            this.setup.client = next;
            this.refresh_setup(cx);
        });
    });
    v_col()
        .gap(px(14.0))
        .child(render_states(view, cx))
        .child(render_params(view, &address, cx))
        .child(h_row().w_full().child(switch))
        .child(render_client_body(view, cx))
        .children(render_first_request(view, cx))
}
