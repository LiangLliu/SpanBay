//! Widget initialization and input subscriptions for `RequestsView::new`.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashSet};

use gpui_kit::{AppContext as _, Context, Window};

use spanbay_desktop::core::app::settings_get;
use spanbay_desktop::core::model::NetworkField;
use spanbay_desktop::core::snippets::SnippetLanguage;

use super::RequestsView;
use crate::bridge::runtime;
use crate::ui::{
    CodeLanguage, InputEvent, InputState, ModelPickerState, TextareaState, new_code_editor_state,
};

impl RequestsView {
    pub fn new(workspace_id: Option<String>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let settings = settings_get(runtime(cx).state());
        let mk_in = |ph: &'static str, w: &mut Window, cx: &mut Context<Self>| {
            cx.new(|cx| InputState::new(w, cx).placeholder(ph))
        };
        let mk_ed =
            |lang: CodeLanguage, init: &'static str, w: &mut Window, cx: &mut Context<Self>| {
                let ed = new_code_editor_state(lang, w, cx);
                if !init.is_empty() {
                    ed.update(cx, |e, cx| e.set_value(init, w, cx));
                }
                ed
            };

        let r = crate::ui::tr(cx).requests();
        let sh = crate::ui::tr(cx).shared();
        let search_input = mk_in(r.ph_search(), window, cx);
        let name_input = mk_in(r.ph_name(), window, cx);
        let url_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("https://api.example.com/v1/resource  ({{base_url}})")
                .default_value("https://httpbin.org/get")
        });
        let kv_key_input = mk_in(sh.key(), window, cx);
        let kv_val_input = mk_in(sh.value(), window, cx);
        let kv_desc_input = mk_in(sh.description(), window, cx);
        let kv_file_input = mk_in(r.ph_kv_file(), window, cx);
        let auth_f1 = mk_in(r.ph_auth_identity(), window, cx);
        let auth_f2 = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(r.ph_auth_secret())
                .masked(false)
        });
        let auth_f3 = mk_in(r.ph_auth_client_region(), window, cx);
        let auth_f4 = mk_in(r.ph_auth_secret_service(), window, cx);
        let auth_f5 = mk_in(r.ph_auth_scope_token(), window, cx);
        let auth_f6 = mk_in(r.ph_auth_pkce_url(), window, cx);

        let body_editor = mk_ed(CodeLanguage::Json, "", window, cx);
        let gql_vars_editor = mk_ed(CodeLanguage::Json, "{}", window, cx);
        let binary_path_input = mk_in("/path/to/payload.bin", window, cx);
        let pre_script_editor = mk_ed(
            CodeLanguage::JavaScript,
            "// Pre-request script (Boa sandbox)\n",
            window,
            cx,
        );
        let post_script_editor = mk_ed(
            CodeLanguage::JavaScript,
            "// Post-response test script (pm.test / pm.expect)\n",
            window,
            cx,
        );
        let docs_input = cx.new(|cx| TextareaState::new(window, cx).placeholder(r.ph_docs()));
        let net_timeout_input = mk_in("30000", window, cx);
        let net_total_timeout_input = mk_in(r.ph_net_off(), window, cx);
        let net_retry_input = mk_in("0", window, cx);
        let net_max_redir_input = mk_in("10", window, cx);
        let net_proxy_input = mk_in("http://127.0.0.1:7890", window, cx);
        let assert_target_input = mk_in("$.data[0].id / Content-Type", window, cx);
        let assert_val_input = mk_in(r.ph_assert_val(), window, cx);
        let oauth_var_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("oauth_token")
                .default_value("oauth_token")
        });

        let ai_model_picker = cx.new(|cx| ModelPickerState::new(window, cx));
        let ai_custom_url_input = mk_in("https://api.openai.com/v1/chat/completions", window, cx);
        let ai_custom_model_input = mk_in("gpt-4o-mini", window, cx);
        let ai_msg_new_input =
            cx.new(|cx| TextareaState::new(window, cx).placeholder(r.ph_ai_msg()));
        let ai_temp_input = mk_in("0.2", window, cx);
        let ai_max_tok_input = mk_in("1024", window, cx);
        let ai_top_p_input = mk_in("1.0", window, cx);
        let ai_tools_editor = mk_ed(CodeLanguage::Json, "", window, cx);
        let ai_raw_editor = mk_ed(CodeLanguage::Json, "", window, cx);

        let response_editor = mk_ed(CodeLanguage::Json, r.ph_resp_init(), window, cx);
        let response_line_count = crate::ui::editor_line_count(&response_editor, cx);
        let resp_filter_input = mk_in(r.ph_resp_filter(), window, cx);

        let runner_iter_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("1")
                .default_value("1")
        });
        let runner_delay_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("0")
                .default_value("0")
        });
        let container_name_input = mk_in(sh.name(), window, cx);
        let container_desc_input =
            cx.new(|cx| TextareaState::new(window, cx).placeholder(r.ph_container_desc()));
        let container_var_key = mk_in(r.ph_var_key(), window, cx);
        let container_var_val = mk_in(r.ph_var_val(), window, cx);
        let container_pre_editor = mk_ed(CodeLanguage::JavaScript, "", window, cx);
        let container_post_editor = mk_ed(CodeLanguage::JavaScript, "", window, cx);

        let snippet_editor = mk_ed(CodeLanguage::Bash, "", window, cx);
        let modal_name_input = mk_in(r.ph_modal_name(), window, cx);
        let var_pop_search = mk_in(r.vars_search_ph(), window, cx);
        let var_pop_edit_val = mk_in(r.ph_var_val(), window, cx);

        let mut subs = Vec::new();
        subs.push(cx.subscribe(&var_pop_search, |_, _, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change) {
                cx.notify();
            }
        }));
        subs.push(cx.subscribe(&search_input, |_, _, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change) {
                cx.notify();
            }
        }));
        subs.push(cx.subscribe(&url_input, |this, _, ev: &InputEvent, cx| {
            if !this.hydrating && matches!(ev, InputEvent::Change) {
                this.on_url_input_changed(cx);
            }
        }));
        subs.push(
            cx.subscribe_in(&url_input, window, |this, _, ev, window, cx| {
                // Plain Enter in the URL bar sends directly; `⌘↵`/`Ctrl+Enter` propagates to
                // `RunPrimary` so the request is never sent twice.
                if matches!(
                    ev,
                    InputEvent::PressEnter {
                        secondary: false,
                        ..
                    }
                ) {
                    this.send_active_request(None, None, window, cx);
                }
            }),
        );
        subs.push(cx.subscribe(&name_input, |this, _, ev: &InputEvent, cx| {
            if !this.hydrating && matches!(ev, InputEvent::Change) {
                let name = this.name_input.read(cx).value().to_string();
                if let Some(tab) = this.active_req_mut() {
                    tab.draft.name = name;
                    tab.recompute_dirty();
                    cx.notify();
                }
            }
        }));
        subs.push(
            cx.subscribe_in(&resp_filter_input, window, |this, _, ev, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    this.apply_jsonpath_filter(window, cx);
                }
            }),
        );
        subs.push(cx.subscribe(&body_editor, |this, _, ev: &InputEvent, cx| {
            if !this.hydrating && matches!(ev, InputEvent::Change) {
                this.mark_active_dirty(cx);
            }
        }));
        subs.push(
            cx.subscribe(&pre_script_editor, |this, _, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    this.schedule_script_compat(true, cx);
                    if !this.hydrating {
                        this.mark_active_dirty(cx);
                    }
                }
            }),
        );
        subs.push(
            cx.subscribe(&post_script_editor, |this, _, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    this.schedule_script_compat(false, cx);
                    if !this.hydrating {
                        this.mark_active_dirty(cx);
                    }
                }
            }),
        );
        subs.push(
            cx.subscribe_in(&ai_raw_editor, window, |this, _, ev, _, cx| {
                if !this.hydrating && matches!(ev, InputEvent::Change) {
                    this.mark_active_dirty(cx);
                }
            }),
        );
        for inp in [
            &auth_f1,
            &auth_f2,
            &auth_f3,
            &auth_f4,
            &auth_f5,
            &auth_f6,
            &binary_path_input,
            &ai_temp_input,
            &ai_top_p_input,
            &ai_max_tok_input,
            &ai_custom_url_input,
            &ai_custom_model_input,
        ] {
            subs.push(cx.subscribe(inp, |this, _, ev: &InputEvent, cx| {
                if !this.hydrating && matches!(ev, InputEvent::Change) {
                    this.mark_active_dirty(cx);
                }
            }));
        }
        for ed in [&gql_vars_editor, &ai_tools_editor] {
            subs.push(cx.subscribe(ed, |this, _, ev: &InputEvent, cx| {
                if !this.hydrating && matches!(ev, InputEvent::Change) {
                    this.mark_active_dirty(cx);
                }
            }));
        }
        subs.push(cx.subscribe(&docs_input, |this, _, ev: &InputEvent, cx| {
            if !this.hydrating && matches!(ev, InputEvent::Change) {
                this.mark_active_dirty(cx);
            }
        }));
        subs.push(
            cx.subscribe(&container_name_input, |this, _, ev: &InputEvent, cx| {
                if !this.hydrating
                    && matches!(ev, InputEvent::Change)
                    && let Some(super::model::OpenTab::Container(c)) = this.active_tab_mut()
                {
                    c.dirty = true;
                    cx.notify();
                }
            }),
        );
        subs.push(
            cx.subscribe(&container_desc_input, |this, _, ev: &InputEvent, cx| {
                if !this.hydrating
                    && matches!(ev, InputEvent::Change)
                    && let Some(super::model::OpenTab::Container(c)) = this.active_tab_mut()
                {
                    c.dirty = true;
                    cx.notify();
                }
            }),
        );
        for ed in [&container_pre_editor, &container_post_editor] {
            subs.push(cx.subscribe(ed, |this, _, ev: &InputEvent, cx| {
                if !this.hydrating
                    && matches!(ev, InputEvent::Change)
                    && let Some(super::model::OpenTab::Container(c)) = this.active_tab_mut()
                {
                    c.dirty = true;
                    cx.notify();
                }
            }));
        }
        subs.push(cx.subscribe_in(
            &modal_name_input,
            window,
            |this, inp, ev, window, cx| match ev {
                InputEvent::Change => {
                    if this.modal_error.take().is_some() {
                        cx.notify();
                    }
                }
                InputEvent::PressEnter { .. } if !inp.read(cx).is_composing() => {
                    this.submit_active_modal_on_enter(window, cx);
                }
                _ => {}
            },
        ));
        // Editing any per-request Network input switches that field from Follow Global → Override.
        subs.push(
            cx.subscribe(&net_timeout_input, |this, ent, ev: &InputEvent, cx| {
                if this.hydrating || !matches!(ev, InputEvent::Change) {
                    return;
                }
                let raw = ent.read(cx).value().trim().to_owned();
                if let Some(tab) = this.active_req_mut() {
                    tab.draft
                        .network_options
                        .inherit
                        .retain(|f| *f != NetworkField::TimeoutMs);
                    if let Ok(ms) = raw.parse::<u64>() {
                        tab.draft.network_options.timeout_ms = ms.clamp(1, 3_600_000);
                    }
                    tab.recompute_dirty();
                    cx.notify();
                }
            }),
        );
        subs.push(cx.subscribe(
            &net_total_timeout_input,
            |this, ent, ev: &InputEvent, cx| {
                if this.hydrating || !matches!(ev, InputEvent::Change) {
                    return;
                }
                let raw = ent.read(cx).value().trim().to_owned();
                if let Some(tab) = this.active_req_mut() {
                    tab.draft.network_options.total_timeout_ms =
                        raw.parse::<u64>().ok().filter(|v| *v > 0);
                    tab.recompute_dirty();
                    cx.notify();
                }
            },
        ));
        subs.push(
            cx.subscribe(&net_retry_input, |this, ent, ev: &InputEvent, cx| {
                if this.hydrating || !matches!(ev, InputEvent::Change) {
                    return;
                }
                let raw = ent.read(cx).value().trim().to_owned();
                if let Some(tab) = this.active_req_mut() {
                    tab.draft
                        .network_options
                        .inherit
                        .retain(|f| *f != NetworkField::RetryCount);
                    if let Ok(r) = raw.parse::<u8>() {
                        tab.draft.network_options.retry_count = r.min(10);
                    }
                    tab.recompute_dirty();
                    cx.notify();
                }
            }),
        );
        subs.push(
            cx.subscribe(&net_max_redir_input, |this, ent, ev: &InputEvent, cx| {
                if this.hydrating || !matches!(ev, InputEvent::Change) {
                    return;
                }
                let raw = ent.read(cx).value().trim().to_owned();
                if let Some(tab) = this.active_req_mut() {
                    tab.draft
                        .network_options
                        .inherit
                        .retain(|f| *f != NetworkField::MaxRedirects);
                    if let Ok(m) = raw.parse::<u32>() {
                        tab.draft.network_options.max_redirects = m.min(50);
                    }
                    tab.recompute_dirty();
                    cx.notify();
                }
            }),
        );
        subs.push(
            cx.subscribe(&net_proxy_input, |this, ent, ev: &InputEvent, cx| {
                if this.hydrating || !matches!(ev, InputEvent::Change) {
                    return;
                }
                let raw = ent.read(cx).value().trim().to_owned();
                if let Some(tab) = this.active_req_mut() {
                    tab.draft
                        .network_options
                        .inherit
                        .retain(|f| *f != NetworkField::ProxyUrl);
                    tab.draft.network_options.proxy_url = (!raw.is_empty()).then_some(raw);
                    tab.recompute_dirty();
                    cx.notify();
                }
            }),
        );
        subs.push(cx.observe(&ai_model_picker, |_, _, cx| cx.notify()));
        let mut view = Self {
            workspace_id: workspace_id.clone(),
            settings,
            collections: Vec::new(),
            folders: Vec::new(),
            requests: Vec::new(),
            tree_index: super::model::SidebarTreeIndex::default(),
            open_request_task: None,
            open_request_generation: 0,
            sidebar_list_state: gpui_kit::ListState::new(
                0,
                gpui_kit::ListAlignment::Top,
                gpui_kit::px(200.0),
            ),
            sidebar_cache: RefCell::new(super::sidebar_tree::SidebarCache::default()),
            environments: Vec::new(),
            active_env_id: None,
            resolved_vars: Vec::new(),
            unresolved_cache: RefCell::new(None),
            var_pop_tab: 0,
            var_pop_search,
            var_pop_edit_key: None,
            var_pop_edit_val,
            providers: Vec::new(),
            models: Vec::new(),
            collapsed_nodes: HashSet::new(),
            agent_touched_only: false,
            last_undo: None,
            new_menu_open: false,
            new_menu_idx: 0,
            new_menu_focus: cx.focus_handle(),
            tabs: Vec::new(),
            active_tab_id: None,
            search_input,
            name_input,
            url_input,
            kv_key_input,
            kv_val_input,
            kv_desc_input,
            kv_file_input,
            auth_f1,
            auth_f2,
            auth_f3,
            auth_f4,
            auth_f5,
            auth_f6,
            body_editor,
            gql_vars_editor,
            binary_path_input,
            pre_script_editor,
            post_script_editor,
            docs_input,
            net_timeout_input,
            net_total_timeout_input,
            net_retry_input,
            net_max_redir_input,
            net_proxy_input,
            assert_target_input,
            assert_val_input,
            assert_target_kind: 0,
            assert_op_idx: 0,
            oauth_var_input,
            ai_model_picker,
            ai_custom_url_input,
            ai_custom_model_input,
            ai_msg_new_input,
            ai_temp_input,
            ai_max_tok_input,
            ai_top_p_input,
            ai_tools_editor,
            ai_raw_editor,
            response_editor,
            response_line_count,
            resp_filter_input,
            runner_iter_input,
            runner_delay_input,
            container_name_input,
            container_desc_input,
            container_var_key,
            container_var_val,
            container_var_secret: false,
            container_pre_editor,
            container_post_editor,
            active_modal: None,
            snippet_lang: SnippetLanguage::Curl,
            snippet_editor,
            modal_name_input,
            focus_handle: cx.focus_handle(),
            modal_focus: cx.focus_handle(),
            modal_submitting: false,
            modal_submit_gen: 0,
            modal_error: None,
            modal_return_focus: None,
            console_open: false,
            console_entries: Vec::new(),
            console_page: 0,
            status_msg: None,
            pending_handoff: Cell::new(None),
            pending_hydrate: false,
            pending_name_hydrate: false,
            pending_net_hydrate: false,
            hydrating: false,
            script_compat_cache: Default::default(),
            script_compat_generation: [0; 2],
            script_compat_timers: Default::default(),
            script_compat_tasks: Default::default(),
            pending_restore_tabs: workspace_id.is_some(),
            session_restored: false,
            reload_task: None,
            ai_catalog_task: None,
            resolved_vars_task: None,
            effective_auth_task: None,
            tab_session_versions: Default::default(),
            tab_session_write_lock: Default::default(),
            tab_session_failed: false,
            response_tasks: BTreeMap::new(),
            snippet_task: None,
            compare_est_task: None,
            compare_stream_tasks: BTreeMap::new(),
            tab_stream_tasks: BTreeMap::new(),
            _subscriptions: subs,
            pending_tasks: crate::bridge::TaskBag::default(),
        };
        view.schedule_script_compat(true, cx);
        view.schedule_script_compat(false, cx);
        if let Some(ws) = workspace_id {
            view.reload_workspace(ws, true, cx);
        }
        view.reload_ai_catalog(cx);
        view
    }
}
