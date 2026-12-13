//! Keyboard shortcuts dispatched through the full shell and the key recorder.

use super::support::*;

#[gpui_kit::test]
fn all_shortcut_specs_parse_cleanly_in_gpui_on_mac_and_linux(cx: &mut TestAppContext) {
    use spanbay_desktop::shortcuts::{SHORTCUT_SPECS, ShortcutOs};

    use crate::app::actions::bind_keys_and_menus;
    use gpui_kit::{KeyBindingContextPredicate, Keystroke, OperatingSystem};
    use std::collections::BTreeMap;

    for spec in SHORTCUT_SPECS {
        KeyBindingContextPredicate::parse(spec.context).unwrap_or_else(|e| {
            panic!(
                "invalid context predicate `{}` on {}: {e}",
                spec.context, spec.id
            )
        });
        for (os, gpui_os) in [
            (ShortcutOs::Mac, OperatingSystem::Mac),
            (ShortcutOs::Linux, OperatingSystem::Linux),
        ] {
            let key = spec.default_key(os);
            if !key.is_empty() {
                for stroke in key.split_whitespace() {
                    Keystroke::parse_with_os(stroke, gpui_os).unwrap_or_else(|e| {
                        panic!("invalid default key `{key}` on {} ({os:?}): {e}", spec.id)
                    });
                }
            }
            for alias in spec.aliases(os) {
                for stroke in alias.split_whitespace() {
                    Keystroke::parse_with_os(stroke, gpui_os).unwrap_or_else(|e| {
                        panic!("invalid alias `{alias}` on {} ({os:?}): {e}", spec.id)
                    });
                }
            }
        }
    }

    cx.update(|cx| {
        gpui_kit::init(cx);
        bind_keys_and_menus(&BTreeMap::new(), cx);
    });
}

#[gpui_kit::test]
fn shortcuts_dispatch_through_the_full_shell(cx: &mut TestAppContext) {
    use spanbay_desktop::core::app::agent_session_create_impl;
    use spanbay_desktop::core::model::agent::{AgentRunStatus, AgentSessionInput};
    use spanbay_desktop::state::provisional_run_summary;

    use crate::app::actions::bind_keys_and_menus;
    use gpui_kit::{EntityInputHandler as _, Focusable as _};
    use std::collections::BTreeMap;

    let sec = |tail: &str| {
        if cfg!(target_os = "macos") {
            format!("cmd-{tail}")
        } else {
            format!("ctrl-{tail}")
        }
    };

    let rt = open_runtime(cx);
    workspace_create_impl(rt.state(), "ws-shortcuts".into(), "Shortcuts WS".into())
        .expect("create workspace");
    let created_chat = agent_session_create_impl(
        rt.state(),
        AgentSessionInput {
            title: Some("Steer Shortcut Test".into()),
            ..AgentSessionInput::default()
        },
    )
    .expect("create chat session");

    cx.update(|cx| {
        bind_keys_and_menus(&BTreeMap::new(), cx);
    });

    let (shell, visual) = mount_shell(cx);
    visual.run_until_parked();

    let focus_shell = |visual: &mut gpui_kit::VisualTestContext| {
        visual.update(|window, cx| {
            let fh = shell.read(cx).focus_handle(cx);
            fh.focus(window, cx);
            redraw(window, cx);
        });
    };
    draw(visual);

    // 1. Sidebar-aligned module digits: ⌘7=Runs, ⌘8=Providers, ⌘9=Gateway; ⌘[ / ⌘] back/forward.
    visual.simulate_keystrokes(&sec("7"));
    draw(visual);
    assert_eq!(
        visual.update(|_, cx| shell.read(cx).state.active_module),
        NavModule::Runs
    );
    visual.simulate_keystrokes(&sec("8"));
    draw(visual);
    assert_eq!(
        visual.update(|_, cx| shell.read(cx).state.active_module),
        NavModule::Providers
    );
    visual.simulate_keystrokes(&sec("9"));
    draw(visual);
    assert_eq!(
        visual.update(|_, cx| shell.read(cx).state.active_module),
        NavModule::Gateway
    );
    let back_key = if cfg!(target_os = "macos") {
        "cmd-["
    } else {
        "alt-left"
    };
    let fwd_key = if cfg!(target_os = "macos") {
        "cmd-]"
    } else {
        "alt-right"
    };
    visual.simulate_keystrokes(back_key);
    draw(visual);
    assert_eq!(
        visual.update(|_, cx| shell.read(cx).state.active_module),
        NavModule::Providers
    );
    visual.simulate_keystrokes(fwd_key);
    draw(visual);
    assert_eq!(
        visual.update(|_, cx| shell.read(cx).state.active_module),
        NavModule::Gateway
    );

    // 2. ⌘, toggles Settings open and returns to previous module on second press.
    visual.simulate_keystrokes(&sec("3"));
    draw(visual);
    assert_eq!(
        visual.update(|_, cx| shell.read(cx).state.active_module),
        NavModule::Flows
    );
    visual.simulate_keystrokes(&sec(","));
    draw(visual);
    assert_eq!(
        visual.update(|_, cx| shell.read(cx).state.active_module),
        NavModule::Settings
    );
    visual.simulate_keystrokes(&sec(","));
    draw(visual);
    assert_eq!(
        visual.update(|_, cx| shell.read(cx).state.active_module),
        NavModule::Flows
    );

    // 3. ⌘/ toggles shortcuts overlay state flag and Esc dismisses it.
    visual.simulate_keystrokes(&sec("/"));
    draw(visual);
    assert!(visual.update(|_, cx| shell.read(cx).state.shortcuts_overlay_open));
    visual.simulate_keystrokes("escape");
    draw(visual);
    assert!(!visual.update(|_, cx| shell.read(cx).state.shortcuts_overlay_open));

    // 4. ⇧⌘P opens palette pre-seeded with `>` command mode; palette open blocks ⌘1.
    visual.simulate_keystrokes(&sec("6"));
    draw(visual);
    assert_eq!(
        visual.update(|_, cx| shell.read(cx).state.active_module),
        NavModule::Chat
    );
    visual.simulate_keystrokes(&sec("shift-p"));
    draw(visual);
    visual.update(|_, cx| {
        assert!(shell.read(cx).state.palette_open);
        assert!(
            shell
                .read(cx)
                .palette_view
                .read(cx)
                .query_text(cx)
                .starts_with('>')
        );
    });
    visual.simulate_keystrokes(&sec("1"));
    draw(visual);
    assert_eq!(
        visual.update(|_, cx| shell.read(cx).state.active_module),
        NavModule::Chat,
        "CommandPalette ModalOverlay must block nav.1"
    );
    visual.simulate_keystrokes("escape");
    draw(visual);
    assert!(!visual.update(|_, cx| shell.read(cx).state.palette_open));

    // 5. Esc with palette over Requests module modal closes ONLY palette first, then modal.
    focus_shell(visual);
    visual.simulate_keystrokes(&sec("1"));
    draw(visual);
    visual.simulate_keystrokes(&sec("n"));
    draw(visual);
    visual.run_until_parked();
    draw(visual);
    let req_view = visual.update(|_, cx| {
        let rv = shell
            .read(cx)
            .modules
            .requests
            .clone()
            .expect("mounted RequestsView");
        assert!(
            rv.read(cx).new_menu_open,
            "⌘N must open Requests anchored + New menu"
        );
        rv
    });
    for _ in 0..3 {
        visual.simulate_keystrokes("down");
        draw(visual);
    }
    visual.simulate_keystrokes("enter");
    draw(visual);
    visual.update(|_, cx| {
        assert!(
            !req_view.read(cx).new_menu_open,
            "selecting Collection must close + New menu before opening modal"
        );
        assert!(
            req_view.read(cx).active_modal.is_some(),
            "Collection menu entry must open CreateCollection modal"
        );
    });
    // IME Esc guard inside modal_name_input: composing Esc unmarks IME without closing modal.
    visual.update(|window, cx| {
        req_view.update(cx, |r, cx| {
            r.modal_name_input.update(cx, |i, cx| {
                i.focus_handle(cx).focus(window, cx);
                i.replace_and_mark_text_in_range(None, "nihao", None, window, cx);
            });
        });
        redraw(window, cx);
    });
    visual.simulate_keystrokes("escape");
    draw(visual);
    visual.update(|window, cx| {
        let modal_input = req_view.read(cx).modal_name_input.clone();
        let still_marked =
            modal_input.update(cx, |i, cx| i.marked_text_range(window, cx).is_some());
        assert!(!still_marked, "Esc must unmark active IME composition");
        assert!(
            req_view.read(cx).active_modal.is_some(),
            "IME Esc must NOT close outer Requests modal"
        );
    });
    // Open palette over Requests modal, then Esc must close palette ONLY.
    visual.simulate_keystrokes(&sec("k"));
    draw(visual);
    assert!(visual.update(|_, cx| shell.read(cx).state.palette_open));
    visual.simulate_keystrokes("escape");
    draw(visual);
    visual.update(|_, cx| {
        assert!(
            !shell.read(cx).state.palette_open,
            "first Esc must close palette"
        );
        assert!(
            req_view.read(cx).active_modal.is_some(),
            "first Esc over palette must leave underlying Requests modal open"
        );
    });
    // Second Esc closes the Requests modal.
    focus_shell(visual);
    visual.simulate_keystrokes("escape");
    draw(visual);
    assert!(
        visual.update(|_, cx| req_view.read(cx).active_modal.is_none()),
        "second Esc must close Requests modal"
    );

    // 6. Chat composer ⌘↵ steers active run (Conflict #1: Requests RunPrimary must NOT swallow).
    focus_shell(visual);
    visual.simulate_keystrokes(&sec("6"));
    draw(visual);
    let chat_view = visual.update(|window, cx| {
        let cv = shell
            .read(cx)
            .modules
            .chat
            .clone()
            .expect("mounted ChatView");
        cv.update(cx, |v, cx| {
            v.thread.session_id = created_chat.id.clone();
            v.thread.active_run = Some(provisional_run_summary(
                "run-steer-1".into(),
                created_chat.id.clone(),
                AgentRunStatus::Running,
                None,
                None,
                1,
            ));
            v.status_msg = None;
            v.composer.update(cx, |c, cx| {
                c.set_value("steer via shortcut", window, cx);
                c.focus(window, cx);
            });
        });
        redraw(window, cx);
        cv
    });
    visual.simulate_keystrokes(&sec("enter"));
    let steered = poll_until_ticking(visual, |visual| {
        visual.update(|_, cx| chat_view.read(cx).status_msg.is_some())
    });
    assert!(
        steered,
        "Chat composer ⌘↵ / Ctrl+Enter must steer active run instead of being swallowed by Requests"
    );

    // 7. Zoom In / Out / Reset respects AppearanceSettings bounds (10..=26 / 10..=24).
    focus_shell(visual);
    let base_ui = visual.update(|_, cx| shell.read(cx).state.settings.appearance.ui_font_size);
    visual.simulate_keystrokes(&sec("="));
    draw(visual);
    assert_eq!(
        visual.update(|_, cx| shell.read(cx).state.settings.appearance.ui_font_size),
        (base_ui + 1).min(26)
    );
    visual.simulate_keystrokes(&sec("0"));
    draw(visual);
    assert_eq!(
        visual.update(|_, cx| shell.read(cx).state.settings.appearance.ui_font_size),
        15
    );

    rt.shutdown_blocking();
}

#[gpui_kit::test]
fn stale_shortcut_rebinding_silences_previous_override(cx: &mut TestAppContext) {
    use crate::app::actions::{bind_app_shortcuts, bind_keys_and_menus};
    use gpui_kit::Focusable as _;
    use std::collections::BTreeMap;

    let sec = |rest: &str| {
        if cfg!(target_os = "macos") {
            format!("cmd-{rest}")
        } else {
            format!("ctrl-{rest}")
        }
    };
    let rt = open_runtime(cx);
    cx.update(|cx| {
        bind_keys_and_menus(&BTreeMap::new(), cx);
    });
    let (shell, visual) = mount_shell(cx);
    visual.run_until_parked();
    visual.update(|window, cx| {
        let fh = shell.read(cx).focus_handle(cx);
        fh.focus(window, cx);
        redraw(window, cx);
    });

    // Override app.sidebar: default (B) -> secondary-shift-k.
    visual.update(|_, cx| {
        let mut ov = BTreeMap::new();
        ov.insert("app.sidebar".to_owned(), "secondary-shift-k".to_owned());
        bind_app_shortcuts(&ov, cx);
    });
    let initial = visual.update(|_, cx| shell.read(cx).state.sidebar_collapsed);
    visual.simulate_keystrokes(&sec("b"));
    assert_eq!(
        visual.update(|_, cx| shell.read(cx).state.sidebar_collapsed),
        initial,
        "old default secondary-b must not dispatch after override"
    );
    visual.simulate_keystrokes(&sec("shift-k"));
    assert_ne!(
        visual.update(|_, cx| shell.read(cx).state.sidebar_collapsed),
        initial,
        "first override secondary-shift-k must dispatch"
    );

    // Rebind app.sidebar: secondary-shift-k -> secondary-shift-m.
    visual.update(|_, cx| {
        let mut ov = BTreeMap::new();
        ov.insert("app.sidebar".to_owned(), "secondary-shift-m".to_owned());
        bind_app_shortcuts(&ov, cx);
    });
    let after_first = visual.update(|_, cx| shell.read(cx).state.sidebar_collapsed);
    visual.simulate_keystrokes(&sec("shift-k"));
    assert_eq!(
        visual.update(|_, cx| shell.read(cx).state.sidebar_collapsed),
        after_first,
        "stale previous override secondary-shift-k must NOT dispatch after rebinding to C"
    );
    visual.simulate_keystrokes(&sec("shift-m"));
    assert_ne!(
        visual.update(|_, cx| shell.read(cx).state.sidebar_collapsed),
        after_first,
        "new override secondary-shift-m must dispatch"
    );
    rt.shutdown_blocking();
}

#[gpui_kit::test]
fn the_key_recorder_records_clears_and_restores_shortcuts_live(cx: &mut TestAppContext) {
    use spanbay_desktop::shortcuts::UNBOUND_KEY;
    use spanbay_desktop::state::{NavModule, SettingsSection};

    use crate::app::actions::bind_keys_and_menus;
    use crate::views::settings::page_shortcuts::{RecorderDraft, RecorderValidation};
    use gpui_kit::Focusable as _;
    use std::collections::BTreeMap;

    let sec = |rest: &str| {
        if cfg!(target_os = "macos") {
            format!("cmd-{rest}")
        } else {
            format!("ctrl-{rest}")
        }
    };
    let rt = open_runtime(cx);
    cx.update(|cx| {
        bind_keys_and_menus(&BTreeMap::new(), cx);
    });
    let (shell, visual) = mount_shell(cx);
    visual.run_until_parked();

    let focus_shell = |visual: &mut gpui_kit::VisualTestContext| {
        visual.update(|window, cx| {
            let fh = shell.read(cx).focus_handle(cx);
            fh.focus(window, cx);
            redraw(window, cx);
        });
    };
    let wait_until = |visual: &mut gpui_kit::VisualTestContext,
                      pred: &dyn Fn(&mut gpui_kit::App) -> bool| {
        poll_until_ticking(visual, |visual| {
            visual.update(|window, cx| {
                window.refresh();
                pred(cx)
            })
        })
    };

    draw(visual);
    visual.update(|_, cx| {
        shell.update(cx, |s, cx| s.navigate(NavModule::Settings, cx));
    });
    draw(visual);
    let settings_view = visual.update(|window, cx| {
        let sv = shell
            .read(cx)
            .modules
            .settings
            .clone()
            .expect("mounted SettingsView");
        sv.update(cx, |v, cx| {
            v.set_section(SettingsSection::Shortcuts, cx);
            v.start_edit_shortcut("app.sidebar", window, cx);
        });
        redraw(window, cx);
        sv
    });

    // 1. Esc cancels recording without leaving Settings.
    visual.simulate_keystrokes("escape");
    draw(visual);
    visual.update(|_, cx| {
        assert!(settings_view.read(cx).recording_shortcut_id().is_none());
        assert_eq!(shell.read(cx).state.active_module, NavModule::Settings);
    });

    // 2. Re-enter recorder: conflict & hard-blocked OS keys rejected; soft-warn confirmable.
    visual.update(|window, cx| {
        settings_view.update(cx, |v, cx| v.start_edit_shortcut("app.sidebar", window, cx));
        redraw(window, cx);
    });
    visual.simulate_keystrokes(&sec("k"));
    visual.update(|_, cx| {
        let rec = settings_view
            .read(cx)
            .shortcut_recorder
            .as_ref()
            .expect("active recorder");
        assert!(matches!(
            rec.validation,
            Some(RecorderValidation::Conflict(_))
        ));
        assert!(!rec.can_save());
        assert!(!settings_view.update(cx, |v, cx| v.save_shortcut_recorder(cx)));
    });
    visual.simulate_keystrokes(&sec("c"));
    visual.update(|_, cx| {
        let rec = settings_view
            .read(cx)
            .shortcut_recorder
            .as_ref()
            .expect("active recorder");
        assert!(matches!(
            rec.validation,
            Some(RecorderValidation::HardBlock(_))
        ));
        assert!(!rec.can_save());
    });
    visual.simulate_keystrokes("ctrl-space");
    visual.update(|_, cx| {
        let rec = settings_view
            .read(cx)
            .shortcut_recorder
            .as_ref()
            .expect("active recorder");
        assert!(
            rec.is_soft_warn(),
            "ctrl-space must raise confirmable soft warn"
        );
        assert!(rec.can_save());
    });

    // 3. Record unique key `secondary-shift-k` -> persisted -> live rebinding in AppShell.
    visual.simulate_keystrokes(&sec("shift-k"));
    visual.update(|_, cx| {
        assert!(settings_view.update(cx, |v, cx| v.save_shortcut_recorder(cx)));
    });
    assert!(
        wait_until(visual, &|cx| {
            shell
                .read(cx)
                .state
                .settings
                .shortcuts
                .overrides
                .get("app.sidebar")
                .map(String::as_str)
                == Some("secondary-shift-k")
        }),
        "recorded override must persist and sync to AppShell"
    );
    visual.update(|_, cx| {
        shell.update(cx, |s, cx| s.leave_settings(cx));
    });
    focus_shell(visual);
    let before_toggle = visual.update(|_, cx| shell.read(cx).state.sidebar_collapsed);
    visual.simulate_keystrokes(&sec("b"));
    assert_eq!(
        visual.update(|_, cx| shell.read(cx).state.sidebar_collapsed),
        before_toggle,
        "old default secondary-b must not toggle sidebar"
    );
    visual.simulate_keystrokes(&sec("shift-k"));
    assert_ne!(
        visual.update(|_, cx| shell.read(cx).state.sidebar_collapsed),
        before_toggle,
        "newly recorded secondary-shift-k must toggle sidebar live"
    );

    // 4. Clear via Backspace in recorder -> unbound live -> Restore default restores secondary-b.
    visual.update(|window, cx| {
        shell.update(cx, |s, cx| s.navigate(NavModule::Settings, cx));
        settings_view.update(cx, |v, cx| v.start_edit_shortcut("app.sidebar", window, cx));
        redraw(window, cx);
    });
    visual.simulate_keystrokes("backspace");
    visual.update(|_, cx| {
        let rec = settings_view
            .read(cx)
            .shortcut_recorder
            .as_ref()
            .expect("active recorder");
        assert_eq!(rec.draft, Some(RecorderDraft::Clear));
        assert!(settings_view.update(cx, |v, cx| v.save_shortcut_recorder(cx)));
    });
    assert!(
        wait_until(visual, &|cx| {
            shell
                .read(cx)
                .state
                .settings
                .shortcuts
                .overrides
                .get("app.sidebar")
                .map(String::as_str)
                == Some(UNBOUND_KEY)
        }),
        "Backspace clear must persist UNBOUND_KEY"
    );
    visual.update(|_, cx| {
        shell.update(cx, |s, cx| s.leave_settings(cx));
    });
    focus_shell(visual);
    let before_unbound = visual.update(|_, cx| shell.read(cx).state.sidebar_collapsed);
    visual.simulate_keystrokes(&sec("shift-k"));
    visual.simulate_keystrokes(&sec("b"));
    assert_eq!(
        visual.update(|_, cx| shell.read(cx).state.sidebar_collapsed),
        before_unbound,
        "cleared shortcut must not dispatch on either old override or default"
    );

    // Restore single default -> secondary-b works live again.
    visual.update(|_, cx| {
        settings_view.update(cx, |v, cx| v.reset_shortcut_override("app.sidebar", cx));
    });
    assert!(
        wait_until(visual, &|cx| {
            !shell
                .read(cx)
                .state
                .settings
                .shortcuts
                .overrides
                .contains_key("app.sidebar")
        }),
        "restore default must remove override"
    );
    focus_shell(visual);
    visual.simulate_keystrokes(&sec("b"));
    assert_ne!(
        visual.update(|_, cx| shell.read(cx).state.sidebar_collapsed),
        before_unbound,
        "restored default secondary-b must dispatch live again"
    );

    // 5. Restore all clears multiple custom overrides.
    visual.update(|window, cx| {
        shell.update(cx, |s, cx| s.navigate(NavModule::Settings, cx));
        settings_view.update(cx, |v, cx| v.start_edit_shortcut("app.palette", window, cx));
        redraw(window, cx);
    });
    visual.simulate_keystrokes(&sec("shift-m"));
    visual.update(|_, cx| {
        assert!(settings_view.update(cx, |v, cx| v.save_shortcut_recorder(cx)));
    });
    assert!(
        wait_until(visual, &|cx| {
            shell
                .read(cx)
                .state
                .settings
                .shortcuts
                .overrides
                .get("app.palette")
                .map(String::as_str)
                == Some("secondary-shift-m")
        }),
        "app.palette override must persist before restore-all"
    );
    visual.update(|_, cx| {
        settings_view.update(cx, |v, cx| v.reset_all_shortcuts(cx));
    });
    assert!(
        wait_until(visual, &|cx| {
            shell.read(cx).state.settings.shortcuts.overrides.is_empty()
        }),
        "restore all must clear all overrides"
    );

    rt.shutdown_blocking();
}

#[gpui_kit::test]
fn the_cheatsheet_and_palette_reflect_live_shortcut_overrides(cx: &mut TestAppContext) {
    use spanbay_desktop::core::app::settings_update_impl;
    use spanbay_desktop::core::model::settings::SettingsSection as CoreSection;
    use spanbay_desktop::shortcuts::{ShortcutCategory, ShortcutOs, format_key_display};
    use spanbay_desktop::state::{NavModule, SettingsSection};

    use crate::app::actions::bind_keys_and_menus;
    use crate::views::shell::shortcuts_overlay::CheatsheetGroup;
    use gpui_kit::Focusable as _;
    use std::collections::BTreeMap;

    let os = ShortcutOs::current();
    let sec = |rest: &str| {
        if cfg!(target_os = "macos") {
            format!("cmd-{rest}")
        } else {
            format!("ctrl-{rest}")
        }
    };
    let rt = open_runtime(cx);
    cx.update(|cx| {
        bind_keys_and_menus(&BTreeMap::new(), cx);
    });
    let (shell, visual) = mount_shell(cx);
    visual.run_until_parked();

    let focus_shell = |visual: &mut gpui_kit::VisualTestContext| {
        visual.update(|window, cx| {
            let fh = shell.read(cx).focus_handle(cx);
            fh.focus(window, cx);
            redraw(window, cx);
        });
    };

    // 1. Cmd+/ opens ShortcutsOverlayView with Requests first, and Esc closes it from search focus.
    focus_shell(visual);
    visual.simulate_keystrokes(&sec("/"));
    draw(visual);
    visual.update(|_, cx| {
        assert!(shell.read(cx).state.shortcuts_overlay_open);
        let ov = shell.read(cx).shortcuts_overlay.read(cx);
        assert_eq!(
            ov.ordered_groups().first().copied(),
            Some(CheatsheetGroup::Category(ShortcutCategory::Requests)),
            "Requests group must appear first when active_module is Requests"
        );
        assert_eq!(
            ov.displayed_key_for("app.sidebar").as_deref(),
            Some(format_key_display("secondary-b", os).as_str())
        );
    });
    visual.simulate_keystrokes("escape");
    draw(visual);
    assert!(
        visual.update(|_, cx| !shell.read(cx).state.shortcuts_overlay_open),
        "Esc must close ShortcutsOverlayView even when its search box holds focus"
    );

    // 2. Switching to Chat prioritizes Chat + Structural first; pressing Cmd+/ again closes it.
    visual.update(|_, cx| shell.update(cx, |s, cx| s.navigate(NavModule::Chat, cx)));
    focus_shell(visual);
    visual.simulate_keystrokes(&sec("/"));
    draw(visual);
    visual.update(|_, cx| {
        let groups = shell.read(cx).shortcuts_overlay.read(cx).ordered_groups();
        assert_eq!(groups[0], CheatsheetGroup::Category(ShortcutCategory::Chat));
        assert_eq!(groups[1], CheatsheetGroup::Structural);
    });
    visual.simulate_keystrokes(&sec("/"));
    draw(visual);
    assert!(
        visual.update(|_, cx| !shell.read(cx).state.shortcuts_overlay_open),
        "second Cmd+/ must toggle ShortcutsOverlayView closed"
    );

    // 3. Rebinding app.sidebar updates both ShortcutsOverlayView and CommandPaletteView chips.
    settings_update_impl(
        rt.state(),
        CoreSection::Shortcuts,
        &serde_json::json!({ "overrides": { "app.sidebar": "secondary-shift-k" } }),
    )
    .expect("persist override");
    let synced = poll_until_ticking(visual, |visual| {
        visual.update(|_, cx| {
            shell
                .read(cx)
                .state
                .settings
                .shortcuts
                .overrides
                .get("app.sidebar")
                .map(String::as_str)
                == Some("secondary-shift-k")
        })
    });
    assert!(
        synced,
        "AppShell must receive SettingsEvent shortcut override"
    );

    let expected_sidebar = format_key_display("secondary-shift-k", os);
    let expected_cheatsheet = format_key_display("secondary-/", os);
    focus_shell(visual);
    visual.simulate_keystrokes(&sec("/"));
    draw(visual);
    visual.update(|_, cx| {
        assert!(shell.read(cx).state.shortcuts_overlay_open);
        assert_eq!(
            shell
                .read(cx)
                .shortcuts_overlay
                .read(cx)
                .displayed_key_for("app.sidebar")
                .as_deref(),
            Some(expected_sidebar.as_str()),
            "ShortcutsOverlayView must display overridden shortcut key"
        );
    });

    // Open Command Palette (> mode via Shift+Cmd+P): closes overlay and reflects overridden chip.
    visual.simulate_keystrokes(&sec("shift-p"));
    draw(visual);
    visual.update(|_, cx| {
        assert!(!shell.read(cx).state.shortcuts_overlay_open);
        assert!(shell.read(cx).state.palette_open);
        let pv = shell.read(cx).palette_view.read(cx);
        assert!(pv.query_text(cx).starts_with('>'));
        assert_eq!(
            pv.shortcut_for_item("cmd:toggle-sidebar").as_deref(),
            Some(expected_sidebar.as_str()),
            "palette command chip must reflect live override"
        );
        assert_eq!(
            pv.shortcut_for_item("cmd:shortcuts-overlay").as_deref(),
            Some(expected_cheatsheet.as_str()),
            "palette cheatsheet command must show live key chip"
        );
    });

    // Jump from overlay to Settings › Shortcuts via open_settings_section.
    visual.update(|_, cx| {
        shell.update(cx, |s, cx| {
            s.open_settings_section(SettingsSection::Shortcuts, cx);
        });
    });
    draw(visual);
    visual.update(|_, cx| {
        assert_eq!(shell.read(cx).state.active_module, NavModule::Settings);
        assert_eq!(
            shell.read(cx).state.active_settings_section,
            SettingsSection::Shortcuts
        );
    });

    rt.shutdown_blocking();
}

/// Chat full-shell contracts: ApprovalCard (Tab/Enter/Shift+Enter/Esc) and GateCard
/// (1-9/Enter/Esc on Question, Plan, Cost) win under real `AppShell + Root + bind_app_shortcuts`;
/// Chat verbs (`⌘L`, `⌃O`, `⇧⌘D`, `⇧⌘O`, `⇧⌘A`, `⌘F`, `⌃Tab`, `F2`, `⌘N`, `⌘.`, `⇧⌘↵`) work
/// end to end; Esc in composer never stops a running turn.
#[gpui_kit::test]
fn chat_shortcuts_drive_cards_composer_and_verbs_in_the_full_shell(cx: &mut TestAppContext) {
    use spanbay_desktop::core::agent::attention::PendingApprovalSummary;
    use spanbay_desktop::core::app::agent_session_create_impl;
    use spanbay_desktop::core::model::agent::approvals::RuleContext;
    use spanbay_desktop::core::model::agent::{
        AgentRunStatus, AgentSessionInput, ApprovalDecision, ApprovalScope, HumanGateBody,
        HumanGateDto, HumanGateKind, LiveApprovalRequest, QuestionOption, RiskLevel, ToolClass,
    };
    use spanbay_desktop::core::model::settings::ToolApproval;
    use spanbay_desktop::state::TranscriptDensity;
    use spanbay_desktop::state::{LiveApproval, LiveCostPause, provisional_run_summary};

    use crate::app::actions::bind_app_shortcuts;
    use crate::views::chat::ChatModal;
    use gpui_kit::Focusable as _;
    use std::collections::BTreeMap;

    let sec = |tail: &str| {
        if cfg!(target_os = "macos") {
            format!("cmd-{tail}")
        } else {
            format!("ctrl-{tail}")
        }
    };

    let rt = open_runtime(cx);
    workspace_create_impl(rt.state(), "ws-w3-chat".into(), "W3 Chat WS".into())
        .expect("create workspace");
    let s1 = agent_session_create_impl(
        rt.state(),
        AgentSessionInput {
            title: Some("Session Alpha".into()),
            ..AgentSessionInput::default()
        },
    )
    .expect("create s1");
    let s2 = agent_session_create_impl(
        rt.state(),
        AgentSessionInput {
            title: Some("Session Beta".into()),
            ..AgentSessionInput::default()
        },
    )
    .expect("create s2");

    cx.update(|cx| {
        bind_app_shortcuts(&BTreeMap::new(), cx);
    });

    let (shell, visual) = mount_shell(cx);
    let focus_shell = |visual: &mut gpui_kit::VisualTestContext| {
        visual.update(|window, cx| {
            let fh = shell.read(cx).focus_handle(cx);
            fh.focus(window, cx);
            redraw(window, cx);
        });
    };
    let wait_until = |visual: &mut gpui_kit::VisualTestContext,
                      pred: &dyn Fn(&gpui_kit::App) -> bool| {
        poll_until_ticking(visual, |visual| visual.read(pred))
    };
    visual.run_until_parked();
    draw(visual);

    // Enter Chat via ⌘6 and open Session Alpha.
    focus_shell(visual);
    visual.simulate_keystrokes(&sec("6"));
    draw(visual);
    let chat = visual.update(|_, cx| {
        let cv = shell
            .read(cx)
            .modules
            .chat
            .clone()
            .expect("mounted ChatView");
        cv.update(cx, |v, cx| {
            v.reload_sessions(cx);
            v.open_session(s1.id.clone(), cx);
        });
        cv
    });
    assert!(
        wait_until(visual, &|cx| {
            let v = chat.read(cx);
            v.thread.session_id == s1.id && v.session.is_some() && v.sessions.len() >= 2
        }),
        "chat session s1 must load with >= 2 sessions"
    );
    draw(visual);

    // 1. Approval card under full AppShell + Root: ⇧↵ scope, Esc closes modal, Tab opens deny
    //    feedback (beats Root Tab!), Esc closes deny feedback (beats AppShell Esc!), ↵ allows
    //    once, and Esc on a second card denies it.
    let _t1 = rt
        .state()
        .agent
        .approvals
        .register(
            PendingApprovalSummary {
                run_id: "r-w3-appr-1".into(),
                session_id: s1.id.clone(),
                call_id: "c-w3-appr-1".into(),
                tool: "shell".into(),
                reason: "mode".into(),
                preview: None,
                requested_ms: 1_000,
                risk: "medium".into(),
                summary: "Run cargo test".into(),
                full_text: None,
                card: None,
            },
            RuleContext {
                session_id: s1.id.clone(),
                workspace_dir: None,
                tool: "shell".into(),
                pattern: Some("cargo test".into()),
                offered: vec![ApprovalScope::Once, ApprovalScope::Session],
            },
        )
        .expect("register approval 1");
    let mk_appr = |rid: &str, cid: &str| {
        LiveApproval::new(
            rid.to_owned(),
            cid.to_owned(),
            "shell".to_owned(),
            LiveApprovalRequest {
                arguments: r#"{"command":"cargo test"}"#.to_owned(),
                class: ToolClass::Exec,
                read_only: false,
                destructive: false,
                reason: "mode".to_owned(),
                preview: None,
                risk: RiskLevel::Medium,
                summary: "Run cargo test".to_owned(),
                full_text: None,
                card: None,
                requested_at_ms: 1_000,
            },
        )
    };
    visual.update(|window, cx| {
        chat.update(cx, |v, cx| {
            v.thread.pending_approvals = vec![mk_appr("r-w3-appr-1", "c-w3-appr-1")];
            v.last_approval_notice = None;
            window.focus(&v.approval_focus, cx);
            cx.notify();
        });
        redraw(window, cx);
    });
    // ⇧↵ opens ScopeApproval modal.
    visual.simulate_keystrokes("shift-enter");
    draw(visual);
    assert!(
        visual.read(|cx| matches!(
            chat.read(cx).active_modal,
            Some(ChatModal::ScopeApproval { .. })
        )),
        "Shift+Enter on approval card must open ScopeApproval modal under AppShell+Root"
    );
    // Esc closes ScopeApproval modal without denying approval.
    visual.simulate_keystrokes("escape");
    draw(visual);
    assert!(visual.read(|cx| chat.read(cx).active_modal.is_none()));
    assert_eq!(
        visual.read(|cx| chat.read(cx).thread.pending_approvals.len()),
        1
    );
    // Tab opens deny feedback input (must beat Root's Tab focus cycling).
    visual.simulate_keystrokes("tab");
    draw(visual);
    assert_eq!(
        visual.read(|cx| chat.read(cx).active_deny_reason_call().map(str::to_owned)),
        Some("c-w3-appr-1".to_owned()),
        "Tab on approval card under Root must open deny feedback input"
    );
    // Esc inside deny_reason_input closes feedback box and returns focus to approval_focus.
    visual.simulate_keystrokes("escape");
    draw(visual);
    visual.update(|window, cx| {
        assert!(chat.read(cx).active_deny_reason_call().is_none());
        assert!(chat.read(cx).approval_focus.is_focused(window));
        assert_eq!(chat.read(cx).thread.pending_approvals.len(), 1);
    });
    // Enter on approval_focus approves once.
    visual.simulate_keystrokes("enter");
    assert!(
        wait_until(visual, &|cx| {
            chat.read(cx)
                .last_approval_notice
                .as_ref()
                .is_some_and(|n| {
                    n.call_id == "c-w3-appr-1"
                        && n.decision == ApprovalDecision::Allow
                        && n.scope == ApprovalScope::Once
                })
        }),
        "Enter on approval card under AppShell+Root must approve once"
    );
    // Esc directly on approval_focus denies the approval and returns focus to composer.
    let _t2 = rt
        .state()
        .agent
        .approvals
        .register(
            PendingApprovalSummary {
                run_id: "r-w3-appr-2".into(),
                session_id: s1.id.clone(),
                call_id: "c-w3-appr-2".into(),
                tool: "shell".into(),
                reason: "mode".into(),
                preview: None,
                requested_ms: 2_000,
                risk: "medium".into(),
                summary: "Run rm".into(),
                full_text: None,
                card: None,
            },
            RuleContext {
                session_id: s1.id.clone(),
                workspace_dir: None,
                tool: "shell".into(),
                pattern: None,
                offered: vec![ApprovalScope::Once],
            },
        )
        .expect("register approval 2");
    visual.update(|window, cx| {
        chat.update(cx, |v, cx| {
            v.thread.pending_approvals = vec![mk_appr("r-w3-appr-2", "c-w3-appr-2")];
            v.last_approval_notice = None;
            window.focus(&v.approval_focus, cx);
            cx.notify();
        });
        redraw(window, cx);
    });
    visual.simulate_keystrokes("escape");
    assert!(
        wait_until(visual, &|cx| {
            chat.read(cx)
                .last_approval_notice
                .as_ref()
                .is_some_and(|n| n.call_id == "c-w3-appr-2" && n.decision == ApprovalDecision::Deny)
        }),
        "Esc on approval card under AppShell+Root must deny"
    );
    visual.update(|window, cx| {
        assert!(
            chat.read(cx)
                .composer
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
        );
    });

    // 2. Gate cards under full AppShell + Root: Question (digits 1-9, Esc out of other, Enter
    //    submit), Plan (Esc -> keep planning), Cost pause (Esc -> stop).
    visual.update(|window, cx| {
        chat.update(cx, |v, cx| {
            v.thread.open_gates = vec![(
                "r-q-w3".into(),
                HumanGateDto {
                    id: "g-q-w3".into(),
                    run_id: "r-q-w3".into(),
                    call_id: "c-q-w3".into(),
                    kind: HumanGateKind::Question,
                    created_at_ms: 1_000,
                    body: HumanGateBody::Question {
                        question: "Pick strategy".into(),
                        options: vec![
                            QuestionOption {
                                label: "Fast".into(),
                                detail: None,
                            },
                            QuestionOption {
                                label: "Safe".into(),
                                detail: None,
                            },
                        ],
                        multi: false,
                        board: None,
                    },
                },
            )];
            window.focus(&v.gate_focus, cx);
            cx.notify();
        });
        redraw(window, cx);
    });
    visual.simulate_keystrokes("2");
    draw(visual);
    assert_eq!(
        visual.read(|cx| chat.read(cx).question_draft_choices.get("c-q-w3").cloned()),
        Some(vec![2]),
        "digit 2 on ChatGateCard must toggle option 2 under AppShell+Root"
    );
    visual.simulate_keystrokes("9");
    draw(visual);
    assert_eq!(
        visual.read(|cx| chat.read(cx).question_draft_choices.get("c-q-w3").cloned()),
        Some(vec![2]),
        "out-of-range digit 9 must be ignored"
    );
    // Esc inside question_other_input blurs to gate_focus without skipping.
    visual.update(|window, cx| {
        chat.update(cx, |v, cx| {
            v.question_other_input
                .update(cx, |i, cx| i.focus(window, cx));
        });
        redraw(window, cx);
    });
    visual.simulate_keystrokes("escape");
    draw(visual);
    visual.update(|window, cx| {
        assert!(chat.read(cx).gate_focus.is_focused(window));
        assert_eq!(chat.read(cx).thread.open_gates.len(), 1);
    });
    // Plan gate Esc -> keep_planning.
    visual.update(|window, cx| {
        chat.update(cx, |v, cx| {
            v.plan_revising = false;
            v.thread.open_gates = vec![(
                "r-p-w3".into(),
                HumanGateDto {
                    id: "g-p-w3".into(),
                    run_id: "r-p-w3".into(),
                    call_id: "c-p-w3".into(),
                    kind: HumanGateKind::Plan,
                    created_at_ms: 1_000,
                    body: HumanGateBody::Plan {
                        markdown: "1. Do step".into(),
                        title: Some("Plan".into()),
                        steps: 1,
                        board: None,
                    },
                },
            )];
            window.focus(&v.gate_focus, cx);
            cx.notify();
        });
        redraw(window, cx);
    });
    visual.simulate_keystrokes("escape");
    draw(visual);
    assert!(
        visual.read(|cx| chat.read(cx).plan_revising),
        "Esc on Plan ChatGateCard must enter Keep planning under AppShell+Root"
    );
    // Cost pause gate Esc -> clears cost_pause.
    visual.update(|window, cx| {
        chat.update(cx, |v, cx| {
            v.thread.open_gates.clear();
            v.plan_revising = false;
            v.thread.cost_pause = Some(LiveCostPause {
                run_id: "r-cost-w3".into(),
                cost_micro: 100_000,
                cap_micro: 100_000,
                currency: "USD".into(),
                is_tokens: false,
                breakdown: Vec::new(),
                next_cap_micro: None,
                unpriced_models: Vec::new(),
            });
            window.focus(&v.gate_focus, cx);
            cx.notify();
        });
        redraw(window, cx);
    });
    visual.simulate_keystrokes("escape");
    assert!(
        wait_until(visual, &|cx| chat.read(cx).thread.cost_pause.is_none()),
        "Esc on Cost ChatGateCard must dismiss/stop cost pause"
    );

    // 3. Chat verbs under AppShell + Root: ⌃O density, ⇧⌘D review, ⇧⌘O cycle mode (skips
    //    Full access), ⌘L focus composer, ⇧⌘A workflow modal (Chat-only), ⌘F search,
    //    ⌃Tab recent sessions, F2 rename, ⌘N new session.
    focus_shell(visual);
    assert_eq!(
        visual.read(|cx| chat.read(cx).density),
        TranscriptDensity::Normal
    );
    visual.simulate_keystrokes("ctrl-o");
    draw(visual);
    assert_eq!(
        visual.read(|cx| chat.read(cx).density),
        TranscriptDensity::Verbose
    );
    visual.simulate_keystrokes("ctrl-o");
    draw(visual);
    assert_eq!(
        visual.read(|cx| chat.read(cx).density),
        TranscriptDensity::Compact
    );

    visual.simulate_keystrokes(&sec("shift-d"));
    draw(visual);
    assert!(visual.read(|cx| chat.read(cx).review_open));
    visual.simulate_keystrokes(&sec("shift-d"));
    draw(visual);
    assert!(!visual.read(|cx| chat.read(cx).review_open));

    // Cycle mode: AutoReadOnly -> Ask -> Plan -> AutoReadOnly (never AutoAll).
    assert!(!visual.read(|cx| chat.read(cx).plan_mode));
    assert_eq!(
        visual.read(|cx| chat.read(cx).session.as_ref().map(|s| s.permission_mode)),
        Some(ToolApproval::AutoReadOnly)
    );
    visual.simulate_keystrokes(&sec("shift-o"));
    draw(visual);
    assert!(!visual.read(|cx| chat.read(cx).plan_mode));
    assert_eq!(
        visual.read(|cx| chat.read(cx).session.as_ref().map(|s| s.permission_mode)),
        Some(ToolApproval::Ask)
    );
    visual.simulate_keystrokes(&sec("shift-o"));
    draw(visual);
    assert!(visual.read(|cx| chat.read(cx).plan_mode));
    assert_ne!(
        visual.read(|cx| chat.read(cx).session.as_ref().map(|s| s.permission_mode)),
        Some(ToolApproval::AutoAll)
    );
    visual.simulate_keystrokes(&sec("shift-o"));
    draw(visual);
    assert!(!visual.read(|cx| chat.read(cx).plan_mode));
    assert_eq!(
        visual.read(|cx| chat.read(cx).session.as_ref().map(|s| s.permission_mode)),
        Some(ToolApproval::AutoReadOnly)
    );

    // ⌘L focuses composer; ⌘F focuses session search; F2 opens RenameSession modal.
    visual.simulate_keystrokes(&sec("l"));
    draw(visual);
    visual.update(|window, cx| {
        assert!(
            chat.read(cx)
                .composer
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
        );
    });
    visual.simulate_keystrokes(&sec("f"));
    draw(visual);
    visual.update(|window, cx| {
        assert!(
            chat.read(cx)
                .search_input
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
        );
    });
    focus_shell(visual);
    visual.simulate_keystrokes("f2");
    draw(visual);
    assert!(
        visual.read(|cx| matches!(
            chat.read(cx).active_modal,
            Some(ChatModal::RenameSession { .. })
        )),
        "F2 in Chat must open RenameSession modal"
    );
    visual.simulate_keystrokes("escape");
    draw(visual);
    assert!(visual.read(|cx| chat.read(cx).active_modal.is_none()));

    // ⇧⌘A opens the board modal in Chat once the chat has a board; Esc closes it; in Requests
    // ⇧⌘A does not open it.
    visual.update(|_, cx| chat.update(cx, |c, _| c.has_board = true));
    focus_shell(visual);
    visual.simulate_keystrokes(&sec("shift-a"));
    draw(visual);
    assert!(visual.read(|cx| shell.read(cx).workflow_modal.read(cx).is_open()));
    visual.simulate_keystrokes("escape");
    draw(visual);
    assert!(!visual.read(|cx| shell.read(cx).workflow_modal.read(cx).is_open()));
    focus_shell(visual);
    visual.simulate_keystrokes(&sec("1"));
    draw(visual);
    visual.simulate_keystrokes(&sec("shift-a"));
    draw(visual);
    assert!(
        !visual.read(|cx| shell.read(cx).workflow_modal.read(cx).is_open()),
        "⇧⌘A must be Chat-only and not open workflow modal in Requests"
    );
    visual.simulate_keystrokes(&sec("6"));
    draw(visual);

    // ⌃Tab cycles between recent chat sessions (s1 <-> s2).
    let before_sid = visual.read(|cx| chat.read(cx).thread.session_id.clone());
    assert_eq!(before_sid, s1.id);
    visual.simulate_keystrokes("ctrl-tab");
    assert!(
        wait_until(visual, &|cx| {
            let v = chat.read(cx);
            v.thread.session_id == s2.id && v.session.is_some()
        }),
        "Ctrl+Tab in Chat must cycle to next recent session"
    );
    visual.simulate_keystrokes("ctrl-shift-tab");
    assert!(
        wait_until(visual, &|cx| {
            let v = chat.read(cx);
            v.thread.session_id == s1.id && v.session.is_some()
        }),
        "Ctrl+Shift+Tab in Chat must cycle back to previous session"
    );

    // Esc in composer NEVER stops an active run; ⇧⌘↵ stops and sends immediately.
    visual.update(|window, cx| {
        chat.update(cx, |v, cx| {
            v.thread.active_run = Some(provisional_run_summary(
                "r-w3-live".into(),
                s1.id.clone(),
                AgentRunStatus::Running,
                None,
                None,
                1,
            ));
            v.composer.update(cx, |c, cx| {
                c.set_value("stop and send now", window, cx);
                c.focus(window, cx);
            });
        });
        redraw(window, cx);
    });
    visual.simulate_keystrokes("escape");
    draw(visual);
    assert!(
        visual.read(|cx| chat.read(cx).is_run_active()),
        "Esc in composer must NEVER stop an active run"
    );
    assert_eq!(
        visual.read(|cx| chat.read(cx).composer.read(cx).value().to_string()),
        "stop and send now"
    );
    let stop_send_capture = std::rc::Rc::new(std::cell::RefCell::new(None));
    let cap_cb = std::rc::Rc::clone(&stop_send_capture);
    let _stop_send_obs = visual.update(|_, cx| {
        cx.observe(&chat, move |entity, cx| {
            let v = entity.read(cx);
            if cap_cb.borrow().is_none() && v.thread.active_run.is_none() {
                *cap_cb.borrow_mut() = Some((
                    v.thread.active_run.is_none(),
                    v.pending_user_text.clone(),
                    v.composer.read(cx).value().is_empty(),
                    v.thread.queued_turns.is_empty(),
                ));
            }
        })
    });
    visual.simulate_keystrokes(&sec("shift-enter"));
    draw(visual);
    assert_eq!(
        *stop_send_capture.borrow(),
        Some((true, Some("stop and send now".to_owned()), true, true)),
        "⇧⌘↵ in composer must stop active turn and send composer text immediately without queueing"
    );
    drop(_stop_send_obs);
    assert!(
        wait_until(visual, &|cx| !chat.read(cx).is_submitting()),
        "stop-and-send dispatch must settle before subsequent session creation"
    );

    // ⌘N creates a brand new chat session.
    let before_count = visual.read(|cx| chat.read(cx).sessions.len());
    focus_shell(visual);
    visual.simulate_keystrokes(&sec("n"));
    assert!(
        wait_until(visual, &|cx| chat.read(cx).sessions.len() > before_count),
        "⌘N in Chat must create a new session"
    );

    rt.shutdown_blocking();
}

/// Requests, Flows, Mock, Environments, Gateway, and Providers full-shell shortcut contracts.
#[gpui_kit::test]
fn module_shortcuts_work_in_the_full_shell(cx: &mut TestAppContext) {
    use spanbay_desktop::core::app::{
        SaveEnvironmentInput, environment_save_impl, flow_save_impl, mock_server_save_impl,
    };
    use spanbay_desktop::core::app::{flow_new, mock_server_new};
    use spanbay_desktop::core::mock::routes::mock_server_add_route;
    use spanbay_desktop::core::model::HttpMethod;
    use spanbay_desktop::core::model::factories::{environment_new, flow_step_new};

    use crate::app::actions::bind_app_shortcuts;
    use crate::views::environments::state::EnvModal;
    use crate::views::flows::state::FlowModal;
    use crate::views::gateway::GatewayTab;
    use crate::views::mock::state::{MockModal, MockSubTab};
    use crate::views::requests::ActiveModal as ReqModal;
    use gpui_kit::Focusable as _;
    use std::collections::BTreeMap;

    let sec = |tail: &str| {
        if cfg!(target_os = "macos") {
            format!("cmd-{tail}")
        } else {
            format!("ctrl-{tail}")
        }
    };

    let rt = open_runtime(cx);
    workspace_create_impl(rt.state(), "ws-w3-mod".into(), "W3 Modules WS".into())
        .expect("create workspace");
    // Seed one Flow, one Mock Server with a route, and one Environment.
    let mut flow = flow_new(rt.state(), "ws-w3-mod").expect("flow_new");
    flow.name = "Smoke Flow".into();
    let mut step = flow_step_new(&flow);
    step.method_override = Some(HttpMethod::Get);
    step.url_override = Some("http://127.0.0.1:1/unreachable".into());
    flow.steps.push(step);
    flow_save_impl(rt.state(), flow).expect("save flow");

    let srv = mock_server_new(rt.state(), "ws-w3-mod").expect("mock_new");
    let srv = mock_server_add_route(srv, "GET").expect("add route");
    mock_server_save_impl(rt.state(), srv).expect("save mock");

    let env = environment_new("ws-w3-mod").expect("env_new");
    environment_save_impl(
        rt.state(),
        SaveEnvironmentInput {
            id: env.id.as_str().to_owned(),
            workspace_id: "ws-w3-mod".into(),
            name: "Staging".into(),
            color: None,
            proxy_url: None,
            variables: Vec::new(),
            confirm_before_send: Some(false),
            confirm_safe_methods: Some(false),
            declared_hosts: Some(Vec::new()),
            base_revision: None,
        },
    )
    .expect("save env");

    cx.update(|cx| {
        bind_app_shortcuts(&BTreeMap::new(), cx);
    });

    let (shell, visual) = mount_shell(cx);
    let focus_shell = |visual: &mut gpui_kit::VisualTestContext| {
        visual.update(|window, cx| {
            let fh = shell.read(cx).focus_handle(cx);
            fh.focus(window, cx);
            redraw(window, cx);
        });
    };
    let wait_until = |visual: &mut gpui_kit::VisualTestContext,
                      pred: &dyn Fn(&gpui_kit::App) -> bool| {
        poll_until_ticking(visual, |visual| visual.read(pred))
    };
    visual.run_until_parked();
    draw(visual);

    // ── 1. Requests: ⌘T, ⌘L (focus+select URL), ⌃Tab/⌃⇧Tab, ⇧⌘C (cURL+toast), ⇧⌘S (Save As),
    //       ⌘D (duplicate), F2 (rename), ⌘W (unsaved guard), ⌘F (sidebar vs searchable editor).
    focus_shell(visual);
    visual.simulate_keystrokes(&sec("1"));
    draw(visual);
    visual.simulate_keystrokes(&sec("t"));
    draw(visual);
    visual.simulate_keystrokes(&sec("t"));
    draw(visual);
    let req = visual.read(|cx| {
        shell
            .read(cx)
            .modules
            .requests
            .clone()
            .expect("RequestsView")
    });
    assert!(visual.read(|cx| req.read(cx).tabs.len() >= 2));

    // ⌘L focuses and selects URL text.
    visual.simulate_keystrokes(&sec("l"));
    draw(visual);
    visual.update(|window, cx| {
        let rv = req.read(cx);
        assert!(rv.url_input.read(cx).focus_handle(cx).is_focused(window));
        let len = rv.url_input.read(cx).value().len();
        assert_eq!(rv.url_input.read(cx).selected_range(), 0..len);
    });

    // ⌃Tab & ⌃⇧Tab cycle tabs.
    let tab_before = visual.read(|cx| req.read(cx).active_tab_id.clone());
    visual.simulate_keystrokes("ctrl-tab");
    draw(visual);
    let tab_next = visual.read(|cx| req.read(cx).active_tab_id.clone());
    assert_ne!(tab_next, tab_before, "Ctrl+Tab must advance Requests tab");
    visual.simulate_keystrokes("ctrl-shift-tab");
    draw(visual);
    assert_eq!(
        visual.read(|cx| req.read(cx).active_tab_id.clone()),
        tab_before,
        "Ctrl+Shift+Tab must return to previous Requests tab"
    );

    // ⇧⌘C copies redacted cURL + shows toast.
    let toasts_before = visual.read(|cx| shell.read(cx).state.toasts.len());
    visual.simulate_keystrokes(&sec("shift-c"));
    draw(visual);
    assert!(
        visual.read(|cx| shell.read(cx).state.toasts.len() > toasts_before),
        "⇧⌘C must push a toast notification"
    );

    // ⇧⌘S opens Save As modal.
    focus_shell(visual);
    visual.simulate_keystrokes(&sec("shift-s"));
    draw(visual);
    assert!(visual.read(|cx| matches!(req.read(cx).active_modal, Some(ReqModal::SaveAs { .. }))));
    visual.simulate_keystrokes("escape");
    draw(visual);
    assert!(visual.read(|cx| req.read(cx).active_modal.is_none()));

    // ⌘D duplicates selected draft tab (non-input focus).
    focus_shell(visual);
    let tabs_before_dup = visual.read(|cx| req.read(cx).tabs.len());
    visual.simulate_keystrokes(&sec("d"));
    draw(visual);
    assert_eq!(
        visual.read(|cx| req.read(cx).tabs.len()),
        tabs_before_dup + 1
    );

    // F2 focuses name input on unsaved draft (non-input focus).
    focus_shell(visual);
    visual.simulate_keystrokes("f2");
    draw(visual);
    visual.update(|window, cx| {
        assert!(
            req.read(cx)
                .name_input
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
        );
    });

    // ⌘W on dirty tab opens unsaved guard modal.
    focus_shell(visual);
    visual.update(|_, cx| {
        req.update(cx, |r, cx| r.mark_active_dirty(cx));
    });
    visual.simulate_keystrokes(&sec("w"));
    draw(visual);
    assert!(
        visual.read(|cx| matches!(
            req.read(cx).active_modal,
            Some(ReqModal::ConfirmCloseDirty { .. })
        )),
        "⌘W on dirty tab must open ConfirmCloseDirty unsaved guard"
    );
    visual.simulate_keystrokes("escape");
    draw(visual);

    // ⌘F focuses sidebar filter when outside code editor; inside response_editor (.searchable),
    // editor ⌘F wins and opens in-editor search panel instead of focusing sidebar search_input.
    focus_shell(visual);
    visual.simulate_keystrokes(&sec("f"));
    draw(visual);
    visual.update(|window, cx| {
        assert!(
            req.read(cx)
                .search_input
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
        );
    });
    visual.update(|window, cx| {
        req.update(cx, |r, cx| {
            if let Some(tab) = r.active_req_mut() {
                tab.http_ed_tab = crate::views::requests::model::HttpEdTab::Body;
                tab.draft.body = spanbay_desktop::core::model::RequestBody::Json {
                    content: "{\"ok\":true}".into(),
                };
            }
            r.body_editor
                .update(cx, |ed, cx| ed.set_value("{\"ok\":true}", window, cx));
            cx.notify();
        });
        redraw(window, cx);
        req.update(cx, |r, cx| {
            r.body_editor.update(cx, |ed, cx| ed.focus(window, cx));
        });
        redraw(window, cx);
    });
    visual.simulate_keystrokes(&sec("f"));
    draw(visual);
    visual.update(|window, cx| {
        let rv = req.read(cx);
        assert!(
            rv.body_editor.read(cx).search_session().open,
            "⌘F inside searchable body_editor must open editor search"
        );
        assert!(
            !rv.search_input.read(cx).focus_handle(cx).is_focused(window),
            "⌘F inside searchable editor must not steal focus to sidebar search"
        );
    });

    // ── 2. Flows: ⌘N new, ⌘D duplicate, ⌘S save, ⌘F find, ⌘↵ run, ⌘. stop.
    focus_shell(visual);
    visual.simulate_keystrokes(&sec("3"));
    draw(visual);
    let flows = visual.read(|cx| shell.read(cx).modules.flows.clone().expect("FlowsView"));
    assert!(wait_until(visual, &|cx| flows.read(cx).draft.is_some()));
    visual.simulate_keystrokes(&sec("n"));
    draw(visual);
    assert!(visual.read(|cx| matches!(flows.read(cx).active_modal, Some(FlowModal::CreateFlow))));
    visual.simulate_keystrokes("escape");
    draw(visual);
    focus_shell(visual);
    let flows_before = visual.read(|cx| flows.read(cx).entries.len());
    visual.simulate_keystrokes(&sec("d"));
    assert!(
        wait_until(visual, &|cx| flows.read(cx).entries.len() > flows_before),
        "⌘D in Flows must duplicate selected flow"
    );
    focus_shell(visual);
    visual.simulate_keystrokes(&sec("f"));
    draw(visual);
    visual.update(|window, cx| {
        assert!(
            flows
                .read(cx)
                .search_input
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
        );
    });
    focus_shell(visual);
    visual.simulate_keystrokes(&sec("s"));
    assert!(
        wait_until(visual, &|cx| flows.read(cx).status_msg.is_some()),
        "⌘S in Flows must save active flow"
    );
    // ⌘↵ runs flow; ⌘. stops an active flow run.
    focus_shell(visual);
    visual.simulate_keystrokes(&sec("enter"));
    draw(visual);
    assert!(
        visual.read(|cx| flows.read(cx).running || flows.read(cx).last_result.is_some()),
        "⌘↵ in Flows must start flow execution"
    );
    if visual.read(|cx| flows.read(cx).running) {
        visual.simulate_keystrokes(&sec("."));
        draw(visual);
    }

    // ── 3. Mock: ⌘N new, ⌘S save, ⌘D duplicate route, ⌘F search; NO start/stop keys!
    focus_shell(visual);
    visual.simulate_keystrokes(&sec("2"));
    draw(visual);
    let mock = visual.read(|cx| shell.read(cx).modules.mock.clone().expect("MockView"));
    assert!(wait_until(visual, &|cx| mock.read(cx).draft.is_some()));
    visual.simulate_keystrokes(&sec("n"));
    draw(visual);
    assert!(visual.read(|cx| matches!(mock.read(cx).active_modal, Some(MockModal::CreateServer))));
    visual.simulate_keystrokes("escape");
    draw(visual);
    // Escape on Mock CreateServer must restore focus so ⌘D works without refocusing shell.
    let routes_before = visual.read(|cx| {
        let m = mock.read(cx);
        assert_eq!(m.active_tab, MockSubTab::Routes);
        m.draft.as_ref().map_or(0, |d| d.routes.len())
    });
    visual.simulate_keystrokes(&sec("d"));
    draw(visual);
    assert_eq!(
        visual.read(|cx| mock.read(cx).draft.as_ref().map_or(0, |d| d.routes.len())),
        routes_before + 1,
        "⌘D on Mock Routes tab must duplicate selected route"
    );
    visual.simulate_keystrokes(&sec("s"));
    assert!(
        wait_until(visual, &|cx| !mock.read(cx).dirty),
        "⌘S in Mock must save server draft"
    );
    // NO start/stop keys for Mock!
    focus_shell(visual);
    visual.simulate_keystrokes(&sec("enter"));
    visual.simulate_keystrokes(&sec("."));
    draw(visual);
    let mock_running = visual.read(|cx| {
        let m = mock.read(cx);
        m.selected_id.as_deref().is_some_and(|id| m.is_running(id))
    });
    assert!(!mock_running, "Mock must NOT start/stop on ⌘↵ or ⌘.");

    // ── 4. Environments: ⌘N opens CreateEnv, Enter submits new-env name, ⌘D duplicates env,
    //       ⌘S saves, ⌘F focuses search.
    focus_shell(visual);
    visual.simulate_keystrokes(&sec("5"));
    draw(visual);
    let envs = visual.read(|cx| {
        shell
            .read(cx)
            .modules
            .environments
            .clone()
            .expect("EnvironmentsView")
    });
    assert!(wait_until(visual, &|cx| !envs
        .read(cx)
        .environments
        .is_empty()));
    let env_count_0 = visual.read(|cx| envs.read(cx).environments.len());
    visual.simulate_keystrokes(&sec("n"));
    draw(visual);
    assert!(visual.read(|cx| matches!(envs.read(cx).active_modal, Some(EnvModal::CreateEnv))));
    visual.update(|window, cx| {
        envs.update(cx, |e, cx| {
            e.new_env_name_input.update(cx, |i, cx| {
                i.set_value("QA Enter Env", window, cx);
                i.focus(window, cx);
            });
        });
        redraw(window, cx);
    });
    visual.simulate_keystrokes("enter");
    assert!(
        wait_until(visual, &|cx| {
            envs.read(cx).active_modal.is_none()
                && envs.read(cx).environments.len() == env_count_0 + 1
        }),
        "Enter in Environments new-env name input must submit and create the environment"
    );
    focus_shell(visual);
    visual.simulate_keystrokes(&sec("d"));
    assert!(
        wait_until(visual, &|cx| envs.read(cx).environments.len()
            == env_count_0 + 2),
        "⌘D in Environments must duplicate selected environment"
    );
    focus_shell(visual);
    visual.simulate_keystrokes(&sec("f"));
    draw(visual);
    visual.update(|window, cx| {
        assert!(
            envs.read(cx)
                .env_search_input
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
        );
    });

    // ── 5. Gateway: ⌘N opens token form, ⌘F focuses Traffic search; NO start/stop keys!
    focus_shell(visual);
    visual.simulate_keystrokes(&sec("9"));
    draw(visual);
    let gw = visual.read(|cx| shell.read(cx).modules.gateway.clone().expect("GatewayView"));
    visual.simulate_keystrokes(&sec("n"));
    draw(visual);
    assert!(visual.read(|cx| gw.read(cx).custom_token_open));
    visual.simulate_keystrokes("escape");
    draw(visual);
    focus_shell(visual);
    visual.simulate_keystrokes(&sec("f"));
    draw(visual);
    visual.update(|window, cx| {
        let g = gw.read(cx);
        assert_eq!(g.gateway_tab, GatewayTab::Traffic);
        assert!(
            g.traffic_search_input
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
        );
    });
    focus_shell(visual);
    visual.simulate_keystrokes(&sec("enter"));
    visual.simulate_keystrokes(&sec("."));
    draw(visual);
    assert!(
        !visual.read(|cx| gw
            .read(cx)
            .overview
            .as_ref()
            .is_some_and(|o| o.status.running)),
        "Gateway must NOT start/stop on ⌘↵ or ⌘."
    );

    // ── 6. Providers: ⌘N opens add-provider sheet, ⌘F focuses provider search.
    focus_shell(visual);
    visual.simulate_keystrokes(&sec("8"));
    draw(visual);
    let prov = visual.read(|cx| {
        shell
            .read(cx)
            .modules
            .providers
            .clone()
            .expect("ProvidersView")
    });
    visual.simulate_keystrokes(&sec("n"));
    draw(visual);
    assert!(visual.read(|cx| prov.read(cx).sniff_modal.is_some()));
    visual.simulate_keystrokes("escape");
    draw(visual);
    assert!(visual.read(|cx| prov.read(cx).sniff_modal.is_none()));
    focus_shell(visual);
    visual.simulate_keystrokes(&sec("f"));
    draw(visual);
    visual.update(|window, cx| {
        assert!(
            prov.read(cx)
                .search_input
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
        );
    });

    rt.shutdown_blocking();
}
