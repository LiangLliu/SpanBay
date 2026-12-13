//! Providers, the model catalog and the add-provider sniff dialog.

use super::support::{wait_for_refresh as wait_for, *};

#[gpui_kit::test]
fn providers_gateway_bench_and_handoff(cx: &mut TestAppContext) {
    use crate::views::gateway::{GatewayHandoff, GatewayTab, GatewayView};
    use crate::views::providers::{LeftSelection, ProvidersHandoff, ProvidersView};

    cx.background_executor.allow_parking();
    let rt = Arc::new(DesktopRuntime::open_in_memory().expect("in-memory runtime"));
    let settings = settings_get_impl(rt.state());

    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_global(CoreBridge::new(Arc::clone(&rt)));
        apply_palette(PaletteId::Slate, true, &settings.appearance, cx);
    });

    // A. Dedicated Local Gateway cockpit (6 tabs incl. Client setup and Traffic, handoffs).
    let (gw_view, gw_visual) = cx.add_window_view(GatewayView::new);
    gw_visual.run_until_parked();

    gw_visual.update(|window, cx| {
        for tab in [
            GatewayTab::Overview,
            GatewayTab::Setup,
            GatewayTab::Clients,
            GatewayTab::Rules,
            GatewayTab::Traffic,
            GatewayTab::Access,
        ] {
            gw_view.update(cx, |v, cx| v.set_tab(tab, cx));
            window.refresh();
        }

        // The token created on the setup tab is shown only while that tab is open.
        gw_view.update(cx, |v, cx| {
            v.set_tab(GatewayTab::Setup, cx);
            v.setup.revealed = Some(("cl_setup".to_owned(), "pd_cc_token".to_owned()));
        });
        window.refresh();
        gw_view.update(cx, |v, cx| v.set_tab(GatewayTab::Clients, cx));
        assert!(gw_view.read(cx).setup.revealed.is_none());

        gw_view.update(cx, |v, cx| {
            v.confirm_lan_open = true;
            cx.notify();
        });
        assert!(gw_view.update(cx, |v, cx| v.dismiss_modal_if_open(cx)));
        assert!(!gw_view.read(cx).confirm_lan_open);

        gw_view.update(cx, |v, cx| {
            v.pending_handoff
                .set(Some(GatewayHandoff::OpenUsageGateway));
            cx.notify();
        });
        assert!(matches!(
            gw_view.read(cx).take_pending_handoff(),
            Some(GatewayHandoff::OpenUsageGateway)
        ));
    });

    // B. Focused Providers view (empty onboarding hero, Model Test Bench, modal dismissal, handoff).
    let (view, visual) = cx.add_window_view(ProvidersView::new);
    visual.run_until_parked();

    visual.update(|window, cx| {
        assert_eq!(view.read(cx).selection, LeftSelection::Empty);
        window.refresh();

        view.update(cx, |v, cx| {
            v.open_bench(None, Vec::new(), window, cx);
        });
        assert_eq!(view.read(cx).selection, LeftSelection::Bench);
        assert!(view.read(cx).bench_view.is_some());
        window.refresh();

        view.update(cx, |v, cx| {
            v.adding_key_open = true;
            cx.notify();
        });
        assert!(view.update(cx, |v, cx| v.dismiss_modal_if_open(cx)));
        assert!(!view.read(cx).adding_key_open);

        view.update(cx, |v, cx| {
            v.pending_handoff
                .set(Some(ProvidersHandoff::OpenUsageProvider(None)));
            cx.notify();
        });
        assert!(matches!(
            view.read(cx).take_pending_handoff(),
            Some(ProvidersHandoff::OpenUsageProvider(None))
        ));
    });

    rt.shutdown_blocking();
}

#[gpui_kit::test]
fn catalog_two_tabs_and_provider_pricing_lifecycle(cx: &mut TestAppContext) {
    use spanbay_desktop::core::app::{llm_model_save_impl, llm_provider_save_impl};
    use spanbay_desktop::core::llm::wire::{AuthStyle, Protocol, ProviderEndpoint};
    use spanbay_desktop::core::llm::{
        providers::Provider,
        records::{ModelSource, ProviderModel},
    };
    use spanbay_desktop::state::models_settings::{ModelsScope, UnlistedPriceFilter};

    use crate::views::providers::{ProviderTab, ProvidersView};
    use crate::views::settings::catalog::CatalogSettingsView;

    let rt = open_runtime(cx);

    // Fresh databases start with an empty model catalog (no bundled snapshot); simulate a
    // completed models.dev sync so catalog matching and provider pricing basis can be tested.
    {
        use spanbay_desktop::core::app::llm_model_catalog_status_impl;
        use spanbay_desktop::core::llm::catalog;
        use spanbay_desktop::core::model::model_catalog::ModelRecord;

        let initial = llm_model_catalog_status_impl(rt.state()).expect("initial status");
        assert_eq!(
            (initial.entry_count, initial.last_success_ms),
            (0, None),
            "fresh catalog must start empty without a bundled snapshot"
        );
        let synced_rows = vec![ModelRecord {
            family: "openai".to_owned(),
            family_name: "OpenAI".to_owned(),
            model_id: "gpt-4o".to_owned(),
            name: "GPT-4o".to_owned(),
            currency: "USD".to_owned(),
            context_tokens: Some(128_000),
            max_output_tokens: Some(16_384),
            input_per_mtok: Some(2.5),
            output_per_mtok: Some(10.0),
            synced_at_ms: 1_700_000_000_000,
            ..ModelRecord::default()
        }];
        rt.state()
            .db()
            .write(|tx| catalog::apply_sync(tx, &synced_rows, 1_700_000_000_000, 12))
            .expect("seed synced catalog rows");
    }

    let cloud = llm_provider_save_impl(
        rt.state(),
        Provider {
            name: "MyRelay".to_owned(),
            category: "custom".to_owned(),
            base_url: "https://relay.example.com".to_owned(),
            auth: AuthStyle::Bearer,
            endpoints: vec![ProviderEndpoint {
                protocol: Protocol::OpenaiChat,
                path_prefix: "/v1".to_owned(),
                auth: None,
                url_mode: Default::default(),
                enabled: true,
            }],
            ..Provider::default()
        },
    )
    .expect("seed cloud provider");
    let local = llm_provider_save_impl(
        rt.state(),
        Provider {
            name: "Local Ollama".to_owned(),
            category: "local".to_owned(),
            base_url: "http://127.0.0.1:11434".to_owned(),
            auth: AuthStyle::None,
            endpoints: vec![ProviderEndpoint {
                protocol: Protocol::OpenaiChat,
                path_prefix: "/v1".to_owned(),
                auth: None,
                url_mode: Default::default(),
                enabled: true,
            }],
            ..Provider::default()
        },
    )
    .expect("seed local provider");

    for (pid, mid) in [
        (&cloud.id, "gpt-4o"),
        (&cloud.id, "custom/unlisted-alpha"),
        (&cloud.id, "custom/unlisted-beta"),
        (&local.id, "local-free-model"),
    ] {
        llm_model_save_impl(
            rt.state(),
            ProviderModel {
                provider_id: pid.clone(),
                model_id: mid.to_owned(),
                source: ModelSource::Manual,
                enabled: true,
                ..ProviderModel::default()
            },
        )
        .expect("seed model");
    }

    // 1. Settings › Models & Pricing: scope filters, live refresh, and detail routes.
    let (cat_view, cat_visual) = cx.add_window_view(CatalogSettingsView::new);
    assert!(
        wait_for(cat_visual, |cx| {
            let v = cat_view.read(cx);
            v.page.is_some() && v.state.unlisted_cache.total_count() == 2
        }),
        "catalog page and 2 paid unlisted models (excluding local free) must load"
    );

    cat_visual.update(|window, cx| {
        cat_view.update(cx, |v, cx| {
            v.select_scope(ModelsScope::NeedsPricing, window, cx)
        });
        window.refresh();
        assert_eq!(cat_view.read(cx).state.scope, ModelsScope::NeedsPricing);
        cat_view.update(cx, |v, cx| {
            v.state
                .unlisted_cache
                .set_price_filter(UnlistedPriceFilter::Unpriced);
            v.state.unlisted_cache.set_query("alpha");
            cx.notify();
        });
        window.refresh();
        assert_eq!(cat_view.read(cx).state.unlisted_cache.filtered_len(), 1);
        cat_view.update(cx, |v, cx| v.clear_all_filters(window, cx));
        window.refresh();
        assert!(!cat_view.read(cx).state.unlisted_cache.has_active_filters());
        cat_view.update(cx, |v, cx| v.select_scope(ModelsScope::InUse, window, cx));
        window.refresh();
    });

    // Cross-view live event sync: saving pricing emits CatalogChanged and refreshes the page.
    {
        use spanbay_desktop::core::app::llm_model_pricing_save_impl;
        use spanbay_desktop::core::model::model_catalog::{ModelPricing, PricingMode};

        let mut direct = ModelPricing::dynamic(&cloud.id, "custom/unlisted-alpha");
        direct.mode = PricingMode::Custom;
        direct.input_per_mtok = Some(1.25);
        direct.output_per_mtok = Some(3.75);
        llm_model_pricing_save_impl(rt.state(), direct).expect("save direct unlisted price");
    }
    assert!(
        wait_for(cat_visual, |cx| {
            cat_view
                .read(cx)
                .state
                .unlisted_cache
                .find(&cloud.id, "custom/unlisted-alpha")
                .is_some_and(|u| u.effective.is_some())
        }),
        "CatalogSettingsView must live-refresh on LlmEvent::CatalogChanged"
    );

    // 1b. Detail route: global default pricing and per-provider overrides are independent.
    {
        use spanbay_desktop::core::app::{
            llm_model_price_detail_impl, llm_model_pricing_save_impl,
        };
        use spanbay_desktop::core::model::model_catalog::{ModelPricing, PricingMode};

        let mut global_p = ModelPricing::dynamic("", "gpt-4o");
        global_p.mode = PricingMode::Custom;
        global_p.input_per_mtok = Some(4.0);
        global_p.output_per_mtok = Some(12.0);
        llm_model_pricing_save_impl(rt.state(), global_p).expect("save global gpt-4o");
        let mut prov_p = ModelPricing::dynamic(&cloud.id, "gpt-4o");
        prov_p.mode = PricingMode::Custom;
        prov_p.input_per_mtok = Some(9.0);
        prov_p.output_per_mtok = Some(27.0);
        llm_model_pricing_save_impl(rt.state(), prov_p).expect("save provider gpt-4o");

        assert!(
            wait_for(cat_visual, |cx| {
                cat_view.read(cx).page.as_ref().is_some_and(|p| {
                    p.rows
                        .iter()
                        .any(|r| r.model_id == "gpt-4o" && r.pricing.input_per_mtok == Some(4.0))
                })
            }),
            "list row must show the global default price"
        );
        let gpt_row = cat_visual.update(|_, cx| {
            cat_view
                .read(cx)
                .page
                .as_ref()
                .expect("catalog page")
                .rows
                .iter()
                .find(|r| r.model_id == "gpt-4o")
                .cloned()
                .expect("gpt-4o row")
        });
        cat_visual.update(|window, cx| {
            cat_view.update(cx, |v, cx| {
                v.open_catalog_model_detail(&gpt_row, window, cx)
            });
            window.refresh();
        });
        assert!(
            wait_for(cat_visual, |cx| {
                cat_view
                    .read(cx)
                    .detail
                    .as_ref()
                    .is_some_and(|d| d.global.is_some())
            }),
            "catalog detail must load the global pricing row"
        );
        cat_visual.update(|_, cx| {
            assert_eq!(
                cat_view.read(cx).inp_price_in.read(cx).value().as_ref(),
                "4"
            );
        });
        cat_visual.update(|_, cx| cat_view.update(cx, |v, cx| v.restore_default_pricing(cx)));
        assert!(
            wait_for(cat_visual, |cx| {
                cat_view
                    .read(cx)
                    .detail
                    .as_ref()
                    .is_some_and(|d| d.global.is_none())
            }),
            "restore default pricing must remove only the global row"
        );
        let detail_after = rt
            .tokio_handle()
            .block_on(llm_model_price_detail_impl(
                rt.state(),
                gpt_row.model_key.clone(),
            ))
            .expect("detail after reset");
        assert!(
            detail_after
                .providers
                .iter()
                .find(|p| p.provider_id == cloud.id)
                .is_some_and(|p| p.pricing.is_some()),
            "provider override must survive a global default reset"
        );
        cat_visual.update(|window, cx| {
            cat_view.update(cx, |v, cx| {
                v.confirm_delete_user_model = true;
                cx.notify();
            });
            window.refresh();
            assert!(
                cat_view.update(cx, |v, cx| v.dismiss_modal_or_route(cx)),
                "first Esc/Back must close delete confirm modal"
            );
            assert!(!cat_view.read(cx).confirm_delete_user_model);
            assert!(
                cat_view.read(cx).is_sub_route(),
                "closing delete confirm modal must keep the detail route open"
            );
            cat_view.update(cx, |v, cx| {
                v.open_provider_override_editor(cloud.id.clone(), "gpt-4o".into(), window, cx);
            });
            assert_eq!(
                cat_view.read(cx).editing_provider_override,
                Some((cloud.id.clone(), "gpt-4o".into())),
                "provider override editor must be keyed by (provider_id, model_id)"
            );
            cat_view.update(cx, |v, cx| {
                v.open_new_custom(window, cx);
                v.pricing_draft.mode =
                    spanbay_desktop::core::model::model_catalog::PricingMode::Custom;
                v.inp_family
                    .update(cx, |s, cx| s.set_value("custom-co", window, cx));
                v.inp_model_id
                    .update(cx, |s, cx| s.set_value("custom-pro-1", window, cx));
                v.inp_name
                    .update(cx, |s, cx| s.set_value("Custom Pro 1", window, cx));
                v.inp_price_in
                    .update(cx, |s, cx| s.set_value("1.25", window, cx));
                v.inp_price_out
                    .update(cx, |s, cx| s.set_value("5.5", window, cx));
                v.save_new_custom(cx);
            });
        });
        assert!(
            wait_for(cat_visual, |cx| {
                cat_view
                    .read(cx)
                    .detail
                    .as_ref()
                    .and_then(|d| d.row.as_ref())
                    .is_some_and(|r| r.model_id == "custom-pro-1")
            }),
            "new custom model must navigate to its detail route"
        );
        cat_visual.update(|window, cx| {
            window.refresh();
            let v = cat_view.read(cx);
            assert_eq!(
                v.pricing_draft.mode,
                spanbay_desktop::core::model::model_catalog::PricingMode::Custom
            );
            assert_eq!(v.inp_price_in.read(cx).value().as_ref(), "1.25");
            assert_eq!(v.inp_price_out.read(cx).value().as_ref(), "5.5");
            cat_view.update(cx, |v, cx| {
                v.inp_name
                    .update(cx, |s, cx| s.set_value("Custom Pro 1 Renamed", window, cx));
                v.save_custom_specs(cx);
            });
        });
        assert!(
            wait_for(cat_visual, |cx| {
                cat_view
                    .read(cx)
                    .detail
                    .as_ref()
                    .and_then(|d| d.row.as_ref())
                    .is_some_and(|r| {
                        r.name == "Custom Pro 1 Renamed"
                            && r.input_per_mtok == Some(1.25)
                            && r.output_per_mtok == Some(5.5)
                    })
            }),
            "saving custom model specs must preserve its custom token rates"
        );
        cat_visual.update(|_, cx| cat_view.update(cx, |v, cx| v.delete_user_model(cx)));
        assert!(
            wait_for(cat_visual, |cx| !cat_view.read(cx).is_sub_route()),
            "deleting custom model must return to list route"
        );
    }

    // 2. Providers › Config & Models: catalog pricing basis + relay multiplier persistence.
    let (prov_view, prov_visual) = cx.add_window_view(ProvidersView::new);
    assert!(
        wait_for(prov_visual, |cx| {
            let v = prov_view.read(cx);
            v.providers.len() == 2
                && !v.catalog_families.is_empty()
                && v.pricing_of(&cloud.id).is_some()
        }),
        "providers view must load providers, catalog families, and provider pricing"
    );

    let sample_family =
        prov_visual.update(|_window, cx| prov_view.read(cx).catalog_families[0].id.clone());

    prov_visual.update(|window, cx| {
        prov_view.update(cx, |v, cx| {
            v.select_provider(cloud.id.clone(), window, cx);
            v.provider_tab = ProviderTab::Models;
            cx.notify();
        });
        window.refresh();
        prov_view.update(cx, |v, cx| {
            v.provider_tab = ProviderTab::Config;
            cx.notify();
        });
        window.refresh();

        let cfg = prov_view
            .read(cx)
            .config_form
            .clone()
            .expect("config form mounted");
        cfg.update(cx, |f, cx| {
            f.save_catalog_basis(Some(sample_family.clone()), cx);
        });
    });

    assert!(
        wait_for(prov_visual, |cx| {
            prov_view
                .read(cx)
                .pricing_of(&cloud.id)
                .and_then(|pv| pv.catalog_family.as_deref())
                == Some(sample_family.as_str())
        }),
        "provider catalog pricing basis must persist from Provider › Config"
    );

    prov_visual.update(|window, cx| {
        let cfg = prov_view
            .read(cx)
            .config_form
            .clone()
            .expect("config form mounted");
        cfg.update(cx, |f, cx| {
            // Simulate an unrelated unsaved edit in another Config card: applying relay
            // pricing alone must neither commit it to disk nor wipe it from the open form.
            f.view.provider.balance_off = true;
            f.relay_mult_input
                .update(cx, |i, cx| i.set_value("0.5", window, cx));
            f.relay_currency = Some("CNY".to_owned());
            f.save_relay_pricing_only(cx);
        });
        window.refresh();
    });

    assert!(
        wait_for(prov_visual, |cx| {
            prov_view
                .read(cx)
                .providers
                .iter()
                .find(|p| p.provider.id == cloud.id)
                .and_then(|p| p.provider.quirks.relay_pricing.as_ref())
                .is_some_and(|rp| {
                    (rp.multiplier - 0.5).abs() < 1e-6 && rp.currency.as_deref() == Some("CNY")
                })
        }),
        "relay pricing multiplier and currency must persist from Provider › Config"
    );
    prov_visual.update(|_, cx| {
        let saved_prov = prov_view
            .read(cx)
            .providers
            .iter()
            .find(|p| p.provider.id == cloud.id)
            .expect("cloud provider");
        assert!(
            !saved_prov.provider.balance_off,
            "save_relay_pricing_only must NOT leak unrelated unsaved toggles to disk"
        );
        let cfg = prov_view
            .read(cx)
            .config_form
            .clone()
            .expect("config form mounted");
        assert!(
            cfg.read(cx).view.provider.balance_off,
            "save_relay_pricing_only must preserve unsaved in-memory form edits"
        );
    });

    // Equivalent float formatting ("0.50" vs saved 0.5) must not report dirty,
    // and currency-only override with empty multiplier must report dirty cleanly.
    prov_visual.update(|window, cx| {
        let cfg = prov_view
            .read(cx)
            .config_form
            .clone()
            .expect("config form mounted");
        cfg.update(cx, |f, cx| {
            f.relay_mult_input
                .update(cx, |i, cx| i.set_value("0.50", window, cx));
            assert!(
                !f.relay_dirty(cx),
                "0.50 equals saved 0.5 and must not leave Apply/Reset stuck visible"
            );
            f.relay_mult_input
                .update(cx, |i, cx| i.set_value("", window, cx));
            assert!(
                f.relay_dirty(cx),
                "empty multiplier with CNY currency (= 1.0 CNY) differs from 0.5 CNY"
            );
        });
    });

    // Cross-view live event sync: saving a per-model override emits CatalogChanged
    // and updates ProvidersView.provider_pricing (which notifies ProviderConfigForm).
    {
        use spanbay_desktop::core::app::llm_model_pricing_save_impl;
        use spanbay_desktop::core::model::model_catalog::{ModelPricing, PricingMode};

        let mut ovr = ModelPricing::dynamic(&cloud.id, "custom/unlisted-beta");
        ovr.mode = PricingMode::Custom;
        ovr.input_per_mtok = Some(2.0);
        ovr.output_per_mtok = Some(6.0);
        llm_model_pricing_save_impl(rt.state(), ovr).expect("save second unlisted override");
    }
    assert!(
        wait_for(prov_visual, |cx| {
            prov_view
                .read(cx)
                .pricing_of(&cloud.id)
                .is_some_and(|pv| pv.overrides >= 2)
        }),
        "ProvidersView and ProviderConfigForm must live-refresh on LlmEvent::CatalogChanged"
    );

    // 2b. Providers balance auto-refresh + Bench concurrency (1..=2) & probe options persistence.
    prov_visual.update(|window, cx| {
        prov_view.update(cx, |v, cx| {
            v.set_balance_refresh_min(15, cx);
            v.open_bench(Some(cloud.id.clone()), Vec::new(), window, cx);
        });
        window.refresh();
    });
    assert!(
        wait_for(prov_visual, |_| {
            settings_get_impl(rt.state())
                .ai
                .providers
                .balance_refresh_min
                == 15
        }),
        "ProvidersView::set_balance_refresh_min must persist balance_refresh_min = 15"
    );
    prov_visual.update(|window, cx| {
        let bench = prov_view
            .read(cx)
            .bench_view
            .clone()
            .expect("bench view mounted");
        assert!(
            (1..=2).contains(&bench.read(cx).concurrency),
            "BenchView concurrency must clamp to honest backend cap 1..=2"
        );
        bench.update(cx, |b, cx| {
            b.set_concurrency(1, cx);
            b.probe_timeout_input
                .update(cx, |i, cx| i.set_value("45", window, cx));
            b.probe_prompt_input
                .update(cx, |i, cx| i.set_value("ping", window, cx));
            assert!(b.save_probe_options(cx));
        });
    });
    assert!(
        wait_for(prov_visual, |_| {
            let p = settings_get_impl(rt.state()).ai.providers;
            p.probe_concurrency == 1 && p.probe_timeout_s == 45 && p.default_test_prompt == "ping"
        }),
        "BenchView concurrency and probe options must persist to ai.providers settings"
    );

    // Local free provider renders the Local · Free pricing card cleanly.
    prov_visual.update(|window, cx| {
        prov_view.update(cx, |v, cx| {
            v.select_provider(local.id.clone(), window, cx);
            v.provider_tab = ProviderTab::Config;
            cx.notify();
        });
        window.refresh();
    });

    rt.shutdown_blocking();
}

#[gpui_kit::test]
fn add_provider_sniff_modal_dialog_lifecycle(cx: &mut TestAppContext) {
    use crate::views::providers::ProvidersView;

    let rt = open_runtime(cx);

    let (view, visual) = cx.add_window_view(ProvidersView::new);
    visual.run_until_parked();

    visual.update(|window, cx| {
        // 1. Open Add Provider modal dialog with URL only (no provider name).
        view.update(cx, |v, cx| {
            v.open_sniff_sheet(
                None,
                Some("https://relay.example.com".into()),
                None,
                window,
                cx,
            );
        });
        let modal = view
            .read(cx)
            .sniff_modal
            .clone()
            .expect("Add Provider must open as a centered modal dialog on ProvidersView");
        assert!(
            modal.read(cx).name_input.read(cx).value().trim().is_empty(),
            "provider name starts empty when opened without a preset"
        );

        // Submitting sniff or unverified creation without a provider name must be rejected.
        modal.update(cx, |m, cx| {
            m.start_sniff(window, cx);
        });
        assert_eq!(
            modal.read(cx).step,
            1,
            "must stay on Step 1 when name is empty"
        );
        assert!(
            modal.read(cx).flash.is_some(),
            "missing required name must surface warning flash"
        );

        modal.update(cx, |m, cx| {
            m.flash = None;
            m.create_unverified(cx);
        });
        assert!(
            modal.read(cx).flash.is_some(),
            "unverified creation must also require a non-empty provider name"
        );

        // Entering a custom provider name clears the warning flash.
        let name_input = modal.read(cx).name_input.clone();
        name_input.update(cx, |st, cx| st.set_value("Team Relay", window, cx));
        assert_eq!(name_input.read(cx).value().trim(), "Team Relay");
        redraw(window, cx);

        // Esc / dismiss closes the modal cleanly.
        let dismissed = view.update(cx, |v, cx| v.dismiss_modal_if_open(cx));
        assert!(dismissed);
        assert!(view.read(cx).sniff_modal.is_none());
        redraw(window, cx);
    });

    rt.shutdown_blocking();
}
