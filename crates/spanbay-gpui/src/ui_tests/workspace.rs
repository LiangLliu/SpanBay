//! Workspaces: switch, create, rename, delete, the unsaved-edit guard and global context.

use super::support::*;

#[gpui_kit::test]
fn workspace_switcher_create_cancel_and_counts_lifecycle(cx: &mut TestAppContext) {
    let rt = open_runtime(cx);
    workspace_create(rt.state(), "ws-init".into(), "Initial".into()).expect("workspace");

    let (shell, visual) = mount_shell(cx);
    visual.run_until_parked();

    visual.update(|window, cx| {
        // 1. Open New Workspace modal -> renders modal dialog cleanly, blank submit rejected, cancel closes.
        shell.update(cx, |s, cx| s.open_new_workspace_modal(window, cx));
        assert!(shell.read(cx).new_workspace_input.is_some());
        redraw(window, cx);
        assert!(
            !shell.update(cx, |s, cx| s.submit_create_workspace(cx)),
            "blank workspace name must not submit"
        );
        assert!(
            shell.read(cx).new_workspace_input.is_some(),
            "modal stays open when submit is rejected"
        );

        shell.update(cx, |s, cx| s.cancel_create_workspace(cx));
        assert!(shell.read(cx).new_workspace_input.is_none());

        // 2. Re-open modal, type a valid name, and submit -> creates, switches, populates counts, closes modal.
        shell.update(cx, |s, cx| s.open_new_workspace_modal(window, cx));
        let input = shell
            .read(cx)
            .new_workspace_input
            .clone()
            .expect("new workspace modal input");
        input.update(cx, |st, cx| st.set_value("Payments API", window, cx));
        assert!(shell.update(cx, |s, cx| s.submit_create_workspace(cx)));
        assert!(shell.read(cx).new_workspace_input.is_none());
        window.refresh();
    });

    // Wait for blocking workspace_create task to land on foreground shell.
    expect_soon(visual, |visual| {
        visual.update(|_window, cx| {
            shell
                .read(cx)
                .state
                .workspaces
                .iter()
                .any(|w| w.name == "Payments API")
        })
    });

    visual.update(|window, cx| {
        let s = shell.read(cx);
        let created = s
            .state
            .workspaces
            .iter()
            .find(|w| w.name == "Payments API")
            .expect("created workspace must appear in shell state");
        assert_eq!(
            s.state.active_workspace_id.as_deref(),
            Some(created.id.as_str()),
            "newly created workspace must become active"
        );
        assert!(
            s.workspace_counts.contains_key(created.id.as_str()),
            "workspace counts must refresh immediately after creation"
        );
        redraw(window, cx);
    });

    rt.shutdown_blocking();
}

#[gpui_kit::test]
fn no_workspace_blocks_create_and_empty_state_opens_new_workspace_dialog(cx: &mut TestAppContext) {
    use gpui_kit::Modifiers;

    // In-memory runtimes are not seeded with a default workspace.
    let rt = open_runtime(cx);
    let (shell, visual) = mount_shell(cx);
    visual.run_until_parked();

    for module in [NavModule::Mock, NavModule::Flows, NavModule::Environments] {
        visual.update(|window, cx| {
            shell.update(cx, |s, cx| s.navigate(module, cx));
            redraw(window, cx);
        });
    }
    visual.run_until_parked();
    visual.update(|window, cx| {
        let modules = &shell.read(cx).modules;
        let (mock, flows, envs) = (
            modules.mock.clone().expect("mock mounted"),
            modules.flows.clone().expect("flows mounted"),
            modules.environments.clone().expect("environments mounted"),
        );
        assert!(!mock.update(cx, |m, cx| m.handle_new_shortcut(window, cx)));
        mock.update(cx, |m, cx| m.open_create_server_modal(window, cx));
        assert!(mock.read(cx).active_modal.is_none());
        assert!(!flows.update(cx, |f, cx| f.handle_new_shortcut(window, cx)));
        flows.update(cx, |f, cx| f.open_create_flow_modal(window, cx));
        assert!(flows.read(cx).active_modal.is_none());
        assert!(!envs.update(cx, |e, cx| e.handle_new_shortcut(window, cx)));
        envs.update(cx, |e, cx| e.open_create_env_modal(window, cx));
        assert!(envs.read(cx).active_modal.is_none());
    });

    // "Create workspace" inside a module bubbles NewWorkspace up to the shell, both from a
    // module with its own focus handle (Mock) and one anchored per frame (Flows).
    for module in [NavModule::Mock, NavModule::Flows] {
        visual.update(|window, cx| {
            shell.update(cx, |s, cx| {
                s.cancel_create_workspace(cx);
                s.navigate(module, cx);
            });
            redraw(window, cx);
        });
        let at = test_bounds(visual, "no-workspace-create")
            .expect("no-workspace state drawn")
            .center();
        visual.simulate_click(at, Modifiers::none());
        visual.run_until_parked();
        visual.update(|_, cx| {
            let s = shell.read(cx);
            assert!(
                s.new_workspace_input.is_some(),
                "{module:?} opens New Workspace"
            );
            assert!(s.workspace_rename_id.is_none());
        });
    }

    rt.shutdown_blocking();
}

#[gpui_kit::test]
fn workspace_rename_and_delete_lifecycle(cx: &mut TestAppContext) {
    use spanbay_desktop::core::app::{tab_session_load, workspace_list};
    use spanbay_desktop::state::ToastKind;

    use crate::views::requests::NewRequestKind;

    let rt = open_runtime(cx);
    workspace_create(rt.state(), "ws-a".into(), "Alpha".into()).expect("ws a");
    workspace_create(rt.state(), "ws-b".into(), "Beta".into()).expect("ws b");
    let (shell, visual) = mount_shell(cx);
    visual.run_until_parked();
    let wait_for = |visual: &mut gpui_kit::VisualTestContext, done: &dyn Fn(&AppShell) -> bool| {
        poll_until(visual, |visual| visual.update(|_, cx| done(shell.read(cx))))
    };

    // Rename the current workspace through the name dialog.
    visual.update(|window, cx| {
        shell.update(cx, |s, cx| {
            s.switch_workspace("ws-a".into(), cx);
            s.open_rename_workspace_modal("ws-a".into(), window, cx);
        });
        let input = shell.read(cx).new_workspace_input.clone().expect("dialog");
        assert_eq!(input.read(cx).value().as_ref(), "Alpha", "prefilled");
        input.update(cx, |st, cx| st.set_value("Payments", window, cx));
        assert!(shell.update(cx, |s, cx| s.submit_create_workspace(cx)));
    });
    assert!(wait_for(visual, &|s| s.state.workspaces.iter().any(|w| w
        .id
        .as_str()
        == "ws-a"
        && w.name == "Payments")));
    assert_eq!(
        workspace_list(rt.state()).expect("list").len(),
        2,
        "rename does not create a workspace"
    );

    // An open request tab in the doomed workspace: switching away queues a background save
    // of its tab session, which must not run against the deleted workspace.
    let (requests, session_lock) = visual.update(|window, cx| {
        shell.update(cx, |s, cx| s.navigate(NavModule::Requests, cx));
        let requests = shell
            .read(cx)
            .modules
            .requests
            .clone()
            .expect("requests mounted");
        requests.update(cx, |r, cx| {
            r.open_new_request_tab(NewRequestKind::Http, None, None, window, cx);
        });
        assert!(!requests.read(cx).tabs.is_empty(), "request tab open");
        redraw(window, cx);
        let session_lock = requests.read(cx).tab_session_write_lock();
        (requests, session_lock)
    });
    expect_soon(visual, |visual| {
        visual.read(|cx| requests.read(cx).pending_task_count() == 0)
    });

    // Deleting the current workspace switches to the other one and removes it.
    visual.update(|_, cx| {
        shell.update(cx, |s, cx| s.request_delete_workspace("ws-a".into(), cx));
    });
    assert!(wait_for(visual, &|s| s.workspace_delete.is_some()));
    visual.update(|window, cx| {
        redraw(window, cx);
        assert_eq!(
            shell
                .read(cx)
                .workspace_delete
                .as_ref()
                .map(|d| d.name.as_str()),
            Some("Payments")
        );
    });
    // Hold the session write lock so the switch's save is still pending when the delete is
    // issued: the delete must neither overtake it nor let it write to the deleted workspace.
    let held = session_lock
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    visual.update(|_, cx| {
        let pending_before = shell.read(cx).pending_tasks.len();
        shell.update(cx, |s, cx| s.confirm_delete_workspace(cx));
        assert!(
            shell.read(cx).pending_tasks.len() > pending_before,
            "delete is queued"
        );
        assert_eq!(
            shell.read(cx).state.active_workspace_id.as_deref(),
            Some("ws-b")
        );
    });
    visual.run_until_parked();
    assert!(
        workspace_list(rt.state())
            .expect("list")
            .iter()
            .any(|ws| ws.id.as_str() == "ws-a")
    );
    drop(held);
    expect_soon(visual, |visual| {
        visual.read(|cx| {
            let shell = shell.read(cx);
            shell.state.workspaces.len() == 1 && requests.read(cx).pending_task_count() == 0
        })
    });
    let remaining = workspace_list(rt.state()).expect("list");
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].id.as_str(), "ws-b");
    visual.update(|_, cx| {
        let pending = crate::ui::take_toasts(cx);
        let s = shell.read(cx);
        assert!(
            !pending.iter().any(|(kind, _)| *kind == ToastKind::Error)
                && !s.state.toasts.iter().any(|t| t.kind == ToastKind::Error),
            "deleting a workspace with open tabs raises no error: {pending:?}"
        );
    });
    assert!(
        tab_session_load(rt.state(), "ws-a")
            .expect("load")
            .is_none(),
        "no tab session left for the deleted workspace"
    );

    // The last workspace cannot be deleted.
    visual.update(|_, cx| {
        shell.update(cx, |s, cx| s.request_delete_workspace("ws-b".into(), cx));
    });
    visual.run_until_parked();
    visual.update(|_, cx| assert!(shell.read(cx).workspace_delete.is_none()));

    rt.shutdown_blocking();
}

#[gpui_kit::test]
fn workspace_switch_with_unsaved_edits_asks_first_and_confirm_switches(cx: &mut TestAppContext) {
    use std::sync::atomic::Ordering;

    let rt = open_runtime(cx);
    let ws_a = workspace_create(rt.state(), "ws-guard-a".into(), "Alpha".into()).expect("ws alpha");
    let ws_b = workspace_create(rt.state(), "ws-guard-b".into(), "Beta".into()).expect("ws beta");
    let (a, b) = (ws_a.id.as_str().to_owned(), ws_b.id.as_str().to_owned());
    let (shell, visual) = mount_shell(cx);

    visual.update(|window, cx| {
        shell.update(cx, |s, cx| {
            s.switch_workspace(a.clone(), cx);
            s.navigate(NavModule::Environments, cx);
        });
        redraw(window, cx);
    });
    visual.run_until_parked();

    // An unsaved environment draft blocks a silent switch; the draft and workspace stay.
    visual.update(|window, cx| {
        let switched = shell.update(cx, |s, cx| {
            let env = s
                .modules
                .environments
                .clone()
                .expect("mounted EnvironmentsView");
            env.update(cx, |e, _| {
                e.env_dirty = true;
                e.env_draft_name = "Draft".to_owned();
            });
            s.request_switch_workspace(b.clone(), None, window, cx)
        });
        assert!(
            !switched,
            "unsaved edits must not be discarded by a workspace switch"
        );
        let s = shell.read(cx);
        assert_eq!(s.state.active_workspace_id.as_deref(), Some(a.as_str()));
        let guard = s.quit_confirm.as_ref().expect("switch guard dialog");
        assert_eq!(
            guard.switch_to.as_ref().map(|w| w.workspace_id.as_str()),
            Some(b.as_str())
        );
        assert!(guard.is_destructive());
        assert!(
            s.modules
                .environments
                .as_ref()
                .is_some_and(|e| e.read(cx).env_dirty)
        );
        redraw(window, cx);
    });

    // Cancel changes nothing.
    visual.update(|_, cx| {
        assert!(shell.update(cx, |s, cx| s.dismiss_quit_confirm(cx)));
        assert_eq!(
            shell.read(cx).state.active_workspace_id.as_deref(),
            Some(a.as_str())
        );
    });

    // Confirming performs the switch and never arms quitting.
    visual.update(|window, cx| {
        shell.update(cx, |s, cx| {
            assert!(!s.request_switch_workspace(b.clone(), None, window, cx));
            s.confirm_guard_dialog(window, cx);
        });
        let s = shell.read(cx);
        assert!(s.quit_confirm.is_none());
        assert_eq!(s.state.active_workspace_id.as_deref(), Some(b.as_str()));
        assert!(!s.allow_close_flag().load(Ordering::SeqCst));
    });

    rt.shutdown_blocking();
}

#[gpui_kit::test]
fn active_environment_single_source_workspace_persistence_flows_and_quick_edit(
    cx: &mut TestAppContext,
) {
    use spanbay_desktop::core::app::VariableScope;
    use spanbay_desktop::core::model::EnvColor;

    let rt = open_runtime(cx);

    let ws_a = workspace_create(rt.state(), "ws-sync-a".into(), "Alpha".into()).expect("ws alpha");
    let ws_b = workspace_create(rt.state(), "ws-sync-b".into(), "Beta".into()).expect("ws beta");
    let (a, b) = (ws_a.id.as_str(), ws_b.id.as_str());
    let env_a_dev = seed_environment(&rt, "env-a-dev", a, "Dev", Some(EnvColor::Green));
    let env_a_prod = seed_environment(&rt, "env-a-prod", a, "Prod", Some(EnvColor::Red));
    let env_b_stg = seed_environment(&rt, "env-b-stg", b, "Staging", Some(EnvColor::Amber));

    let (shell, visual) = mount_shell(cx);

    let wait_for = |visual: &mut gpui_kit::VisualTestContext,
                    pred: &dyn Fn(&gpui_kit::App) -> bool| {
        poll_until(visual, |visual| visual.update(|_, cx| pred(cx)))
    };

    // Mount Requests, Environments, and Flows modules.
    for module in [
        NavModule::Requests,
        NavModule::Environments,
        NavModule::Flows,
    ] {
        visual.update(|window, cx| {
            shell.update(cx, |s, cx| s.navigate(module, cx));
            redraw(window, cx);
        });
        visual.run_until_parked();
    }

    // Switch to Alpha and set active env to Prod -> all three modules sync immediately.
    visual.update(|window, cx| {
        shell.update(cx, |s, cx| {
            s.switch_workspace(ws_a.id.as_str().to_owned(), cx);
            s.set_active_environment(Some(env_a_prod.id.clone()), cx);
        });
        redraw(window, cx);
    });
    visual.update(|_, cx| {
        let s = shell.read(cx);
        assert_eq!(s.state.active_environment_id.as_deref(), Some("env-a-prod"));
        assert_eq!(
            s.local_ui
                .active_environment_for(ws_a.id.as_str())
                .as_deref(),
            Some("env-a-prod")
        );
        assert_eq!(
            s.modules
                .requests
                .as_ref()
                .expect("req")
                .read(cx)
                .active_env_id
                .as_deref(),
            Some("env-a-prod")
        );
        assert_eq!(
            s.modules
                .environments
                .as_ref()
                .expect("env")
                .read(cx)
                .active_env_id
                .as_deref(),
            Some("env-a-prod")
        );
        let fl = s.modules.flows.as_ref().expect("flows").read(cx);
        assert!(!fl.env_pinned);
        assert_eq!(fl.selected_env_id.as_deref(), Some("env-a-prod"));
    });

    // Pin Flows to Dev -> switching workspace active env does NOT override pinned Flows.
    visual.update(|window, cx| {
        shell.update(cx, |s, cx| {
            let fl = s.modules.flows.as_ref().expect("flows");
            fl.update(cx, |f, cx| {
                f.env_pinned = true;
                f.selected_env_id = Some(env_a_dev.id.clone());
                cx.notify();
            });
            s.set_active_environment(None, cx);
        });
        window.refresh();
    });
    visual.update(|_, cx| {
        let s = shell.read(cx);
        assert_eq!(
            s.modules
                .requests
                .as_ref()
                .expect("req")
                .read(cx)
                .active_env_id,
            None
        );
        assert_eq!(
            s.modules
                .flows
                .as_ref()
                .expect("flows")
                .read(cx)
                .selected_env_id
                .as_deref(),
            Some("env-a-dev"),
            "pinned Flow environment must not change when workspace active env changes"
        );
    });

    // Remember Alpha = Prod, switch to Beta = Staging, switch back to Alpha -> restores Prod.
    visual.update(|window, cx| {
        shell.update(cx, |s, cx| {
            s.set_active_environment(Some(env_a_prod.id.clone()), cx);
            s.switch_workspace(ws_b.id.as_str().to_owned(), cx);
            s.set_active_environment(Some(env_b_stg.id.clone()), cx);
            s.switch_workspace(ws_a.id.as_str().to_owned(), cx);
        });
        window.refresh();
    });
    visual.update(|_, cx| {
        let s = shell.read(cx);
        assert_eq!(
            s.state.active_environment_id.as_deref(),
            Some("env-a-prod"),
            "switching back to Alpha must restore Alpha's remembered active environment"
        );
        assert_eq!(
            s.local_ui
                .active_environment_for(ws_b.id.as_str())
                .as_deref(),
            Some("env-b-stg")
        );
    });

    // Requests Quick Edit popover: detect unresolved {{MISSING_HOST}} and resolve via quick_save_variable.
    visual.update(|window, cx| {
        shell.update(cx, |s, cx| s.navigate(NavModule::Requests, cx));
        let req = shell
            .read(cx)
            .modules
            .requests
            .clone()
            .expect("mounted RequestsView");
        req.update(cx, |r, cx| {
            r.handle_new_tab_shortcut(window, cx);
            if let Some(tab) = r.active_req_mut() {
                tab.draft.url = "https://{{MISSING_HOST}}/v1/ping".to_owned();
            }
            r.url_input.update(cx, |inp, cx| {
                inp.set_value("https://{{MISSING_HOST}}/v1/ping", window, cx);
            });
            cx.notify();
        });
        redraw(window, cx);
        assert_eq!(
            req.read(cx).active_request_unresolved_vars(),
            vec!["MISSING_HOST".to_owned()]
        );
        req.update(cx, |r, cx| {
            r.quick_save_variable(
                "MISSING_HOST".into(),
                "api.demo.local".into(),
                VariableScope::Global,
                cx,
            );
        });
    });
    assert!(
        wait_for(visual, &|cx| {
            shell
                .read(cx)
                .modules
                .requests
                .as_ref()
                .is_some_and(|r| r.read(cx).active_request_unresolved_vars().is_empty())
        }),
        "quick_save_variable must define MISSING_HOST and clear unresolved list"
    );

    rt.shutdown_blocking();
}

#[gpui_kit::test]
fn global_context_profiles_vault_inline_dotenv_and_unsaved_guard_lifecycle(
    cx: &mut TestAppContext,
) {
    use spanbay_desktop::core::llm::wire::AuthStyle;
    use spanbay_desktop::core::model::settings::Language;
    use spanbay_desktop::core::model::{EnvColor, ProfileProxyMode};

    use crate::ui::apply_language;
    use crate::views::environments::state::{
        EnvModal, EnvResourceTab, PendingNavTransition, VarEditTarget,
    };

    let rt = open_runtime(cx);
    workspace_create(rt.state(), "ws-global-ui".into(), "Global UI WS".into()).expect("create ws");

    cx.update(|cx| {
        apply_language(Language::ZhCn, cx);
    });

    let (shell, visual) = mount_shell(cx);

    let wait_for = |visual: &mut gpui_kit::VisualTestContext,
                    pred: &dyn Fn(&gpui_kit::App) -> bool| {
        poll_until(visual, |visual| visual.update(|_, cx| pred(cx)))
    };

    // Mount EnvironmentsView inside AppShell.
    visual.update(|window, cx| {
        shell.update(cx, |s, cx| s.navigate(NavModule::Environments, cx));
        redraw(window, cx);
    });
    assert!(
        wait_for(visual, &|cx| shell.read(cx).modules.environments.is_some()),
        "EnvironmentsView should mount"
    );
    let env_view = visual.update(|_, cx| {
        shell
            .read(cx)
            .modules
            .environments
            .clone()
            .expect("mounted EnvironmentsView")
    });

    // 1. Create, configure, save, and activate a Global Profile; verify AppShell titlebar sync.
    visual.update(|window, cx| {
        env_view.update(cx, |v, cx| {
            v.open_create_profile_modal(window, cx);
            v.new_profile_name_input
                .update(cx, |s, cx| s.set_value("Office VPN", window, cx));
            v.create_profile_from_modal(cx);
        });
        window.refresh();
    });
    assert!(
        wait_for(visual, &|cx| {
            env_view.read(cx).global_profiles.len() == 1
                && env_view.read(cx).selected_profile_id.is_some()
        }),
        "Global Profile should be created and selected"
    );
    let prof_id = visual.update(|_, cx| {
        env_view
            .read(cx)
            .selected_profile_id
            .clone()
            .expect("selected profile id")
    });
    visual.update(|window, cx| {
        env_view.update(cx, |v, cx| {
            v.profile_draft_color = EnvColor::Teal;
            v.profile_draft_proxy_mode = ProfileProxyMode::Custom;
            v.profile_proxy_input
                .update(cx, |s, cx| s.set_value("http://127.0.0.1:8888", window, cx));
            v.profile_draft_vars
                .push(var_row("API_HOST", "https://vpn.internal", false));
            v.save_profile(false, cx);
        });
        window.refresh();
    });
    assert!(
        wait_for(visual, &|cx| {
            let v = env_view.read(cx);
            !v.profile_dirty
                && v.global_profiles
                    .iter()
                    .any(|p| p.id == prof_id && p.proxy_url == "http://127.0.0.1:8888")
        }),
        "Global Profile edits should persist"
    );
    visual.update(|window, cx| {
        env_view.update(cx, |v, cx| v.activate_profile(Some(prof_id.clone()), cx));
        window.refresh();
    });
    assert!(
        wait_for(visual, &|cx| {
            shell.read(cx).global_context.as_ref().is_some_and(|snap| {
                snap.active_profile.as_ref().map(|p| p.id.as_str()) == Some(prof_id.as_str())
                    && snap.effective_proxy == "http://127.0.0.1:8888"
            }) && env_view
                .read(cx)
                .global_profiles
                .iter()
                .any(|p| p.id == prof_id && p.is_active)
        }),
        "Activating a Global Profile must sync AppShell.global_context via GlobalContextChanged"
    );
    // Draw titlebar pill + Global Profiles panel in both zh-CN and en.
    visual.update(|window, cx| {
        redraw(window, cx);
        apply_language(Language::En, cx);
        redraw(window, cx);
        apply_language(Language::ZhCn, cx);
    });

    // 2. Global Vault: add plain + secret vars, link a Provider via {{global.RELAY_URL}},
    //    verify static reference count & host-change confirmation modal.
    visual.update(|window, cx| {
        env_view.update(cx, |v, cx| {
            v.open_resource_tab(EnvResourceTab::GlobalVault, cx);
            v.app_globals_draft
                .push(var_row("RELAY_URL", "https://relay-a.example.com", false));
            v.app_globals_draft
                .push(var_row("RELAY_KEY", "sk-global-secret-1234", true));
            v.save_app_globals(false, cx);
        });
        window.refresh();
    });
    assert!(
        wait_for(visual, &|cx| {
            let v = env_view.read(cx);
            !v.app_globals_dirty
                && v.app_globals_dto.as_ref().is_some_and(|dto| {
                    dto.variables.iter().any(|var| {
                        var.key == "RELAY_KEY"
                            && var.is_secret
                            && var.has_secret
                            && var.value.is_none()
                    })
                })
        }),
        "Global Vault secret must persist redacted (has_secret=true, value=None)"
    );

    seed_openai_provider(
        &rt,
        "GlobalRefRelay",
        "custom",
        "{{global.RELAY_URL}}",
        AuthStyle::Bearer,
    );

    visual.update(|_, cx| {
        env_view.update(cx, |v, cx| v.reload_global_context(cx));
    });
    assert!(
        wait_for(visual, &|cx| {
            env_view
                .read(cx)
                .app_globals_dto
                .as_ref()
                .and_then(|dto| dto.references.get("RELAY_URL"))
                .is_some_and(|u| u.total >= 1 && !u.providers.is_empty())
        }),
        "Global Vault must report static Provider reference count for RELAY_URL"
    );

    // Changing RELAY_URL host without confirmation must trigger ConfirmGlobalHostChange modal.
    visual.update(|window, cx| {
        env_view.update(cx, |v, cx| {
            if let Some(row) = v
                .app_globals_draft
                .iter_mut()
                .find(|r| r.key == "RELAY_URL")
            {
                row.value = Some("https://relay-b.example.org".into());
            }
            v.app_globals_dirty = true;
            v.save_app_globals(false, cx);
        });
        window.refresh();
    });
    assert!(
        wait_for(visual, &|cx| {
            matches!(
                env_view.read(cx).active_modal,
                Some(EnvModal::ConfirmGlobalHostChange { for_profile: false })
            )
        }),
        "Changing host of a Provider-referenced global var must require confirmation"
    );
    visual.update(|window, cx| {
        redraw(window, cx);
        env_view.update(cx, |v, cx| v.save_app_globals(true, cx));
    });
    assert!(
        wait_for(visual, &|cx| {
            let v = env_view.read(cx);
            !v.app_globals_dirty && v.active_modal.is_none()
        }),
        "Confirming host change must save Global Vault and close modal"
    );

    // 3. Inline editing, Local Override, Bulk `.env` apply, 3-way unsaved guard & Cmd+S save.
    visual.update(|window, cx| {
        env_view.update(cx, |v, cx| {
            v.open_resource_tab(EnvResourceTab::Environments, cx);
            v.create_env(cx);
        });
        window.refresh();
    });
    assert!(
        wait_for(visual, &|cx| env_view.read(cx).environments.len() == 1),
        "workspace env should be created"
    );
    visual.update(|window, cx| {
        env_view.update(cx, |v, cx| {
            v.env_draft_vars
                .push(var_row("BASE_URL", "https://dev.example.com", false));
            v.start_inline_edit(VarEditTarget::WorkspaceEnv, 0, window, cx);
            v.inline_val_input.update(cx, |s, cx| {
                s.set_value("https://dev2.example.com", window, cx)
            });
            v.inline_local_input
                .update(cx, |s, cx| s.set_value("http://127.0.0.1:4000", window, cx));
            v.commit_inline_edit(cx);
        });
        redraw(window, cx);
    });
    visual.update(|_, cx| {
        let v = env_view.read(cx);
        assert!(v.env_dirty);
        assert_eq!(
            v.env_draft_vars[0].value.as_deref(),
            Some("https://dev2.example.com")
        );
        assert_eq!(
            v.env_draft_vars[0].local_value.as_deref(),
            Some("http://127.0.0.1:4000")
        );
    });

    // Bulk `.env` mode with auto-secret marking.
    visual.update(|window, cx| {
        env_view.update(cx, |v, cx| {
            v.enter_dotenv_mode(VarEditTarget::WorkspaceEnv, window, cx);
            v.dotenv_editor.update(cx, |ed, cx| {
                ed.set_value(
                    "BASE_URL=https://dev2.example.com\nAPI_TOKEN=tok-9999\n",
                    window,
                    cx,
                );
            });
            v.dotenv_secret_keys.insert("API_TOKEN".to_owned());
            v.apply_dotenv_to_draft(VarEditTarget::WorkspaceEnv, cx);
        });
        redraw(window, cx);
    });
    visual.update(|_, cx| {
        let v = env_view.read(cx);
        assert!(!v.dotenv_mode);
        let base = v
            .env_draft_vars
            .iter()
            .find(|r| r.key == "BASE_URL")
            .expect("BASE_URL preserved");
        assert_eq!(
            base.local_value.as_deref(),
            Some("http://127.0.0.1:4000"),
            "applying plain .env must preserve existing local_value override"
        );
        let tok = v
            .env_draft_vars
            .iter()
            .find(|r| r.key == "API_TOKEN")
            .expect("API_TOKEN added");
        assert!(tok.is_secret && tok.has_secret);
    });

    // 3-way unsaved guard blocks transition while dirty; save_active_draft persists cleanly.
    visual.update(|window, cx| {
        env_view.update(cx, |v, cx| {
            v.request_transition(
                PendingNavTransition::ResourceTab(EnvResourceTab::Globals),
                cx,
            );
        });
        redraw(window, cx);
    });
    visual.update(|_, cx| {
        assert!(
            matches!(
                env_view.read(cx).active_modal,
                Some(EnvModal::UnsavedGuard { .. })
            ),
            "dirty draft transition must open 3-way UnsavedGuard modal"
        );
    });
    visual.update(|window, cx| {
        env_view.update(cx, |v, cx| {
            v.active_modal = None;
            v.save_active_draft(cx);
        });
        window.refresh();
    });
    assert!(
        wait_for(visual, &|cx| !env_view.read(cx).env_dirty),
        "save_active_draft (Cmd+S path) must persist dirty environment"
    );

    rt.shutdown_blocking();
}

#[gpui_kit::test]
fn environments_unsaved_guard_save_and_switch_async_and_host_confirm(cx: &mut TestAppContext) {
    use spanbay_desktop::core::app::{
        EnvironmentVariableInput, SaveAppGlobalsInput, app_globals_save,
    };
    use spanbay_desktop::core::llm::wire::AuthStyle;

    use crate::views::environments::EnvironmentsView;
    use crate::views::environments::state::{EnvModal, EnvResourceTab, PendingNavTransition};

    let rt = open_runtime(cx);
    workspace_create(rt.state(), "ws-guard-10".into(), "Guard WS".into()).expect("create ws");
    let _env = seed_environment(&rt, "env-10", "ws-guard-10", "Staging", None);
    app_globals_save(
        rt.state(),
        SaveAppGlobalsInput {
            variables: vec![EnvironmentVariableInput {
                id: None,
                key: "GUARD_HOST".into(),
                value: Some("https://host-a.example.com".into()),
                local_value: None,
                is_secret: false,
                enabled: true,
                note: String::new(),
            }],
            base_revision: None,
            confirm_host_change: false,
        },
    )
    .expect("seed initial GUARD_HOST");
    seed_openai_provider(
        &rt,
        "GuardRelay",
        "custom",
        "{{global.GUARD_HOST}}",
        AuthStyle::Bearer,
    );

    let (view, visual) = cx.add_window_view(|window, cx| {
        EnvironmentsView::new(Some("ws-guard-10".into()), window, cx)
    });
    assert!(
        wait_for(visual, &|cx| !view.read(cx).environments.is_empty()),
        "environment should load"
    );

    let click_btn = |visual: &mut gpui_kit::VisualTestContext, selector: &str| {
        let pt = test_bounds(visual, selector)
            .unwrap_or_else(|| panic!("missing bounds for {selector}"))
            .center();
        visual.simulate_mouse_down(pt, gpui_kit::MouseButton::Left, gpui_kit::Modifiers::none());
        visual.simulate_mouse_up(pt, gpui_kit::MouseButton::Left, gpui_kit::Modifiers::none());
        draw(visual);
    };

    // 1. Blank environment name fails validation: Save & Switch must stay on Environments draft.
    visual.update(|window, cx| {
        let name_inp = view.read(cx).env_name_input.clone();
        name_inp.update(cx, |i, cx| i.set_value("", window, cx));
        view.update(cx, |v, cx| {
            v.env_dirty = true;
            v.request_transition(
                PendingNavTransition::ResourceTab(EnvResourceTab::Globals),
                cx,
            );
        });
        redraw(window, cx);
    });
    click_btn(visual, "env-unsaved-save");
    visual.update(|_, cx| {
        let v = view.read(cx);
        assert_eq!(v.resource_tab, EnvResourceTab::Environments);
        assert!(v.env_dirty);
    });

    // 2. Valid edit: Save & Switch saves asynchronously and switches to Globals only after Ok.
    visual.update(|window, cx| {
        let name_inp = view.read(cx).env_name_input.clone();
        name_inp.update(cx, |i, cx| i.set_value("StagingSaved", window, cx));
        view.update(cx, |v, cx| {
            v.request_transition(
                PendingNavTransition::ResourceTab(EnvResourceTab::Globals),
                cx,
            );
        });
        redraw(window, cx);
    });
    click_btn(visual, "env-unsaved-save");
    assert!(
        wait_for(visual, &|cx| {
            let v = view.read(cx);
            !v.env_dirty && v.resource_tab == EnvResourceTab::Globals
        }),
        "Save & Switch must transition to Globals after save completes"
    );
    visual.update(|_, cx| {
        assert_eq!(view.read(cx).environments[0].name, "StagingSaved");
    });

    // 3. GlobalVault host change needs confirmation: Cancel clears pending transition; Confirm completes it.
    visual.update(|window, cx| {
        view.update(cx, |v, cx| {
            v.open_resource_tab(EnvResourceTab::GlobalVault, cx);
        });
        window.refresh();
    });
    assert!(
        wait_for(visual, &|cx| {
            view.read(cx)
                .app_globals_draft
                .iter()
                .any(|r| r.key == "GUARD_HOST")
        }),
        "initial GUARD_HOST should load into GlobalVault draft"
    );

    visual.update(|window, cx| {
        view.update(cx, |v, cx| {
            if let Some(row) = v
                .app_globals_draft
                .iter_mut()
                .find(|r| r.key == "GUARD_HOST")
            {
                row.value = Some("https://host-b.example.org".into());
            }
            v.app_globals_dirty = true;
            v.request_transition(
                PendingNavTransition::ResourceTab(EnvResourceTab::Cookies),
                cx,
            );
        });
        redraw(window, cx);
    });
    click_btn(visual, "env-unsaved-save");
    assert!(
        wait_for(visual, &|cx| {
            matches!(
                view.read(cx).active_modal,
                Some(EnvModal::ConfirmGlobalHostChange { for_profile: false })
            )
        }),
        "HostChangeNeedsConfirm must open while staying on GlobalVault"
    );
    visual.update(|_, cx| {
        assert_eq!(view.read(cx).resource_tab, EnvResourceTab::GlobalVault);
    });

    // Canceling host-change confirmation clears pending transition so a later manual save stays put.
    click_btn(visual, "glob-host-cancel");
    visual.update(|_, cx| {
        let v = view.read(cx);
        assert!(v.active_modal.is_none());
        assert_eq!(v.resource_tab, EnvResourceTab::GlobalVault);
        view.update(cx, |v, cx| v.save_app_globals(true, cx));
    });
    assert!(
        wait_for(visual, &|cx| !view.read(cx).app_globals_dirty),
        "manual confirmed save after cancel must succeed"
    );
    visual.update(|_, cx| {
        assert_eq!(
            view.read(cx).resource_tab,
            EnvResourceTab::GlobalVault,
            "canceled pending transition must not fire on later manual save"
        );
    });

    // Now repeat Save & Switch and confirm host change -> saves and switches to Cookies!
    visual.update(|window, cx| {
        view.update(cx, |v, cx| {
            if let Some(row) = v
                .app_globals_draft
                .iter_mut()
                .find(|r| r.key == "GUARD_HOST")
            {
                row.value = Some("https://host-c.example.net".into());
            }
            v.app_globals_dirty = true;
            v.request_transition(
                PendingNavTransition::ResourceTab(EnvResourceTab::Cookies),
                cx,
            );
        });
        redraw(window, cx);
    });
    click_btn(visual, "env-unsaved-save");
    assert!(
        wait_for(visual, &|cx| {
            matches!(
                view.read(cx).active_modal,
                Some(EnvModal::ConfirmGlobalHostChange { for_profile: false })
            )
        }),
        "HostChangeNeedsConfirm must re-open"
    );
    click_btn(visual, "glob-host-confirm");
    assert!(
        wait_for(visual, &|cx| {
            let v = view.read(cx);
            !v.app_globals_dirty
                && v.active_modal.is_none()
                && v.resource_tab == EnvResourceTab::Cookies
        }),
        "confirming HostChangeNeedsConfirm must complete Save & Switch transition to Cookies"
    );

    rt.shutdown_blocking();
}
