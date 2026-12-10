//! Keyboard shortcut handlers for [`RequestsView`] (`⌘L`, `⌘N`, `⌘T`, `⌘W`, `⌃Tab`,
//! `⇧⌘C`, `⇧⌘S`, `⌘D`, `F2`, `⌘.`, `⌘F`, `⌘↵`, `⌘S`, `⌘J`).

use gpui_kit::{Context, Window};

use spanbay_desktop::core::app::factory_service::prefixed_uuid_id;
use spanbay_desktop::core::model::RequestId;
use spanbay_desktop::core::model::ai_request::AiTarget;

use super::RequestsView;
use super::model::{ActiveModal, NewRequestKind, OpenTab, TreeItemKind};

impl RequestsView {
    pub fn handle_save_shortcut(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.close_new_menu(cx);
        self.snapshot_active_tab(cx);
        match self.active_tab() {
            Some(OpenTab::Request(_)) => {
                self.save_active_tab(false, window, cx);
                true
            }
            Some(OpenTab::Container(_)) => {
                self.save_container_settings_tab(cx);
                true
            }
            _ => false,
        }
    }

    pub fn handle_save_as_shortcut(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.close_new_menu(cx);
        self.snapshot_active_tab(cx);
        let Some(tab) = self.active_req() else {
            return false;
        };
        let cur_name = tab.draft.name.clone();
        let target_collection_id = tab
            .draft
            .collection_id
            .as_ref()
            .map(|c| c.as_str().to_owned())
            .or_else(|| self.collections.first().map(|c| c.id.clone()));
        let target_folder_id = tab.draft.folder_id.as_ref().map(|f| f.as_str().to_owned());
        self.focus_modal_name_input(cur_name, window, cx);
        self.modal_name_input
            .update(cx, |i, cx| i.select_all(window, cx));
        self.active_modal = Some(ActiveModal::SaveAs {
            target_collection_id,
            target_folder_id,
        });
        cx.notify();
        true
    }

    pub fn handle_send_shortcut(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.close_new_menu(cx);
        self.snapshot_active_tab(cx);
        match self.active_tab() {
            Some(OpenTab::Request(t)) if t.is_ai() => {
                self.send_active_ai_request(None, window, cx);
                true
            }
            Some(OpenTab::Request(_)) => {
                self.send_active_request(None, None, window, cx);
                true
            }
            Some(OpenTab::Runner(r)) if !r.running => {
                let tid = r.tab_id.clone();
                self.start_collection_run(tid, None, cx);
                true
            }
            _ => false,
        }
    }

    pub fn handle_new_shortcut(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.workspace_id.is_none() {
            return false;
        }
        if self.active_modal.is_some() {
            return true;
        }
        if self.new_menu_open {
            self.close_new_menu(cx);
        } else {
            self.open_new_menu(cx);
        }
        true
    }

    pub fn handle_stop_shortcut(&mut self, cx: &mut Context<Self>) -> bool {
        match self.active_tab() {
            Some(OpenTab::Request(t)) if t.sending || t.ai_compare_running => {
                self.stop_active_request(cx);
                true
            }
            Some(OpenTab::Runner(r)) if r.running => {
                let tid = r.tab_id.clone();
                self.stop_collection_run(&tid, cx);
                true
            }
            _ => false,
        }
    }

    pub fn handle_find_shortcut(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.workspace_id.is_none() {
            return false;
        }
        self.close_new_menu(cx);
        self.search_input.update(cx, |i, cx| {
            i.focus(window, cx);
            i.select_all(window, cx);
        });
        cx.notify();
        true
    }

    pub fn handle_focus_url_shortcut(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.close_new_menu(cx);
        match self.active_tab() {
            Some(OpenTab::Request(t)) if t.is_ai() => {
                if matches!(
                    t.draft.ai.as_ref().map(|a| &a.target),
                    Some(AiTarget::Provider { .. })
                ) {
                    return false;
                }
                self.ai_custom_url_input.update(cx, |i, cx| {
                    i.focus(window, cx);
                    i.select_all(window, cx);
                });
                cx.notify();
                true
            }
            Some(OpenTab::Request(_)) => {
                self.url_input.update(cx, |i, cx| {
                    i.focus(window, cx);
                    i.select_all(window, cx);
                });
                cx.notify();
                true
            }
            _ => false,
        }
    }

    pub fn handle_toggle_console(&mut self, cx: &mut Context<Self>) -> bool {
        if self.workspace_id.is_none() {
            return false;
        }
        self.close_new_menu(cx);
        self.console_open = !self.console_open;
        cx.notify();
        true
    }

    pub fn handle_new_tab_shortcut(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.workspace_id.is_none() {
            return false;
        }
        self.close_new_menu(cx);
        self.open_new_request_tab(NewRequestKind::Http, None, None, window, cx);
        true
    }

    pub fn handle_close_tab_shortcut(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(tid) = self.active_tab_id.clone() else {
            return false;
        };
        self.close_new_menu(cx);
        self.request_close_tab(&tid, window, cx);
        true
    }

    pub fn handle_cycle_tab_shortcut(
        &mut self,
        delta: isize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let len = self.tabs.len();
        if len < 2 {
            return false;
        }
        self.close_new_menu(cx);
        let cur_idx = self
            .active_tab_id
            .as_deref()
            .and_then(|id| self.tabs.iter().position(|t| t.tab_id() == id))
            .unwrap_or(0);
        let next_idx = (cur_idx as isize + delta).rem_euclid(len as isize) as usize;
        let next_id = self.tabs[next_idx].tab_id().to_owned();
        self.switch_to_tab(&next_id, window, cx);
        true
    }

    pub fn handle_copy_curl_shortcut(&mut self, cx: &mut Context<Self>) -> Option<String> {
        self.close_new_menu(cx);
        self.snapshot_active_tab(cx);
        let req = self.active_req().map(|t| t.draft.clone())?;
        self.copy_request_as_curl(&req, cx);
        Some(crate::ui::tr(cx).requests().act_copied_curl().to_owned())
    }

    pub fn handle_duplicate_shortcut(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.close_new_menu(cx);
        self.snapshot_active_tab(cx);
        match self.active_tab() {
            Some(OpenTab::Request(t)) => {
                if let Some(rid) = t.saved_request_id.clone() {
                    self.duplicate_tree_item(TreeItemKind::Request, rid, cx);
                    return true;
                }
                let mut copy = t.draft.clone();
                if let Ok(new_id) = RequestId::new(prefixed_uuid_id("req")) {
                    copy.id = new_id;
                }
                copy.name = format!("{} (Copy)", copy.name);
                copy.revision = None;
                self.open_external_draft_request(copy, window, cx);
                true
            }
            Some(OpenTab::Container(c)) => {
                let kind = if c.is_collection {
                    TreeItemKind::Collection
                } else {
                    TreeItemKind::Folder
                };
                self.duplicate_tree_item(kind, c.id.clone(), cx);
                true
            }
            _ => false,
        }
    }

    pub fn handle_rename_shortcut(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.close_new_menu(cx);
        match self.active_tab() {
            Some(OpenTab::Request(t)) => {
                if let Some(rid) = t.saved_request_id.clone() {
                    let name = t.draft.name.clone();
                    self.focus_modal_name_input(name, window, cx);
                    self.modal_name_input
                        .update(cx, |i, cx| i.select_all(window, cx));
                    self.active_modal = Some(ActiveModal::Rename {
                        kind: TreeItemKind::Request,
                        id: rid,
                    });
                    cx.notify();
                } else {
                    self.name_input.update(cx, |i, cx| {
                        i.focus(window, cx);
                        i.select_all(window, cx);
                    });
                    cx.notify();
                }
                true
            }
            Some(OpenTab::Container(c)) => {
                let kind = if c.is_collection {
                    TreeItemKind::Collection
                } else {
                    TreeItemKind::Folder
                };
                let id = c.id.clone();
                let name = c.name.clone();
                self.focus_modal_name_input(name, window, cx);
                self.modal_name_input
                    .update(cx, |i, cx| i.select_all(window, cx));
                self.active_modal = Some(ActiveModal::Rename { kind, id });
                cx.notify();
                true
            }
            _ => false,
        }
    }
}
