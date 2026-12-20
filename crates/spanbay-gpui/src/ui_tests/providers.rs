//! Providers, the model catalog and the add-provider sniff dialog.

use super::support::{wait_for_refresh as wait_for, *};

#[gpui_kit::test]
fn providers_gateway_and_bench(cx: &mut TestAppContext) {
    use crate::views::gateway::{GatewayTab, GatewayView};
    use crate::views::providers::{LeftSelection, ProvidersView};

    let rt = Arc::new(DesktopRuntime::open_in_memory().expect("in-memory runtime"));
    bind_runtime(cx, &rt, true);

    // A. Dedicated Local Gateway cockpit (6 tabs incl. Client setup and Traffic).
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
    });

    // B. Focused Providers view (empty onboarding hero, Model Test Bench, modal dismissal).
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
    });

    rt.shutdown_blocking();
}

#[gpui_kit::test]
fn catalog_two_tabs_and_provider_pricing_lifecycle(cx: &mut TestAppContext) {
    use spanbay_desktop::core::app::llm_model_save;
    use spanbay_desktop::core::llm::records::{ModelSource, ProviderModel};
    use spanbay_desktop::core::llm::wire::AuthStyle;
    use spanbay_desktop::state::models_settings::{ModelsScope, UnlistedPriceFilter};

    use crate::views::providers::{ProviderTab, ProvidersView};
    use crate::views::settings::catalog::CatalogSettingsView;

    let rt = open_runtime(cx);

    // Fresh databases start with an empty model catalog (no bundled snapshot); simulate a
    // completed models.dev sync so catalog matching and provider pricing basis can be tested.
    {
        use spanbay_desktop::core::llm::catalog;
        use spanbay_desktop::core::model::model_catalog::ModelRecord;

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

    let cloud = seed_openai_provider(
        &rt,
        "MyRelay",
        "custom",
        "https://relay.example.com",
        AuthStyle::Bearer,
    );
    let local = seed_openai_provider(
        &rt,
        "Local Ollama",
        "local",
        "http://127.0.0.1:11434",
        AuthStyle::None,
    );

    for (pid, mid) in [
        (&cloud.id, "gpt-4o"),
        (&cloud.id, "custom/unlisted-alpha"),
        (&cloud.id, "custom/unlisted-beta"),
        (&local.id, "local-free-model"),
    ] {
        llm_model_save(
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
        use spanbay_desktop::core::app::llm_model_pricing_save;
        use spanbay_desktop::core::model::model_catalog::{ModelPricing, PricingMode};

        let mut direct = ModelPricing::dynamic(&cloud.id, "custom/unlisted-alpha");
        direct.mode = PricingMode::Custom;
        direct.input_per_mtok = Some(1.25);
        direct.output_per_mtok = Some(3.75);
        llm_model_pricing_save(rt.state(), direct).expect("save direct unlisted price");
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

    // 1b. Detail route: the global default price shows on the list and its detail, and
    //     restoring it removes only the global row from the open detail.
    {
        use spanbay_desktop::core::app::llm_model_pricing_save;
        use spanbay_desktop::core::model::model_catalog::{ModelPricing, PricingMode};

        let mut global_p = ModelPricing::dynamic("", "gpt-4o");
        global_p.mode = PricingMode::Custom;
        global_p.input_per_mtok = Some(4.0);
        global_p.output_per_mtok = Some(12.0);
        llm_model_pricing_save(rt.state(), global_p).expect("save global gpt-4o");
        let mut prov_p = ModelPricing::dynamic(&cloud.id, "gpt-4o");
        prov_p.mode = PricingMode::Custom;
        prov_p.input_per_mtok = Some(9.0);
        prov_p.output_per_mtok = Some(27.0);
        llm_model_pricing_save(rt.state(), prov_p).expect("save provider gpt-4o");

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
        redraw(window, cx);
        prov_view.update(cx, |v, cx| {
            v.provider_tab = ProviderTab::Config;
            cx.notify();
        });
        redraw(window, cx);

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
        use spanbay_desktop::core::app::llm_model_pricing_save;
        use spanbay_desktop::core::model::model_catalog::{ModelPricing, PricingMode};

        let mut ovr = ModelPricing::dynamic(&cloud.id, "custom/unlisted-beta");
        ovr.mode = PricingMode::Custom;
        ovr.input_per_mtok = Some(2.0);
        ovr.output_per_mtok = Some(6.0);
        llm_model_pricing_save(rt.state(), ovr).expect("save second unlisted override");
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
            settings_get(rt.state()).ai.providers.balance_refresh_min == 15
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
            let p = settings_get(rt.state()).ai.providers;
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

#[gpui_kit::test]
fn gateway_restart_failure_surfaces_bench_provider_switch_isolates_and_sniff_emits_single_toast(
    cx: &mut TestAppContext,
) {
    use spanbay_desktop::core::app::{SaveProviderKeyInput, llm_key_save_guarded};
    use spanbay_desktop::core::llm::capabilities::ModelCapabilities;
    use spanbay_desktop::core::llm::probe::ProbeTest;
    use spanbay_desktop::core::llm::sniff::{
        BalanceFinding, EvidenceRefs, IdentityLabel, KeyCheck, KeyCheckStatus, KeyEvidence,
        ModelKind, RouteVerdict, SniffReport, SniffedEndpoint, SniffedModel,
    };
    use spanbay_desktop::core::llm::wire::{AuthStyle, EndpointUrlMode, GatewayFamily, Protocol};
    use spanbay_desktop::core::time;

    use crate::ui::{Tone, take_toasts};
    use crate::views::gateway::GatewayView;
    use crate::views::providers::ProvidersView;

    let temp = tempfile::tempdir().expect("temp dir");
    let rt = open_disk_runtime(cx, &temp.path().join("spanbay.sqlite3"));

    // 1. GatewayView: `patch_gateway_setting(..., true, cx)` surfaces restart failure when port bind fails.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind occupied port");
    let occupied_port = listener.local_addr().expect("local addr").port();

    let (gw_view, gw_vis) = cx.add_window_view(GatewayView::new);
    assert!(wait_for(gw_vis, |cx| gw_view.read(cx).overview.is_some()));
    gw_vis.update(|_, cx| {
        gw_view.update(cx, |v, cx| {
            if let Some(ov) = &mut v.overview {
                ov.status.running = true;
            }
            v.patch_gateway_setting(serde_json::json!({ "port": occupied_port }), true, cx);
        });
    });
    assert!(
        wait_for(gw_vis, |cx| {
            matches!(
                &gw_view.read(cx).status_msg,
                Some((Tone::Danger, msg)) if !msg.is_empty()
            )
        }),
        "gateway restart failure during patch_gateway_setting must surface as Tone::Danger status_msg"
    );
    drop(listener);

    // 2. BenchView: switching provider cancels in-flight probe token, clears state, and isolates
    //    against stale callbacks even when switching A -> B -> A.
    let prov_a = seed_openai_provider(
        &rt,
        "Bench Prov A",
        "custom",
        "https://bench-a.example.com",
        AuthStyle::Bearer,
    );
    let prov_b = seed_openai_provider(
        &rt,
        "Bench Prov B",
        "custom",
        "https://bench-b.example.com",
        AuthStyle::Bearer,
    );
    let key_a = llm_key_save_guarded(
        rt.state(),
        SaveProviderKeyInput {
            id: String::new(),
            provider_id: prov_a.id.clone(),
            name: "default".into(),
            secret: Some("sk-test-a-12345678".into()),
            enabled: true,
            position: 0,
            api_user_id: None,
            management_token: None,
            notes: None,
            group_name: None,
            protocols: None,
        },
        None,
    )
    .expect("key a");

    let (prov_view, prov_vis) = cx.add_window_view(ProvidersView::new);
    prov_vis.update(|window, cx| {
        prov_view.update(cx, |v, cx| {
            v.open_bench(Some(prov_a.id.clone()), vec!["gpt-4o".into()], window, cx);
        });
    });
    let bench = prov_vis.read(|cx| prov_view.read(cx).bench_view.clone().expect("bench"));
    assert!(wait_for(prov_vis, |cx| {
        let b = bench.read(cx);
        b.reload_task.is_none() && b.estimate_task.is_none()
    }));

    let guard = rt
        .state()
        .cancellations
        .register(Some("probe-manual-a"))
        .expect("register probe token");
    prov_vis.update(|_, cx| {
        bench.update(cx, |b, cx| {
            b.running = true;
            b.cancel_token = Some("probe-manual-a".into());
            b.run_id = Some("run-old-a".into());
            b.progress_done = 2;
            b.progress_total = 5;
            b.cells.insert(
                ("gpt-4o".into(), "chat".into()),
                spanbay_desktop::core::app::ProbeCellDto {
                    provider_id: prov_a.id.clone(),
                    key_id: key_a.id.clone(),
                    model_id: "gpt-4o".into(),
                    test: ProbeTest::Chat,
                    status: spanbay_desktop::core::llm::probe::ProbeStatus::Ready,
                    reason: String::new(),
                    skip: None,
                    result: None,
                },
            );
            let gen_before = b.run_generation;
            b.focus_provider(Some(prov_b.id.clone()), Vec::new(), cx);
            assert!(b.run_generation > gen_before);
            assert!(!b.running);
            assert!(b.cancel_token.is_none());
            assert!(b.cells.is_empty());
            assert!(b.run_id.is_none());
            assert_eq!((b.progress_done, b.progress_total), (0, 0));
            // Switch back to A: run_generation advances again so any old A callback cannot match.
            let gen_b = b.run_generation;
            b.focus_provider(Some(prov_a.id.clone()), Vec::new(), cx);
            assert!(b.run_generation > gen_b);
        });
    });
    assert!(
        guard.token().is_cancelled(),
        "switching bench provider must cancel the active probe cancellation token"
    );

    // 3. SniffProviderSheet (#10b): creating a provider from sniff and applying a resniff each
    //    push exactly ONE toast with the appropriate create vs resniff message.
    let mk_report = |report_id: &str, root_url: &str, is_resniff: bool| SniffReport {
        report_id: report_id.to_owned(),
        typed_url: root_url.to_owned(),
        root_url: root_url.to_owned(),
        family: GatewayFamily::Official,
        brand_name: Some("SniffHost".to_owned()),
        version: None,
        confidence_score: 100,
        confirmed: true,
        label: IdentityLabel::Confirmed,
        runner_up: None,
        quota_per_unit: None,
        display_in_currency: None,
        quota_is_remaining: false,
        endpoints: vec![SniffedEndpoint {
            protocol: Protocol::OpenaiChat,
            path_prefix: "/v1".to_owned(),
            url_mode: EndpointUrlMode::Standard,
            full_request_url_preview: format!("{root_url}/v1/chat/completions"),
            auth: AuthStyle::Bearer,
            supported: true,
            route: RouteVerdict::Works,
            http_status: Some(200),
            latency_ms: Some(15),
            is_default: true,
            probe_method: "POST".to_owned(),
            probe_path_template: "/v1/chat/completions".to_owned(),
            sdk_base_url: format!("{root_url}/v1"),
            mount_candidates_tried: vec!["/v1".to_owned()],
            evidence_ids: Vec::new(),
            lenient_2xx: false,
            rate_limited: false,
        }],
        models_endpoint: Some("/v1/models".to_owned()),
        models_mount: Some("/v1".to_owned()),
        models: vec![SniffedModel {
            id: "gpt-4o-mini".to_owned(),
            display_name: None,
            owned_by: None,
            kind: ModelKind::Chat,
            context_window: None,
            max_output: None,
            capabilities: ModelCapabilities::default(),
            declared_endpoint_types: Vec::new(),
            reasoning_options: Vec::new(),
            modalities: Vec::new(),
            input_cost_per_mtok: None,
            output_cost_per_mtok: None,
            price_declared: false,
            default_enabled: true,
        }],
        models_enabled: 1,
        models_disabled: 0,
        key_status: KeyCheckStatus::Accepted,
        key_check: KeyCheck {
            connectivity_ok: true,
            protocol: Some(Protocol::OpenaiChat),
            http_status: Some(200),
            latency_ms: Some(15),
        },
        needs_key_confirmation: false,
        tokens_spent_unknown: false,
        key_evidence: KeyEvidence::default(),
        balance: None,
        balance_adapter: None,
        balance_finding: BalanceFinding::NoEndpoint,
        suggested_preset_id: None,
        warnings: Vec::new(),
        evidence: Vec::new(),
        evidence_refs: EvidenceRefs::default(),
        requests_used: 1,
        verify_requests_used: 0,
        created_at_ms: time::now_ms(),
        elapsed_ms: 15,
        tokens_spent: 0,
        suggested_url: None,
        skipped: Vec::new(),
        phases: Vec::new(),
        models_curl: String::new(),
        is_resniff,
    };

    // 3a. Create from sniff -> exactly 1 toast (`prov_sniff_sheet_actions_added_provider`).
    let rep_create = mk_report("rep-create-10b", "https://sniff-new.example.com", false);
    rt.state()
        .llm
        .services
        .sniff_cache
        .insert(rep_create.clone(), time::now_ms());
    prov_vis.update(|window, cx| {
        let _ = take_toasts(cx);
        prov_view.update(cx, |v, cx| {
            v.open_sniff_sheet(
                None,
                Some("https://sniff-new.example.com".into()),
                None,
                window,
                cx,
            );
        });
        let modal = prov_view.read(cx).sniff_modal.clone().expect("sniff modal");
        modal.update(cx, |m, cx| {
            m.name_input
                .update(cx, |i, cx| i.set_value("Sniffed Relay", window, cx));
            m.checked_protocols.insert(Protocol::OpenaiChat);
            m.primary_protocol = Some(Protocol::OpenaiChat);
            m.checked_models.insert("gpt-4o-mini".into());
            m.report = Some(rep_create);
            m.save_from_sniff(false, cx);
        });
    });
    assert!(wait_for(prov_vis, |cx| prov_view
        .read(cx)
        .sniff_modal
        .is_none()));
    let created_id = prov_vis.update(|_, cx| {
        let toasts = take_toasts(cx);
        let expected_added = crate::ui::tr(cx)
            .providers()
            .prov_sniff_sheet_actions_added_provider("Sniffed Relay");
        assert_eq!(
            toasts.len(),
            1,
            "create from sniff must emit exactly 1 toast, got: {toasts:?}"
        );
        assert_eq!(toasts[0].1, expected_added);
        match &prov_view.read(cx).selection {
            crate::views::providers::LeftSelection::Provider(id) => id.clone(),
            other => panic!("expected created provider selected, got {other:?}"),
        }
    });

    // 3b. Resniff existing provider -> exactly 1 toast (`prov_sniff_sheet_actions_saved_provider`).
    let rep_resniff = mk_report("rep-resniff-10b", "https://sniff-new.example.com", true);
    rt.state()
        .llm
        .services
        .sniff_cache
        .insert(rep_resniff.clone(), time::now_ms());
    prov_vis.update(|window, cx| {
        let _ = take_toasts(cx);
        prov_view.update(cx, |v, cx| {
            v.open_sniff_sheet(
                Some(created_id.clone()),
                Some("https://sniff-new.example.com".into()),
                None,
                window,
                cx,
            );
        });
        let modal = prov_view
            .read(cx)
            .sniff_modal
            .clone()
            .expect("resniff modal");
        modal.update(cx, |m, cx| {
            m.name_input
                .update(cx, |i, cx| i.set_value("Sniffed Relay", window, cx));
            m.checked_protocols.insert(Protocol::OpenaiChat);
            m.primary_protocol = Some(Protocol::OpenaiChat);
            m.checked_models.insert("gpt-4o-mini".into());
            m.report = Some(rep_resniff);
            m.save_from_sniff(false, cx);
        });
    });
    assert!(wait_for(prov_vis, |cx| prov_view
        .read(cx)
        .sniff_modal
        .is_none()));
    prov_vis.update(|_, cx| {
        let toasts = take_toasts(cx);
        let expected_saved = crate::ui::tr(cx)
            .providers()
            .prov_sniff_sheet_actions_saved_provider("Sniffed Relay");
        assert_eq!(
            toasts.len(),
            1,
            "resniff save must emit exactly 1 toast, got: {toasts:?}"
        );
        assert_eq!(toasts[0].1, expected_saved);
    });

    rt.shutdown_blocking();
}

#[gpui_kit::test]
fn dynamic_preset_add_outcomes_and_empty_catalog_error_state(cx: &mut TestAppContext) {
    use spanbay_desktop::core::app::settings_get;

    use crate::ui::take_toasts;
    use crate::views::providers::{LeftSelection, ProviderTab, ProvidersView};
    use crate::views::settings::catalog::CatalogSettingsView;

    let rt = open_runtime(cx);
    assert!(
        settings_get(rt.state()).ai.providers.catalog_auto_refresh,
        "catalog_auto_refresh must default to true"
    );

    // 1. Empty catalog with a sync failure renders both the top error banner and empty-table hint.
    let (cat_view, cat_vis) = cx.add_window_view(CatalogSettingsView::new);
    assert!(
        wait_for(cat_vis, |cx| cat_view.read(cx).status.is_some()),
        "initial catalog status must load"
    );
    cat_vis.update(|window, cx| {
        cat_view.update(cx, |v, cx| {
            v.sync_error = Some(crate::views::settings::catalog::TransientSyncError {
                kind: Some(
                    spanbay_desktop::core::model::model_catalog::CatalogSyncErrorKind::Network,
                ),
                http_status: None,
                raw: "Could not reach models.dev".to_owned(),
                is_conflict: false,
            });
            cx.notify();
        });
        redraw(window, cx);
        let v = cat_view.read(cx);
        assert_eq!(v.status.as_ref().map(|s| s.entry_count), Some(0));
        assert_eq!(v.status.as_ref().map(|s| s.auto_sync), Some(true));
    });

    // 2. Quick-adding a preset without models_endpoint ("zhipu") and one needing an API key
    //    ("deepseek") creates 0 preset models and surfaces the expected toast + status banner.
    let (prov_view, prov_vis) = cx.add_window_view(ProvidersView::new);
    assert!(
        wait_for(prov_vis, |cx| !prov_view.read(cx).presets.is_empty()),
        "provider presets must load"
    );

    for (preset_id, name) in [("zhipu", "My Zhipu"), ("deepseek", "My DeepSeek")] {
        prov_vis.update(|window, cx| {
            let _ = take_toasts(cx);
            prov_view.update(cx, |v, cx| {
                v.open_sniff_sheet(None, None, Some(preset_id.to_owned()), window, cx);
            });
            let modal = prov_view
                .read(cx)
                .sniff_modal
                .clone()
                .expect("preset sniff modal");
            modal.update(cx, |m, cx| {
                m.name_input
                    .update(cx, |i, cx| i.set_value(name, window, cx));
                m.create_preset_direct(cx);
            });
        });
        assert!(
            wait_for(prov_vis, |cx| {
                let v = prov_view.read(cx);
                v.sniff_modal.is_none() && v.providers.iter().any(|p| p.provider.name == name)
            }),
            "preset quick-add must close modal and reload provider for {preset_id}"
        );
        prov_vis.update(|window, cx| {
            let toasts = take_toasts(cx);
            assert_eq!(
                toasts.len(),
                1,
                "expected 1 toast for {preset_id}: {toasts:?}"
            );
            let expected_toast = {
                let tr_p = crate::ui::tr(cx).providers();
                if preset_id == "zhipu" {
                    tr_p.prov_sniff_sheet_actions_added_from_preset_no_endpoint(name)
                } else {
                    tr_p.prov_sniff_sheet_actions_added_from_preset_need_key(name)
                }
            };
            assert_eq!(toasts[0].1, expected_toast);
            let v = prov_view.read(cx);
            assert!(
                matches!(&v.selection, LeftSelection::Provider(_)),
                "newly created preset provider must be selected"
            );
            assert!(v.status_msg.is_none());
            assert!(
                v.models.is_empty(),
                "preset quick-add without discovery must create 0 static models"
            );
            prov_view.update(cx, |view, cx| {
                view.provider_tab = ProviderTab::Models;
                cx.notify();
            });
            redraw(window, cx);
        });
    }

    rt.shutdown_blocking();
}
