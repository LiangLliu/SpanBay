//! The Mock, Flows, History, Environments and Usage workbenches.

use super::support::*;

#[gpui_kit::test]
fn mock_workbench_full_lifecycle(cx: &mut TestAppContext) {
    use crate::views::mock::state::{MockImportFormat, MockModal, MockSubTab};
    use crate::views::mock::{MockHandoff, MockView};

    let rt = open_runtime(cx);
    workspace_create(rt.state(), "ws-mock-ui".into(), "Mock WS".into()).expect("create workspace");

    let (view, visual) =
        cx.add_window_view(|window, cx| MockView::new(Some("ws-mock-ui".into()), window, cx));
    visual.run_until_parked();

    // 1. Open CreateServer modal, verify first_port + strict port/name validation + draw +
    //    PressEnter guard + double-submit idempotency, then submit valid name + port.
    let _ = spanbay_desktop::core::app::settings_update(
        rt.state(),
        spanbay_desktop::core::model::settings::SettingsSection::Mock,
        &serde_json::json!({ "first_port": 4120 }),
    )
    .expect("set custom first_port");
    visual.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.open_create_server_modal(window, cx);
            assert!(matches!(v.active_modal, Some(MockModal::CreateServer)));
            assert_eq!(
                v.new_srv_port_input.read(cx).value().as_ref(),
                "4120",
                "empty mock list must honor Settings › Mock › first_port"
            );
        });
        redraw(window, cx);
    });
    for bad_port in ["0", "70000", "abc", "+3001"] {
        visual.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.new_srv_port_input
                    .update(cx, |s, cx| s.set_value(bad_port, window, cx));
            });
            redraw(window, cx);
        });
        visual.simulate_keystrokes("enter");
        visual.update(|window, cx| {
            view.update(cx, |v, cx| {
                v.create_server_from_modal(cx);
                assert!(
                    matches!(v.active_modal, Some(MockModal::CreateServer)),
                    "invalid port {bad_port:?} must keep CreateServer modal open"
                );
            });
            window.refresh();
        });
    }
    visual.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.new_srv_name_input
                .update(cx, |s, cx| s.set_value("   ", window, cx));
            v.new_srv_port_input
                .update(cx, |s, cx| s.set_value("3015", window, cx));
            v.create_server_from_modal(cx);
            assert!(
                matches!(v.active_modal, Some(MockModal::CreateServer)),
                "whitespace-only server name must keep CreateServer modal open"
            );
            v.new_srv_name_input
                .update(cx, |s, cx| s.set_value("Billing Mock", window, cx));
            // Double-submit back-to-back must create only a single server.
            v.create_server_from_modal(cx);
            v.create_server_from_modal(cx);
            assert!(v.active_modal.is_none());
        });
        window.refresh();
    });
    assert!(
        wait_for(visual, &|cx| {
            view.read(cx)
                .draft
                .as_ref()
                .is_some_and(|d| d.name == "Billing Mock" && d.port == 3015)
        }),
        "created mock server should become active draft with modal name and port"
    );
    visual.read(|cx| {
        assert_eq!(
            view.read(cx).servers.len(),
            1,
            "double-submit on CreateServer modal must persist only one server"
        );
    });

    // 2. Add CRUD route, second response branch, matching rule, data bucket, callback, and save.
    visual.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.add_route("CRUD", cx);
            v.add_route("POST", cx);
            v.add_response(cx);
            v.rule_mod_input
                .update(cx, |s, cx| s.set_value("role", window, cx));
            v.rule_val_input
                .update(cx, |s, cx| s.set_value("admin", window, cx));
            v.add_rule_to_response(window, cx);
            v.add_bucket(cx);
            v.add_callback(cx);
            v.save_draft(cx);
        });
        window.refresh();
    });
    assert!(
        wait_for(visual, &|cx| !view.read(cx).dirty),
        "mock draft save should clear dirty state"
    );

    // 3. Cycle all 7 sub-tabs cleanly and verify test-in-Requests handoff.
    visual.update(|window, cx| {
        let route_id = view
            .read(cx)
            .draft
            .as_ref()
            .and_then(|s| s.routes.first())
            .map(|r| r.id.clone())
            .expect("at least one route");
        view.update(cx, |v, cx| {
            for tab in MockSubTab::ALL {
                v.active_tab = tab;
                cx.notify();
            }
            v.test_route_in_requests(&route_id, cx);
        });
        window.refresh();
        assert!(matches!(
            view.read(cx).take_pending_handoff(),
            Some(MockHandoff::OpenTestRequest { .. })
        ));
    });

    // 4. Open and dismiss Import & Delete modals, then delete the server.
    visual.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.active_modal = Some(MockModal::Import {
                format: MockImportFormat::OpenApi,
            });
            cx.notify();
        });
        window.refresh();
        assert!(view.update(cx, |v, cx| v.dismiss_modal_if_open(cx)));
        let sid = view.read(cx).selected_id.clone().expect("selected server");
        // An unsaved draft can't be restored, so deleting it asks first.
        view.update(cx, |v, cx| {
            v.dirty = true;
            v.request_delete_server(sid.clone(), "Billing stub".into(), cx);
            assert!(matches!(
                v.active_modal,
                Some(MockModal::ConfirmDelete { dirty: true, .. })
            ));
            v.active_modal = None;
            v.dirty = false;
        });
        view.update(cx, |v, cx| {
            v.request_delete_server(sid, "Billing stub".into(), cx)
        });
        assert!(
            view.read(cx).active_modal.is_none(),
            "a restorable delete never confirms"
        );
    });
    assert!(
        wait_for(visual, &|cx| view.read(cx).servers.is_empty()),
        "deleted mock server should be removed"
    );
    // 5. The Undo banner brings the server back with its id; the list is never "empty".
    visual.update(|window, cx| {
        assert!(
            view.read(cx).delete_undo.is_some(),
            "delete must arm the Undo banner"
        );
        window.refresh();
        view.update(cx, |v, cx| v.undo_delete_server(cx));
    });
    assert!(
        wait_for(visual, &|cx| view.read(cx).servers.len() == 1),
        "Undo restores the deleted mock server"
    );
    visual.update(|_, cx| assert!(view.read(cx).delete_undo.is_none()));

    rt.shutdown_blocking();
}

#[gpui_kit::test]
fn flows_workbench_full_lifecycle(cx: &mut TestAppContext) {
    use spanbay_desktop::core::model::items::{FlowLayoutDirectionPref, FlowStepKind};
    use spanbay_desktop::state::FlowViewMode;

    use crate::views::flows::FlowsView;
    use crate::views::flows::state::{FlowModal, FlowStepTab};

    let rt = open_runtime(cx);
    workspace_create(rt.state(), "ws-flow-ui".into(), "Flow WS".into()).expect("create workspace");

    let (view, visual) =
        cx.add_window_view(|window, cx| FlowsView::new(Some("ws-flow-ui".into()), window, cx));
    visual.run_until_parked();

    // 1. Create a flow, add a second step, reorder, add extraction & assertion, save.
    visual.update(|_w, cx| {
        view.update(cx, |v, cx| v.create_flow(cx));
    });
    assert!(
        wait_for(visual, &|cx| view.read(cx).draft.is_some()),
        "created flow should load into draft"
    );

    visual.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.add_inline_step(cx);
            v.move_step(1, 0, cx);
            v.ext_var_input
                .update(cx, |s, cx| s.set_value("auth_token", window, cx));
            v.ext_expr_input
                .update(cx, |s, cx| s.set_value("$.token", window, cx));
            v.new_ext_secret = true;
            v.add_extraction(window, cx);
            v.assert_val_input
                .update(cx, |s, cx| s.set_value("200", window, cx));
            v.add_quick_assertion(window, cx);
            v.save_flow(cx);
        });
        window.refresh();
    });
    assert!(
        wait_for(visual, &|cx| {
            let v = view.read(cx);
            !v.dirty && v.draft.as_ref().is_some_and(|f| f.steps.len() == 2)
        }),
        "saved flow should persist 2 steps"
    );

    // 2. Exercise unified ProcessView modes (Graph / Steps / Timeline), DAG Condition & Join
    //    nodes, swimlanes, LR/TB/Wrap layout toggles, hybrid pin/reset, Inspector tabs, and modals.
    visual.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.add_control_step(FlowStepKind::Condition, cx);
            v.add_control_step(FlowStepKind::Join, cx);
            v.set_layout_direction(FlowLayoutDirectionPref::TopToBottom, cx);
            v.set_layout_direction(FlowLayoutDirectionPref::Serpentine, cx);
            v.toggle_swimlanes(cx);
            v.toggle_center_align(cx);
            v.toggle_data_flow(cx);
            if let Some(sid) = v.selected_step_id.clone()
                && let Some(flow) = v.draft.as_mut()
            {
                flow.options.pinned_positions.insert(sid, (380, 140));
            }
            for mode in [
                FlowViewMode::Graph,
                FlowViewMode::Steps,
                FlowViewMode::Timeline,
            ] {
                v.set_view_mode(mode, cx);
            }
            v.set_view_mode(FlowViewMode::Graph, cx);
            for tab in FlowStepTab::ALL {
                v.step_tab = tab;
                cx.notify();
            }
            v.reset_pinned_layout(cx);
            v.active_modal = Some(FlowModal::Variables);
            cx.notify();
        });
        redraw(window, cx);
        assert!(view.update(cx, |v, cx| v.dismiss_modal_if_open(cx)));

        view.update(cx, |v, cx| {
            v.active_modal = Some(FlowModal::Options);
            cx.notify();
        });
        redraw(window, cx);
        assert!(view.update(cx, |v, cx| v.dismiss_modal_if_open(cx)));
        let fid = view.read(cx).selected_flow_id.clone().expect("flow id");
        view.update(cx, |v, cx| v.delete_flow(fid, "Flow".into(), cx));
        assert!(
            view.read(cx).active_modal.is_none(),
            "a restorable delete never confirms"
        );
    });
    assert!(
        wait_for(visual, &|cx| view.read(cx).entries.is_empty()),
        "deleted flow should be removed"
    );
    visual.update(|window, cx| {
        assert!(
            view.read(cx).delete_undo.is_some(),
            "delete must arm the Undo banner"
        );
        window.refresh();
        view.update(cx, |v, cx| v.undo_delete_flow(cx));
    });
    assert!(
        wait_for(visual, &|cx| view.read(cx).entries.len() == 1),
        "Undo restores the deleted flow"
    );

    rt.shutdown_blocking();
}

#[gpui_kit::test]
fn history_workbench_filters_undo_and_handoff(cx: &mut TestAppContext) {
    use spanbay_desktop::core::agent::dto::ContextRef;
    use spanbay_desktop::core::app::history_restore_many;
    use spanbay_desktop::core::model::{ExecutionHistoryEntry, HistorySource, Request};

    use crate::views::history::state::HistoryDetailTab;
    use crate::views::history::{HistoryHandoff, HistoryView};

    let rt = open_runtime(cx);
    workspace_create(rt.state(), "ws-hist-ui".into(), "Hist WS".into()).expect("create workspace");

    let seed_req = Request::new(
        "req_hist_seed",
        "ws-hist-ui",
        "List Users",
        "https://api.example.com/users",
    )
    .expect("seed request");
    let entry = ExecutionHistoryEntry::from_success(
        "hist_ui_1",
        &seed_req,
        None,
        200,
        "OK",
        "https://api.example.com/users",
        42,
        "{\"users\":[]}",
        12,
        1,
        "1700000000000",
    )
    .expect("build history entry");
    history_restore_many(rt.state(), vec![entry]).expect("seed history row");

    let (view, visual) =
        cx.add_window_view(|window, cx| HistoryView::new(Some("ws-hist-ui".into()), window, cx));
    visual.run_until_parked();

    assert!(
        wait_for(visual, &|cx| view.read(cx).entries.len() == 1),
        "seeded history entry should load"
    );

    // 1. Cycle all 6 detail tabs and verify OpenInRequests + AskAgent handoffs.
    visual.update(|window, cx| {
        let active = view.read(cx).active_entry().cloned().expect("active entry");
        view.update(cx, |v, cx| {
            for tab in HistoryDetailTab::ALL {
                v.detail_tab = tab;
                cx.notify();
            }
            v.open_in_requests(&active, cx);
        });
        window.refresh();
        assert!(matches!(
            view.read(cx).take_pending_handoff(),
            Some(HistoryHandoff::OpenInRequests(_))
        ));
        view.update(cx, |v, cx| v.ask_agent(&active, cx));
        // The entry is handed over by id for the core to read, never pasted as prompt text.
        assert!(matches!(
            view.read(cx).take_pending_handoff(),
            Some(HistoryHandoff::AskAgent {
                context: ContextRef::History { history_id, .. },
                ..
            }) if history_id == active.id.as_str()
        ));
    });

    // 2. Filter by Mock source (0 hits), reset filter (1 hit), then delete & undo restore!
    visual.update(|_w, cx| {
        view.update(cx, |v, cx| v.toggle_source(HistorySource::Mock, cx));
    });
    assert!(
        wait_for(visual, &|cx| view.read(cx).entries.is_empty()),
        "filtering by Mock source should yield 0 rows"
    );
    visual.update(|window, cx| {
        view.update(cx, |v, cx| v.reset_filters(window, cx));
    });
    assert!(
        wait_for(visual, &|cx| view.read(cx).entries.len() == 1),
        "resetting filters should bring row back"
    );

    visual.update(|_w, cx| {
        view.update(cx, |v, cx| v.delete_entry("hist_ui_1".into(), cx));
    });
    assert!(
        wait_for(visual, &|cx| {
            let v = view.read(cx);
            v.entries.is_empty() && v.last_undo.is_some()
        }),
        "deleting entry should arm undo token"
    );
    visual.update(|_w, cx| {
        view.update(cx, |v, cx| v.undo_delete(cx));
    });
    assert!(
        wait_for(visual, &|cx| view.read(cx).entries.len() == 1),
        "undo should restore deleted history row"
    );

    rt.shutdown_blocking();
}

#[gpui_kit::test]
fn environments_globals_cookies_certs_lifecycle(cx: &mut TestAppContext) {
    use crate::views::environments::EnvironmentsView;
    use crate::views::environments::state::{EnvDetailTab, EnvModal, EnvResourceTab};

    let rt = open_runtime(cx);
    workspace_create(rt.state(), "ws-env-ui".into(), "Env WS".into()).expect("create workspace");

    let (view, visual) = cx
        .add_window_view(|window, cx| EnvironmentsView::new(Some("ws-env-ui".into()), window, cx));
    visual.run_until_parked();

    // 1. Create two environments; add a plain + secret variable and production guard; verify secret stays redacted.
    visual.update(|_w, cx| {
        view.update(cx, |v, cx| v.create_env(cx));
    });
    assert!(
        wait_for(visual, &|cx| view.read(cx).environments.len() == 1),
        "first environment should be created"
    );
    visual.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.env_draft_vars
                .push(var_row("baseUrl", "https://api.example.com", false));
            v.env_draft_vars
                .push(var_row("apiSecret", "super-secret-value-9999", true));
            v.env_draft_confirm = true;
            v.env_draft_hosts.push("api.example.com".into());
            v.save_env(cx);
        });
        window.refresh();
    });
    assert!(
        wait_for(visual, &|cx| {
            let v = view.read(cx);
            !v.env_dirty
                && v.environments.first().is_some_and(|e| {
                    e.confirm_before_send
                        && e.variables.iter().any(|var| {
                            var.key == "apiSecret"
                                && var.is_secret
                                && var.has_secret
                                && var.value.is_none()
                        })
                })
        }),
        "saved secret variable must persist with has_secret=true and value=None (never echoed)"
    );

    // 2. Create second environment, cycle all 4 detail tabs & 4 resource tabs.
    visual.update(|_w, cx| {
        view.update(cx, |v, cx| v.create_env(cx));
    });
    assert!(
        wait_for(visual, &|cx| view.read(cx).environments.len() == 2),
        "second environment should be created"
    );
    visual.update(|window, cx| {
        view.update(cx, |v, cx| {
            for dt in EnvDetailTab::ALL {
                v.detail_tab = dt;
                cx.notify();
            }
        });
        window.refresh();
    });

    // 3. Globals save + Cookies add/delete/undo + Certificates modal render.
    visual.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.resource_tab = EnvResourceTab::Globals;
            v.globals_draft.push(var_row("org", "spanbay", false));
            v.save_globals(cx);
        });
        window.refresh();
    });
    assert!(
        wait_for(visual, &|cx| {
            !view.read(cx).globals_dirty && view.read(cx).globals_draft.len() == 1
        }),
        "global variable should persist"
    );

    visual.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.resource_tab = EnvResourceTab::Cookies;
            v.ck_domain_input
                .update(cx, |s, cx| s.set_value("api.example.com", window, cx));
            v.ck_name_input
                .update(cx, |s, cx| s.set_value("sid", window, cx));
            v.ck_value_input
                .update(cx, |s, cx| s.set_value("abc123", window, cx));
            v.add_cookie_from_modal(true, true, window, cx);
        });
        window.refresh();
    });
    assert!(
        wait_for(visual, &|cx| view.read(cx).cookies.len() == 1),
        "added cookie should appear in workspace cookie jar"
    );

    // 4. Delete environment and restore it via 60s Undo.
    visual.update(|window, cx| {
        let first = view.read(cx).environments[0].clone();
        view.update(cx, |v, cx| {
            v.resource_tab = EnvResourceTab::Certificates;
            v.active_modal = Some(EnvModal::ImportEnv);
            assert!(v.dismiss_modal_if_open(cx));
            v.resource_tab = EnvResourceTab::Environments;
            v.delete_env(first.id, first.name, cx);
        });
        window.refresh();
    });
    assert!(
        wait_for(visual, &|cx| {
            view.read(cx).environments.len() == 1 && view.read(cx).env_undo.is_some()
        }),
        "deleting environment should arm undo token"
    );
    visual.update(|_w, cx| {
        view.update(cx, |v, cx| v.undo_delete_env(cx));
    });
    assert!(
        wait_for(visual, &|cx| view.read(cx).environments.len() == 2),
        "undo should restore deleted environment"
    );

    rt.shutdown_blocking();
}

#[gpui_kit::test]
fn usage_workbench_presets_dims_and_calls_filter(cx: &mut TestAppContext) {
    use crate::views::usage::UsageView;
    use crate::views::usage::state::{
        BreakdownDim, CallsQuickFilter, ChartMetric, RangePreset, UsageModal, UsageViewTab,
    };

    let rt = open_runtime(cx);

    let (view, visual) = cx.add_window_view(UsageView::new);
    visual.run_until_parked();

    // 1. Populate multi-day series data so BarChart paints real bars, axes, and tooltips across
    //    all 5 metrics, then cycle 9 time-range presets and 6 breakdown dimensions.
    visual.update(|window, cx| {
        use spanbay_desktop::core::llm::usage::{UsageDay, UsageRow, UsageSummary, UsageToday};
        use std::collections::BTreeMap;

        let mut cost = BTreeMap::new();
        cost.insert("USD".to_owned(), 32_500_i64);
        let active_row = UsageRow {
            requests: 6,
            ok_requests: 5,
            failed: 1,
            canceled: 0,
            input_tokens: 43_900,
            output_tokens: 777,
            cached_tokens: 36_100,
            cost_micro: cost,
            ..UsageRow::default()
        };
        let days = [
            ("2026-11-18", UsageRow::default()),
            ("2026-11-19", UsageRow::default()),
            ("2026-11-20", UsageRow::default()),
            ("2026-11-21", UsageRow::default()),
            ("2026-11-22", UsageRow::default()),
            ("2026-11-23", UsageRow::default()),
            ("2026-11-24", active_row.clone()),
            ("2026-11-25", UsageRow::default()),
        ];
        let summary = UsageSummary {
            totals: active_row,
            currencies: vec!["USD".to_owned()],
            models_without_price: Vec::new(),
            series: days
                .into_iter()
                .map(|(d, u)| UsageDay {
                    day: d.to_owned(),
                    usage: u,
                })
                .collect(),
            by_model: Vec::new(),
            groups: Vec::new(),
            top_failure: None,
            today: UsageToday {
                day: "2026-11-25".to_owned(),
                usage: UsageRow::default(),
                top_failure: None,
            },
        };
        view.update(cx, |v, cx| {
            v.summary = Some(summary);
            v.latency_by_day
                .insert("2026-11-24".to_owned(), (25_800, 6));
            cx.notify();
        });
        for metric in ChartMetric::ALL {
            view.update(cx, |v, cx| {
                v.chart_metric = metric;
                cx.notify();
            });
            window.refresh();
        }
        for preset in RangePreset::ALL {
            view.update(cx, |v, cx| {
                v.range = preset;
                cx.notify();
            });
            window.refresh();
        }
        for dim in BreakdownDim::ALL {
            view.update(cx, |v, cx| {
                v.breakdown_dim = dim;
                cx.notify();
            });
            window.refresh();
        }
    });
    visual.run_until_parked();

    // 2. Switch to Calls tab, cycle quick filters & live search, open/dismiss ClearLogs modal.
    visual.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.active_tab = UsageViewTab::Calls;
            for qf in CallsQuickFilter::ALL {
                v.calls_quick = qf;
                cx.notify();
            }
            v.calls_search_input.update(cx, |i, cx| {
                i.set_value("is:failed model:deepseek", window, cx);
            });
            v.active_modal = Some(UsageModal::ClearLogs { count: 3 });
            cx.notify();
        });
        window.refresh();
        assert!(view.update(cx, |v, cx| v.dismiss_modal_if_open(cx)));
        assert!(view.read(cx).active_modal.is_none());
    });

    rt.shutdown_blocking();
}

#[gpui_kit::test]
fn flow_graph_step_click_and_drag_discrimination(cx: &mut TestAppContext) {
    use spanbay_desktop::core::app::flow_new;
    use spanbay_desktop::core::model::factories::flow_step_new;
    use spanbay_desktop::state::FlowViewMode;

    use crate::views::flows::FlowsView;
    use gpui_kit::{Modifiers, MouseButton, point, px};

    let rt = open_runtime(cx);
    workspace_create(rt.state(), "ws-flow-drag".into(), "Flow Drag WS".into())
        .expect("create workspace");

    let (view, visual) = cx.add_window_view(|window, cx| FlowsView::new(None, window, cx));
    visual.run_until_parked();

    visual.update(|window, cx| {
        view.update(cx, |v, cx| {
            let mut flow = flow_new(rt.state(), "ws-flow-drag").expect("create flow");
            let mut s1 = flow_step_new(&flow);
            s1.id = "s1".to_owned();
            s1.name = "Auth".to_owned();
            s1.position = 0;
            let mut s2 = flow_step_new(&flow);
            s2.id = "s2".to_owned();
            s2.name = "Verify".to_owned();
            s2.position = 1;
            flow.steps = vec![s1, s2];
            v.draft = Some(flow);
            // Without a workspace Flows shows only the no-workspace page.
            v.workspace_id = Some("ws-flow-drag".to_owned());
            v.view_mode = FlowViewMode::Graph;
            v.selected_step_id = None;
            v.inspector_open = false;
            cx.notify();
        });
        redraw(window, cx);
    });

    // 1. Plain click on `s1`: selects step, clears drag_state; subsequent unpressed move
    //    does not pin or reposition `s1`.
    let s1_center = test_bounds(visual, "flow-gnode-s1")
        .expect("flow-gnode-s1 bounds")
        .center();
    visual.simulate_mouse_down(s1_center, MouseButton::Left, Modifiers::none());
    visual.simulate_mouse_up(s1_center, MouseButton::Left, Modifiers::none());

    visual.update(|window, cx| {
        let v = view.read(cx);
        assert_eq!(v.selected_step_id.as_deref(), Some("s1"));
        assert!(v.drag_state.is_none());
        assert!(
            v.draft
                .as_ref()
                .is_some_and(|f| f.options.pinned_positions.is_empty())
        );
        redraw(window, cx);
    });

    visual.simulate_mouse_move(
        s1_center + point(px(64.0), px(40.0)),
        None,
        Modifiers::none(),
    );
    visual.update(|window, cx| {
        let v = view.read(cx);
        assert!(
            v.draft
                .as_ref()
                .is_some_and(|f| f.options.pinned_positions.is_empty())
        );
        assert!(v.drag_state.is_none());
        redraw(window, cx);
    });

    // 2. Drag `s2` beyond threshold: pins `s2` without changing selection from `s1`.
    let s2_center = test_bounds(visual, "flow-gnode-s2")
        .expect("flow-gnode-s2 bounds")
        .center();
    let drag_target = s2_center + point(px(52.0), px(36.0));
    visual.simulate_mouse_down(s2_center, MouseButton::Left, Modifiers::none());
    visual.simulate_mouse_move(drag_target, MouseButton::Left, Modifiers::none());
    visual.update(|window, cx| {
        redraw(window, cx);
    });
    visual.simulate_mouse_up(drag_target, MouseButton::Left, Modifiers::none());

    visual.read(|cx| {
        let v = view.read(cx);
        assert!(v.drag_state.is_none());
        assert_eq!(v.selected_step_id.as_deref(), Some("s1"));
        assert!(
            v.draft
                .as_ref()
                .is_some_and(|f| f.options.pinned_positions.contains_key("s2"))
        );
    });

    rt.shutdown_blocking();
}

#[gpui_kit::test]
fn history_workspace_switch_clears_query_and_concurrent_saves_preserve_edits_and_revisions(
    cx: &mut TestAppContext,
) {
    use spanbay_desktop::core::app::{
        SaveGlobalProfileInput, flow_new, flow_save, global_profile_save, history_restore_many,
    };
    use spanbay_desktop::core::model::{
        EnvColor, ExecutionHistoryEntry, ProfileProxyMode, Request,
    };

    use crate::views::environments::EnvironmentsView;
    use crate::views::flows::FlowsView;
    use crate::views::history::HistoryView;

    let rt = open_runtime(cx);
    workspace_create(rt.state(), "ws-9-a".into(), "WS 9 A".into()).expect("ws a");
    workspace_create(rt.state(), "ws-9-b".into(), "WS 9 B".into()).expect("ws b");

    // 1. History workspace switch clears old search query both in filter and search_input.
    for (ws, hid, url) in [
        ("ws-9-a", "h-9-a", "https://api.example.com/alpha-only"),
        ("ws-9-b", "h-9-b", "https://api.example.com/beta-row"),
    ] {
        let req = Request::new("req-h9", ws, "Hist Req", url).expect("req");
        let entry = ExecutionHistoryEntry::from_success(
            hid,
            &req,
            None,
            200,
            "OK",
            url,
            10,
            "{}",
            5,
            1,
            "1700000000000",
        )
        .expect("entry");
        history_restore_many(rt.state(), vec![entry]).expect("seed history");
    }

    let (hist_view, hist_vis) =
        cx.add_window_view(|window, cx| HistoryView::new(Some("ws-9-a".into()), window, cx));
    assert!(wait_for(hist_vis, &|cx| hist_view.read(cx).entries.len() == 1));
    hist_vis.update(|window, cx| {
        hist_view.update(cx, |v, cx| {
            v.search_input
                .update(cx, |i, cx| i.set_value("alpha-only", window, cx));
            v.on_search_edited(true, cx);
        });
    });
    assert!(wait_for(hist_vis, &|cx| {
        hist_view.read(cx).filter.query == "alpha-only" && hist_view.read(cx).entries.len() == 1
    }));

    hist_vis.update(|window, cx| {
        hist_view.update(cx, |v, cx| v.set_workspace(Some("ws-9-b".into()), cx));
        redraw(window, cx);
    });
    assert!(
        wait_for(hist_vis, &|cx| {
            let v = hist_view.read(cx);
            v.filter.query.is_empty()
                && v.search_input.read(cx).value().is_empty()
                && v.entries.len() == 1
                && v.entries[0].id.as_str() == "h-9-b"
        }),
        "switching history workspace must clear old search query and load ws-9-b entries"
    );

    // 2. FlowsView: typing or switching target while `save_flow` is in flight preserves edits and revision.
    let mut flow_a = flow_new(rt.state(), "ws-9-a").expect("flow a");
    flow_a.name = "Flow A1".into();
    let flow_a = flow_save(rt.state(), flow_a).expect("save flow a");
    let mut flow_b = flow_new(rt.state(), "ws-9-a").expect("flow b");
    flow_b.name = "Flow B1".into();
    let flow_b = flow_save(rt.state(), flow_b).expect("save flow b");

    let (flow_view, flow_vis) =
        cx.add_window_view(|window, cx| FlowsView::new(Some("ws-9-a".into()), window, cx));
    assert!(wait_for(flow_vis, &|cx| flow_view.read(cx).entries.len() == 2));

    // 2a. User types a new flow name while save_flow is in flight on the same flow.
    let rev_a0 = flow_a.updated_at_ms;
    flow_vis.update(|window, cx| {
        flow_view.update(cx, |v, cx| {
            v.select_flow(flow_a.id.clone(), cx);
            v.sync_inputs(window, cx);
            v.flow_name_input
                .update(cx, |i, cx| i.set_value("Flow A2", window, cx));
            v.save_flow(cx);
            // User types again while save_flow is in flight:
            v.flow_name_input
                .update(cx, |i, cx| i.set_value("Flow A3 InFlight", window, cx));
        });
    });
    assert!(
        wait_for(flow_vis, &|cx| {
            let v = flow_view.read(cx);
            v.entries
                .iter()
                .any(|e| e.flow.id == flow_a.id && e.flow.name == "Flow A2")
                && v.draft.as_ref().is_some_and(|d| {
                    d.id == flow_a.id && d.name == "Flow A3 InFlight" && d.updated_at_ms >= rev_a0
                })
                && v.dirty
        }),
        "in-flight flow edit must preserve typed name, stay dirty, and advance revision"
    );
    // Saving the preserved in-flight edit succeeds with the updated revision.
    flow_vis.update(|_, cx| {
        flow_view.update(cx, |v, cx| v.save_flow(cx));
    });
    assert!(wait_for(flow_vis, &|cx| {
        let v = flow_view.read(cx);
        !v.dirty
            && v.draft
                .as_ref()
                .is_some_and(|d| d.name == "Flow A3 InFlight")
    }));

    // 2b. User switches to Flow B and edits it while Flow A's save is in flight.
    flow_vis.update(|window, cx| {
        flow_view.update(cx, |v, cx| {
            v.flow_name_input
                .update(cx, |i, cx| i.set_value("Flow A4 Saved", window, cx));
            v.save_flow(cx);
            v.select_flow(flow_b.id.clone(), cx);
            v.sync_inputs(window, cx);
            v.flow_name_input
                .update(cx, |i, cx| i.set_value("Flow B2 Edited", window, cx));
        });
    });
    assert!(
        wait_for(flow_vis, &|cx| {
            let v = flow_view.read(cx);
            v.selected_flow_id.as_deref() == Some(flow_b.id.as_str())
                && v.draft
                    .as_ref()
                    .is_some_and(|d| d.id == flow_b.id && d.name == "Flow B2 Edited")
                && v.dirty
                && v.entries
                    .iter()
                    .any(|e| e.flow.id == flow_a.id && e.flow.name == "Flow A4 Saved")
        }),
        "switching flow while save in flight must preserve target flow edits and update saved entry"
    );

    // 3. EnvironmentsView: env, workspace globals, global profile, and app globals save in-flight preservation.
    let env_a = seed_environment(&rt, "env-9-a", "ws-9-a", "Env A", Some(EnvColor::Green));
    let env_b = seed_environment(&rt, "env-9-b", "ws-9-a", "Env B", Some(EnvColor::Blue));
    let prof_a = global_profile_save(
        rt.state(),
        SaveGlobalProfileInput {
            id: String::new(),
            name: "Prof A".into(),
            color: EnvColor::Teal,
            is_active: false,
            proxy_mode: ProfileProxyMode::Inherit,
            proxy_url: String::new(),
            no_proxy: None,
            ca_bundle_path: None,
            verify_tls: None,
            variables: Vec::new(),
            position: 0,
            base_revision: None,
            confirm_host_change: false,
        },
    )
    .expect("seed prof a");

    let (env_view, env_vis) =
        cx.add_window_view(|window, cx| EnvironmentsView::new(Some("ws-9-a".into()), window, cx));
    env_vis.update(|_, cx| env_view.update(cx, |v, cx| v.reload_global_context(cx)));
    assert!(wait_for(env_vis, &|cx| {
        let v = env_view.read(cx);
        v.environments.len() == 2 && !v.global_profiles.is_empty() && v.globals_dto.is_some()
    }));

    // 3a. Environment in-flight edit on same env preserves new edit + advances revision.
    let env_a_rev0 = env_a.revision.clone();
    env_vis.update(|window, cx| {
        env_view.update(cx, |v, cx| {
            v.select_env(env_a.id.clone(), cx);
            v.sync_inputs(window, cx);
            v.env_draft_vars.push(var_row("K1", "V1", false));
            v.save_env(cx);
            // Type a new env name and add K2 while save_env is in flight:
            v.env_name_input
                .update(cx, |i, cx| i.set_value("Env A InFlight", window, cx));
            v.env_draft_vars.push(var_row("K2", "V2", false));
        });
    });
    assert!(
        wait_for(env_vis, &|cx| {
            let v = env_view.read(cx);
            v.env_draft_revision.as_deref() != Some(env_a_rev0.as_str())
                && v.env_dirty
                && v.env_draft_name == "Env A InFlight"
                && v.env_draft_vars.len() == 2
        }),
        "in-flight env edit must preserve K2 and name while updating env_draft_revision"
    );
    // Switching to Env B while Env A's second save is in flight preserves Env B's draft.
    env_vis.update(|window, cx| {
        env_view.update(cx, |v, cx| {
            v.save_env(cx);
            v.select_env(env_b.id.clone(), cx);
            v.sync_inputs(window, cx);
            v.env_name_input
                .update(cx, |i, cx| i.set_value("Env B Edited", window, cx));
        });
    });
    assert!(wait_for(env_vis, &|cx| {
        let v = env_view.read(cx);
        v.selected_env_id.as_deref() == Some(env_b.id.as_str())
            && v.env_draft_name == "Env B Edited"
            && v.env_dirty
            && v.environments
                .iter()
                .any(|e| e.id == env_a.id && e.name == "Env A InFlight" && e.variables.len() == 2)
    }));

    // 3b. Workspace globals, Global profile, and App globals in-flight edits preserve draft + advance revision.
    let globals_rev0 = env_vis.read(|cx| {
        env_view
            .read(cx)
            .globals_dto
            .as_ref()
            .unwrap()
            .revision
            .clone()
    });
    let prof_rev0 = prof_a.revision.clone();
    let app_globals_rev0 = env_vis.read(|cx| {
        env_view
            .read(cx)
            .app_globals_dto
            .as_ref()
            .unwrap()
            .revision
            .clone()
    });
    env_vis.update(|window, cx| {
        env_view.update(cx, |v, cx| {
            v.globals_draft.push(var_row("G1", "1", false));
            v.save_globals(cx);
            v.globals_draft.push(var_row("G2", "2", false));

            v.select_profile(prof_a.id.clone(), cx);
            v.sync_inputs(window, cx);
            v.profile_draft_vars.push(var_row("P1", "1", false));
            v.save_profile(false, cx);
            v.profile_name_input
                .update(cx, |i, cx| i.set_value("Prof A InFlight", window, cx));

            v.app_globals_draft.push(var_row("AG1", "1", false));
            v.save_app_globals(false, cx);
            v.app_globals_draft.push(var_row("AG2", "2", false));
        });
    });
    assert!(
        wait_for(env_vis, &|cx| {
            let v = env_view.read(cx);
            v.globals_dto
                .as_ref()
                .is_some_and(|g| g.revision != globals_rev0)
                && v.globals_dirty
                && v.globals_draft.len() == 2
                && v.profile_draft_revision.as_deref() != Some(prof_rev0.as_str())
                && v.profile_dirty
                && v.profile_draft_name == "Prof A InFlight"
                && v.app_globals_dto
                    .as_ref()
                    .is_some_and(|g| g.revision != app_globals_rev0)
                && v.app_globals_dirty
                && v.app_globals_draft.len() == 2
        }),
        "in-flight globals/profile/app_globals edits must preserve drafts, stay dirty, and advance revisions"
    );

    rt.shutdown_blocking();
}
