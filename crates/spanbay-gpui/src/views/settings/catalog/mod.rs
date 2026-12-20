//! "Models & Pricing" (`SettingsSection::Catalog`) page view & data controller.
//!
//! In-page routes `List` | `Detail` | `NewCustomModel` (no tabs, no slide-over drawer) backed by
//! [`spanbay_desktop::state::models_settings::ModelsSettingsState`]: one sync status bar, one
//! scope filter, one table, and full-page detail forms.

pub mod actions;
mod actions_overrides;
mod actions_save;
mod actions_sync;
pub mod detail;
pub mod detail_pricing;
pub mod detail_providers;
pub mod detail_unlisted;
pub mod filters;
pub mod list;
pub mod new_custom;
pub mod sync_section;

use gpui_kit::{
    AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, Styled as _, Subscription, Task, Window, div, px,
};
use spanbay_desktop::core::llm::events::LlmEvent;
use spanbay_desktop::core::model::events::Sequenced;
use spanbay_desktop::core::model::model_catalog::{
    CatalogKind, CatalogSyncErrorKind, DEFAULT_CURRENCY, ModelCatalogPage, ModelCatalogRow,
    ModelCatalogStatus, ModelCatalogSyncReport, PricingMode,
};
use spanbay_desktop::core::model::settings::Settings;
use spanbay_desktop::core::{app::llm_subscribe, llm::price_book::ModelPriceDetail};
use spanbay_desktop::state::models_settings::{
    CustomModelFormDraft, ModelDetailTarget, ModelsRoute, ModelsScope, ModelsSettingsState,
    PricingFormDraft, UnlistedMappingDraft,
};

use crate::bridge::subscribe_stream_resilient;
use crate::ui::{InputEvent, InputState, Tone, dismissible_banner, palette, to_hsla, v_col};

/// Cross-module handoff target into `Settings › Models & Pricing`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CatalogTab {
    #[default]
    Catalog,
    Unlisted,
}

impl CatalogTab {
    #[must_use]
    pub const fn to_scope(self) -> ModelsScope {
        match self {
            Self::Catalog => ModelsScope::InUse,
            Self::Unlisted => ModelsScope::NeedsPricing,
        }
    }
}

/// Card 2 sub-mode of the unlisted-model detail route.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UnlistedDirectTab {
    #[default]
    ProviderPrice,
    PromoteCustom,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransientSyncError {
    pub kind: Option<CatalogSyncErrorKind>,
    pub http_status: Option<u16>,
    pub raw: String,
    pub is_conflict: bool,
}

pub struct CatalogSettingsView {
    pub state: ModelsSettingsState,
    pub status: Option<ModelCatalogStatus>,
    pub syncing: bool,
    pub sync_cancel_token: Option<String>,
    pub last_sync_report: Option<ModelCatalogSyncReport>,
    pub sync_error: Option<TransientSyncError>,

    pub page: Option<ModelCatalogPage>,
    pub in_use_total: Option<u32>,
    pub loading_page: bool,

    pub search_input: Entity<InputState>,
    pub unlisted_search_input: Entity<InputState>,
    pub alias_search_input: Entity<InputState>,

    pub detail: Option<ModelPriceDetail>,
    pub loading_detail: bool,
    pub saving_detail: bool,
    pub confirm_delete_user_model: bool,
    pub pricing_draft: PricingFormDraft,
    pub custom_draft: CustomModelFormDraft,
    pub unlisted_mapping_draft: UnlistedMappingDraft,
    pub unlisted_direct_tab: UnlistedDirectTab,
    pub alias_candidates: Vec<ModelCatalogRow>,
    pub editing_provider_override: Option<(String, String)>,
    pub provider_override_draft: PricingFormDraft,
    pub(crate) pending_hydrate_inputs: bool,
    pub inp_family: Entity<InputState>,
    pub inp_model_id: Entity<InputState>,
    pub inp_name: Entity<InputState>,
    pub inp_context: Entity<InputState>,
    pub inp_max_output: Entity<InputState>,
    pub inp_price_in: Entity<InputState>,
    pub inp_price_out: Entity<InputState>,
    pub inp_price_cr: Entity<InputState>,
    pub inp_price_cw: Entity<InputState>,
    pub inp_price_reasoning: Entity<InputState>,
    pub inp_price_per_call: Entity<InputState>,
    pub inp_ov_in: Entity<InputState>,
    pub inp_ov_out: Entity<InputState>,
    pub inp_ov_cr: Entity<InputState>,
    pub inp_ov_cw: Entity<InputState>,
    pub inp_ov_reasoning: Entity<InputState>,
    pub inp_ov_per_call: Entity<InputState>,

    pub flash_msg: Option<(Tone, String)>,
    pub(crate) reload_seq: u64,
    pub(crate) page_seq: u64,
    pub(crate) detail_seq: u64,
    pub(crate) alias_seq: u64,
    pub(crate) status_task: Option<Task<()>>,
    pub(crate) in_use_count_task: Option<Task<()>>,
    pub(crate) unlisted_task: Option<Task<()>>,
    pub(crate) page_task: Option<Task<()>>,
    pub(crate) detail_task: Option<Task<()>>,
    pub(crate) alias_task: Option<Task<()>>,
    pub(crate) catalog_debounce_task: Option<Task<()>>,
    pub(crate) unlisted_debounce_task: Option<Task<()>>,
    pub(crate) _subscriptions: Vec<Subscription>,
    pub(crate) pending_tasks: crate::bridge::TaskBag,
    _llm_stream_task: Option<Task<()>>,
}

impl CatalogSettingsView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::new_with_target(None, window, cx)
    }

    pub fn new_with_target(
        initial_target: Option<(CatalogTab, Option<String>)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let s_tr = crate::ui::tr(cx).settings();
        let search_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(s_tr.catalog_search_by_name_id_publisher())
        });
        let unlisted_search_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(s_tr.catalog_unlisted_search_placeholder())
        });
        let alias_search_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(s_tr.catalog_search_by_name_id_publisher())
        });

        let mk = |ph: &'static str, w: &mut Window, cx: &mut Context<Self>| {
            cx.new(|cx| InputState::new(w, cx).placeholder(ph))
        };
        let inp_family = mk("openai", window, cx);
        let inp_model_id = mk("my-model-v1", window, cx);
        let inp_name = mk(s_tr.catalog_ph_model_name(), window, cx);
        let inp_context = mk("128000", window, cx);
        let inp_max_output = mk("16384", window, cx);
        let inp_price_in = mk("0.00", window, cx);
        let inp_price_out = mk("0.00", window, cx);
        let inp_price_cr = mk("", window, cx);
        let inp_price_cw = mk("", window, cx);
        let inp_price_reasoning = mk("", window, cx);
        let inp_price_per_call = mk("0.00", window, cx);
        let inp_ov_in = mk("1.00", window, cx);
        let inp_ov_out = mk("4.00", window, cx);
        let inp_ov_cr = mk("", window, cx);
        let inp_ov_cw = mk("", window, cx);
        let inp_ov_reasoning = mk("", window, cx);
        let inp_ov_per_call = mk("0.00", window, cx);

        let search_sub = cx.subscribe(&search_input, |this, _, ev: &InputEvent, cx| match ev {
            InputEvent::Change => this.on_catalog_search_edited(false, cx),
            InputEvent::PressEnter { .. } => this.on_catalog_search_edited(true, cx),
            _ => {}
        });
        let unlisted_sub =
            cx.subscribe(
                &unlisted_search_input,
                |this, _, ev: &InputEvent, cx| match ev {
                    InputEvent::Change => this.on_unlisted_search_edited(false, cx),
                    InputEvent::PressEnter { .. } => this.on_unlisted_search_edited(true, cx),
                    _ => {}
                },
            );
        let alias_sub = cx.subscribe(&alias_search_input, |this, _, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change | InputEvent::PressEnter { .. }) {
                this.search_alias_candidates(cx);
            }
        });

        let mut view = Self {
            state: ModelsSettingsState::default(),
            status: None,
            syncing: false,
            sync_cancel_token: None,
            last_sync_report: None,
            sync_error: None,
            page: None,
            in_use_total: None,
            loading_page: true,
            search_input,
            unlisted_search_input,
            alias_search_input,
            detail: None,
            loading_detail: false,
            saving_detail: false,
            confirm_delete_user_model: false,
            pricing_draft: PricingFormDraft {
                mode: PricingMode::Dynamic,
                currency: DEFAULT_CURRENCY.into(),
                ..PricingFormDraft::default()
            },
            custom_draft: CustomModelFormDraft {
                kind: CatalogKind::Chat,
                tools: true,
                currency: DEFAULT_CURRENCY.into(),
                ..CustomModelFormDraft::default()
            },
            unlisted_mapping_draft: UnlistedMappingDraft::new("", ""),
            unlisted_direct_tab: UnlistedDirectTab::ProviderPrice,
            alias_candidates: Vec::new(),
            editing_provider_override: None,
            provider_override_draft: PricingFormDraft {
                mode: PricingMode::Custom,
                currency: DEFAULT_CURRENCY.into(),
                ..PricingFormDraft::default()
            },
            pending_hydrate_inputs: false,
            inp_family,
            inp_model_id,
            inp_name,
            inp_context,
            inp_max_output,
            inp_price_in,
            inp_price_out,
            inp_price_cr,
            inp_price_cw,
            inp_price_reasoning,
            inp_price_per_call,
            inp_ov_in,
            inp_ov_out,
            inp_ov_cr,
            inp_ov_cw,
            inp_ov_reasoning,
            inp_ov_per_call,
            flash_msg: None,
            reload_seq: 0,
            page_seq: 0,
            detail_seq: 0,
            alias_seq: 0,
            status_task: None,
            in_use_count_task: None,
            unlisted_task: None,
            page_task: None,
            detail_task: None,
            alias_task: None,
            catalog_debounce_task: None,
            unlisted_debounce_task: None,
            _subscriptions: vec![search_sub, unlisted_sub, alias_sub],
            pending_tasks: crate::bridge::TaskBag::default(),
            _llm_stream_task: None,
        };

        view._llm_stream_task = Some(subscribe_stream_resilient(
            cx,
            "catalog llm",
            16,
            |state, sink| llm_subscribe(state, sink, None),
            |this, batch: Vec<Sequenced<LlmEvent>>, cx| {
                let catalog_changed = batch
                    .iter()
                    .any(|ev| matches!(ev.event, LlmEvent::CatalogChanged | LlmEvent::Gap { .. }));
                if catalog_changed && !this.syncing {
                    this.sync_error = None;
                }
                let relevant = catalog_changed
                    || batch.iter().any(|ev| {
                        matches!(
                            ev.event,
                            LlmEvent::ProvidersChanged | LlmEvent::ModelsChanged { .. }
                        )
                    });
                if relevant {
                    this.reload_all(cx);
                }
            },
            |this, cx| this.reload_all(cx),
        ));

        if let Some((tab, query)) = initial_target {
            view.configure_target(tab, query, window, cx);
        }
        view.reload_all(cx);
        view
    }

    pub fn sync_from_settings(&mut self, settings: &Settings, cx: &mut Context<Self>) {
        if self.status.as_ref().is_some_and(|s| s.auto_sync)
            != settings.ai.providers.catalog_auto_refresh
        {
            self.load_status(cx);
        }
    }

    #[must_use]
    pub const fn is_sub_route(&self) -> bool {
        !matches!(self.state.route, ModelsRoute::List)
    }

    #[must_use]
    pub fn sub_breadcrumb(&self, cx: &gpui_kit::App) -> Option<String> {
        match &self.state.route {
            ModelsRoute::List => None,
            ModelsRoute::NewCustomModel => {
                Some(crate::ui::tr(cx).settings().catalog_add().to_owned())
            }
            ModelsRoute::Detail(ModelDetailTarget::CatalogModel(key)) => {
                let name = self
                    .detail
                    .as_ref()
                    .and_then(|d| d.row.as_ref())
                    .map(|row| {
                        if row.name.trim().is_empty() {
                            row.model_id.clone()
                        } else {
                            row.name.clone()
                        }
                    });
                Some(name.unwrap_or_else(|| key.clone()))
            }
            ModelsRoute::Detail(ModelDetailTarget::UnlistedProviderModel { model_id, .. }) => {
                Some(model_id.clone())
            }
        }
    }

    /// Peels a confirmation, an inline override editor, or a sub-route on Escape / Back.
    pub fn dismiss_modal_or_route(&mut self, cx: &mut Context<Self>) -> bool {
        if self.confirm_delete_user_model {
            self.confirm_delete_user_model = false;
            cx.notify();
            return true;
        }
        if self.editing_provider_override.take().is_some() {
            cx.notify();
            return true;
        }
        if self.state.route != ModelsRoute::List {
            self.back_to_list(cx);
            return true;
        }
        false
    }

    pub(crate) fn set_flash(&mut self, tone: Tone, msg: impl Into<String>, cx: &mut Context<Self>) {
        self.flash_msg = Some((tone, msg.into()));
        cx.notify();
    }
}

impl Render for CatalogSettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.pending_hydrate_inputs {
            self.pending_hydrate_inputs = false;
            self.hydrate_detail_inputs(window, cx);
        }
        let p = palette(cx);
        let mut root = v_col().w_full().gap(px(14.0)).pb(px(24.0));
        if let Some((tone, msg)) = &self.flash_msg {
            root = root.child(dismissible_banner(
                "cat-flash-dismiss",
                *tone,
                msg.clone(),
                cx.listener(|this, _, _, cx| {
                    this.flash_msg = None;
                    cx.notify();
                }),
                cx,
            ));
        }

        let body = match &self.state.route {
            ModelsRoute::List => list::render_list_route(self, cx),
            ModelsRoute::Detail(ModelDetailTarget::CatalogModel(key)) => {
                let key = key.clone();
                detail::render_catalog_detail_route(self, &key, cx)
            }
            ModelsRoute::Detail(ModelDetailTarget::UnlistedProviderModel {
                provider_id,
                model_id,
            }) => {
                let (pid, mid) = (provider_id.clone(), model_id.clone());
                detail_unlisted::render_unlisted_detail_route(self, &pid, &mid, cx)
            }
            ModelsRoute::NewCustomModel => new_custom::render_new_custom_route(self, cx),
        };

        div()
            .id("catalog-settings-root")
            .w_full()
            .bg(to_hsla(p.pane))
            .child(root.child(body))
            .children(detail_unlisted::render_delete_modal(self, window, cx))
    }
}
