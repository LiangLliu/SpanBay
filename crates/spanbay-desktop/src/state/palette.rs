//! Headless Command Palette (`⌘K`) index, fuzzy matcher, and frecency ranker.

use std::collections::BTreeMap;

use spanbay_core::model::HttpMethod;
use spanbay_core::model::settings::Language;

use crate::i18n::tr;

use super::shell::{EnvironmentResourceTarget, NavModule, SettingsSection, UtilityDialog};

/// Visual category in the command palette list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaletteCategory {
    NeedsYou,
    Wizard,
    Navigation,
    Entity,
    Workspace,
    Utility,
    Settings,
    Command,
}

impl PaletteCategory {
    #[must_use]
    pub const fn label(self, lang: Language) -> &'static str {
        let sh = tr(lang).shell();
        match self {
            Self::NeedsYou => sh.palette_cat_needs_you(),
            Self::Wizard => sh.palette_cat_wizard(),
            Self::Navigation => sh.palette_cat_navigation(),
            Self::Entity => sh.palette_cat_entity(),
            Self::Workspace => sh.palette_cat_workspace(),
            Self::Utility => sh.palette_cat_utility(),
            Self::Settings => sh.palette_cat_settings(),
            Self::Command => sh.palette_cat_command(),
        }
    }
}

/// Concrete intent dispatched when a palette item is chosen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PaletteAction {
    Navigate(NavModule),
    OpenSettings(SettingsSection),
    OpenUtility(UtilityDialog),
    OpenEnvironmentResource(EnvironmentResourceTarget),
    OpenCollectionRunner,
    SwitchWorkspace(String),
    OpenChatSession(String),
    OpenRequestById(String),
    OpenMockServer(String),
    OpenFlow(String),
    OpenProvider(String),
    OpenGateway,
    OpenSniffWizard,
    OpenGatewaySetup,
    ToggleSidebar,
    ToggleShortcutsOverlay,
    CycleThemeMode,
    ToggleLanguage,
}

/// Dynamic workspace and shared-AI entities indexed into the Command Palette.
#[derive(Debug, Default, Clone)]
pub struct PaletteDynamicItems {
    pub requests: Vec<(String, HttpMethod, String)>,
    pub chats: Vec<(String, String)>,
    pub mocks: Vec<(String, String, bool)>,
    pub flows: Vec<(String, String)>,
    pub providers: Vec<(String, String)>,
}

/// One searchable entry in the command palette.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaletteItem {
    pub id: String,
    pub category: PaletteCategory,
    pub title: String,
    pub subtitle: Option<String>,
    pub badge_label: Option<String>,
    pub keywords: String,
    pub shortcut: Option<String>,
    pub action: PaletteAction,
}

/// Pure-Rust command palette ranking engine (100% unit-testable without UI).
#[derive(Debug, Default)]
pub struct PaletteEngine {
    items: Vec<PaletteItem>,
    lower_fields: Vec<(String, String)>,
}

impl PaletteEngine {
    #[cfg(test)]
    #[must_use]
    pub fn build_full(
        lang: Language,
        workspaces: &[(String, String)],
        attention_sessions: &[(String, String)],
        dynamic: &PaletteDynamicItems,
    ) -> Self {
        Self::build_full_with_shortcuts(
            lang,
            workspaces,
            attention_sessions,
            dynamic,
            &BTreeMap::new(),
            crate::shortcuts::ShortcutOs::current(),
        )
    }

    #[must_use]
    pub fn build_full_with_shortcuts(
        lang: Language,
        workspaces: &[(String, String)],
        attention_sessions: &[(String, String)],
        dynamic: &PaletteDynamicItems,
        overrides: &BTreeMap<String, String>,
        os: crate::shortcuts::ShortcutOs,
    ) -> Self {
        let sh = tr(lang).shell();
        let other_lang = match lang {
            Language::ZhCn => Language::En,
            Language::En => Language::ZhCn,
        };
        let mut items = Vec::with_capacity(96);

        for (session_id, title) in attention_sessions {
            items.push(PaletteItem {
                id: format!("attn:{session_id}"),
                category: PaletteCategory::NeedsYou,
                title: title.clone(),
                subtitle: Some(sh.palette_needs_approval().into()),
                badge_label: Some(sh.palette_badge_gate().into()),
                keywords: format!("approval gate chat {title}"),
                shortcut: None,
                action: PaletteAction::OpenChatSession(session_id.clone()),
            });
        }

        // Quick Wizards
        items.push(PaletteItem {
            id: "wiz:sniff-provider".into(),
            category: PaletteCategory::Wizard,
            title: sh.palette_wiz_sniff_title().into(),
            subtitle: Some(sh.palette_wiz_sniff_sub().into()),
            badge_label: Some("AI".into()),
            keywords: sh.palette_wiz_sniff_kw().into(),
            shortcut: None,
            action: PaletteAction::OpenSniffWizard,
        });
        items.push(PaletteItem {
            id: "wiz:gateway-setup".into(),
            category: PaletteCategory::Wizard,
            title: sh.palette_wiz_setup_title().into(),
            subtitle: Some("Claude Code / Codex / OpenCode / Gemini CLI / Cursor / Zed".into()),
            badge_label: Some("GW".into()),
            keywords: sh.palette_wiz_setup_kw().into(),
            shortcut: None,
            action: PaletteAction::OpenGatewaySetup,
        });
        items.push(PaletteItem {
            id: "wiz:gateway".into(),
            category: PaletteCategory::Wizard,
            title: sh.palette_wiz_gateway_title().into(),
            subtitle: Some(sh.palette_wiz_gateway_sub().into()),
            badge_label: Some("GW".into()),
            keywords: sh.palette_wiz_gateway_kw().into(),
            shortcut: None,
            action: PaletteAction::OpenGateway,
        });

        for module in NavModule::ALL {
            let zh_label = module.label(Language::ZhCn);
            let en_label = module.label(Language::En);
            items.push(PaletteItem {
                id: format!("nav:{}", module.id_slug()),
                category: PaletteCategory::Navigation,
                title: module.label(lang).into(),
                subtitle: Some(module.label(other_lang).into()),
                badge_label: None,
                keywords: format!("{zh_label} {en_label}"),
                shortcut: module.shortcut_label_for(overrides, os),
                action: PaletteAction::Navigate(module),
            });
        }

        // Dynamic Workspace & AI entities
        for (req_id, method, name) in dynamic.requests.iter().take(40) {
            items.push(PaletteItem {
                id: format!("req:{req_id}"),
                category: PaletteCategory::Entity,
                title: name.clone(),
                subtitle: Some(sh.palette_entity_request().into()),
                badge_label: Some(method.as_str().to_owned()),
                keywords: format!("{} {method} {name}", sh.palette_entity_request_kw()),
                shortcut: None,
                action: PaletteAction::OpenRequestById(req_id.clone()),
            });
        }
        for (sid, title) in dynamic.chats.iter().take(20) {
            items.push(PaletteItem {
                id: format!("chat:{sid}"),
                category: PaletteCategory::Entity,
                title: title.clone(),
                subtitle: Some(sh.palette_entity_chat().into()),
                badge_label: Some(sh.palette_badge_chat().into()),
                keywords: format!("{} {title}", sh.palette_entity_chat_kw()),
                shortcut: None,
                action: PaletteAction::OpenChatSession(sid.clone()),
            });
        }
        for (mid, name, running) in dynamic.mocks.iter().take(20) {
            items.push(PaletteItem {
                id: format!("mock:{mid}"),
                category: PaletteCategory::Entity,
                title: name.clone(),
                subtitle: Some(
                    if *running {
                        sh.palette_entity_mock_running()
                    } else {
                        sh.palette_entity_mock()
                    }
                    .into(),
                ),
                badge_label: Some(if *running { "LIVE" } else { "MOCK" }.into()),
                keywords: format!("{} {name}", sh.palette_entity_mock_kw()),
                shortcut: None,
                action: PaletteAction::OpenMockServer(mid.clone()),
            });
        }
        for (fid, name) in dynamic.flows.iter().take(20) {
            items.push(PaletteItem {
                id: format!("flow:{fid}"),
                category: PaletteCategory::Entity,
                title: name.clone(),
                subtitle: Some(sh.palette_entity_flow().into()),
                badge_label: Some(sh.palette_badge_flow().into()),
                keywords: format!("{} {name}", sh.palette_entity_flow_kw()),
                shortcut: None,
                action: PaletteAction::OpenFlow(fid.clone()),
            });
        }
        for (pid, name) in dynamic.providers.iter().take(20) {
            items.push(PaletteItem {
                id: format!("prov:{pid}"),
                category: PaletteCategory::Entity,
                title: name.clone(),
                subtitle: Some(sh.palette_entity_provider().into()),
                badge_label: Some("AI".into()),
                keywords: format!("{} {name}", sh.palette_entity_provider_kw()),
                shortcut: None,
                action: PaletteAction::OpenProvider(pid.clone()),
            });
        }

        for (ws_id, ws_name) in workspaces {
            items.push(PaletteItem {
                id: format!("ws:{ws_id}"),
                category: PaletteCategory::Workspace,
                title: ws_name.clone(),
                subtitle: Some(sh.palette_switch_workspace().into()),
                badge_label: None,
                keywords: format!("{} {ws_name}", sh.palette_workspace_kw()),
                shortcut: None,
                action: PaletteAction::SwitchWorkspace(ws_id.clone()),
            });
        }

        for utility in UtilityDialog::ALL {
            let zh_label = utility.label(Language::ZhCn);
            let en_label = utility.label(Language::En);
            items.push(PaletteItem {
                id: format!("util:{en_label}"),
                category: PaletteCategory::Utility,
                title: utility.label(lang).into(),
                subtitle: Some(sh.palette_utility_sub().into()),
                badge_label: None,
                keywords: format!("{zh_label} {en_label}"),
                shortcut: None,
                action: PaletteAction::OpenUtility(utility),
            });
        }
        // Canonical deep-links for workspace tools previously duplicated inside UtilityPanel.
        let zh_sh = tr(Language::ZhCn).shell();
        let en_sh = tr(Language::En).shell();
        let zh_env = tr(Language::ZhCn).environments();
        let en_env = tr(Language::En).environments();
        items.push(PaletteItem {
            id: "deep:global-profiles".into(),
            category: PaletteCategory::Utility,
            title: tr(lang).environments().sidebar_global_profiles().into(),
            subtitle: Some(sh.palette_deep_global_profiles_sub().into()),
            badge_label: None,
            keywords: format!(
                "{} {} global profile proxy network",
                zh_env.sidebar_global_profiles(),
                en_env.sidebar_global_profiles()
            ),
            shortcut: None,
            action: PaletteAction::OpenEnvironmentResource(
                EnvironmentResourceTarget::GlobalProfiles,
            ),
        });
        items.push(PaletteItem {
            id: "deep:global-vault".into(),
            category: PaletteCategory::Utility,
            title: tr(lang).environments().sidebar_global_vault().into(),
            subtitle: Some(sh.palette_deep_global_vault_sub().into()),
            badge_label: None,
            keywords: format!(
                "{} {} global vault secret variable",
                zh_env.sidebar_global_vault(),
                en_env.sidebar_global_vault()
            ),
            shortcut: None,
            action: PaletteAction::OpenEnvironmentResource(EnvironmentResourceTarget::GlobalVault),
        });
        items.push(PaletteItem {
            id: "deep:cookies".into(),
            category: PaletteCategory::Utility,
            title: sh.util_cookies().into(),
            subtitle: Some(sh.palette_deep_cookies_sub().into()),
            badge_label: None,
            keywords: format!(
                "{} {} cookie jar",
                zh_sh.util_cookies(),
                en_sh.util_cookies()
            ),
            shortcut: None,
            action: PaletteAction::OpenEnvironmentResource(EnvironmentResourceTarget::Cookies),
        });
        items.push(PaletteItem {
            id: "deep:certificates".into(),
            category: PaletteCategory::Utility,
            title: sh.util_certificates().into(),
            subtitle: Some(sh.palette_deep_certs_sub().into()),
            badge_label: None,
            keywords: format!(
                "{} {} tls mtls ca cert",
                zh_sh.util_certificates(),
                en_sh.util_certificates()
            ),
            shortcut: None,
            action: PaletteAction::OpenEnvironmentResource(EnvironmentResourceTarget::Certificates),
        });
        items.push(PaletteItem {
            id: "deep:sync".into(),
            category: PaletteCategory::Utility,
            title: sh.util_sync().into(),
            subtitle: Some(sh.palette_deep_sync_sub().into()),
            badge_label: None,
            keywords: format!(
                "{} {} sync git folder",
                zh_sh.util_sync(),
                en_sh.util_sync()
            ),
            shortcut: None,
            action: PaletteAction::OpenSettings(SettingsSection::Data),
        });
        items.push(PaletteItem {
            id: "deep:runner".into(),
            category: PaletteCategory::Utility,
            title: sh.util_runner().into(),
            subtitle: Some(sh.palette_deep_runner_sub().into()),
            badge_label: None,
            keywords: format!(
                "{} {} collection run batch",
                zh_sh.util_runner(),
                en_sh.util_runner()
            ),
            shortcut: None,
            action: PaletteAction::OpenCollectionRunner,
        });

        for section in SettingsSection::ALL {
            let zh_label = section.label(Language::ZhCn);
            let en_label = section.label(Language::En);
            let grp_zh = section.group().label(Language::ZhCn);
            let grp_en = section.group().label(Language::En);
            items.push(PaletteItem {
                id: format!("settings:{en_label}"),
                category: PaletteCategory::Settings,
                title: format!("{} › {}", section.group().label(lang), section.label(lang)),
                subtitle: Some(sh.palette_cat_settings().into()),
                badge_label: None,
                keywords: format!(
                    "{} {grp_zh} {grp_en} {zh_label} {en_label}",
                    sh.palette_settings_kw()
                ),
                shortcut: None,
                action: PaletteAction::OpenSettings(section),
            });
        }

        items.push(PaletteItem {
            id: "cmd:toggle-sidebar".into(),
            category: PaletteCategory::Command,
            title: sh.palette_cmd_toggle_sidebar().into(),
            subtitle: None,
            badge_label: None,
            keywords: sh.palette_cmd_toggle_sidebar_kw().into(),
            shortcut: crate::shortcuts::shortcut_label("app.sidebar", overrides, os),
            action: PaletteAction::ToggleSidebar,
        });
        items.push(PaletteItem {
            id: "cmd:shortcuts-overlay".into(),
            category: PaletteCategory::Command,
            title: sh.palette_cmd_shortcuts_overlay().into(),
            subtitle: None,
            badge_label: None,
            keywords: sh.palette_cmd_shortcuts_overlay_kw().into(),
            shortcut: crate::shortcuts::shortcut_label("app.shortcuts", overrides, os),
            action: PaletteAction::ToggleShortcutsOverlay,
        });
        items.push(PaletteItem {
            id: "cmd:cycle-theme".into(),
            category: PaletteCategory::Command,
            title: sh.palette_cmd_cycle_theme().into(),
            subtitle: None,
            badge_label: None,
            keywords: sh.palette_cmd_cycle_theme_kw().into(),
            shortcut: None,
            action: PaletteAction::CycleThemeMode,
        });
        items.push(PaletteItem {
            id: "cmd:toggle-lang".into(),
            category: PaletteCategory::Command,
            title: sh.palette_cmd_toggle_lang().into(),
            subtitle: None,
            badge_label: None,
            keywords: sh.palette_cmd_toggle_lang_kw().into(),
            shortcut: None,
            action: PaletteAction::ToggleLanguage,
        });

        let lower_fields = items
            .iter()
            .map(|i| (i.title.to_lowercase(), i.keywords.to_lowercase()))
            .collect();
        Self {
            items,
            lower_fields,
        }
    }

    /// Returns the underlying indexed items slice.
    #[must_use]
    pub fn items(&self) -> &[PaletteItem] {
        &self.items
    }

    /// Searches and ranks item indices by fuzzy score + frecency boost using precomputed lowercase
    /// fields so repeated keystrokes allocate zero per-item temporary `String`s.
    #[must_use]
    pub fn search_indices(
        &self,
        query: &str,
        frecency: &BTreeMap<String, (u32, i64)>,
        limit: usize,
    ) -> Vec<usize> {
        let trimmed = query.trim();
        let (cmd_only, raw_term) = match trimmed.strip_prefix('>') {
            Some(rest) => (true, rest.trim()),
            None => (false, trimmed),
        };
        let q_lower = raw_term.to_lowercase();
        let mut scored: Vec<(i64, usize)> = self
            .items
            .iter()
            .enumerate()
            .filter(|(_, item)| {
                !cmd_only
                    || matches!(
                        item.category,
                        PaletteCategory::Command
                            | PaletteCategory::Wizard
                            | PaletteCategory::Utility
                    )
            })
            .filter_map(|(idx, item)| {
                let base = if raw_term.is_empty() {
                    category_base_priority(item.category)
                } else {
                    let (tl, kl) = self
                        .lower_fields
                        .get(idx)
                        .map(|(t, k)| (Some(t.as_str()), Some(k.as_str())))
                        .unwrap_or((None, None));
                    fuzzy_score_with_lower(
                        raw_term,
                        Some(&q_lower),
                        &item.title,
                        tl,
                        &item.keywords,
                        kl,
                    )?
                };
                let boost = frecency
                    .get(&item.id)
                    .map_or(0_i64, |(count, _)| i64::from((*count).min(50)) * 8);
                Some((base + boost, idx))
            })
            .collect();
        scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        scored.into_iter().take(limit).map(|(_, idx)| idx).collect()
    }

    /// Searches and ranks items by fuzzy score + frecency boost.
    ///
    /// A leading `>` filters exclusively to executable commands, wizards, and utilities
    /// (`⇧⌘P` / `Ctrl+Shift+P` command-palette mode).
    #[must_use]
    pub fn search<'a>(
        &'a self,
        query: &str,
        frecency: &BTreeMap<String, (u32, i64)>,
        limit: usize,
    ) -> Vec<&'a PaletteItem> {
        self.search_indices(query, frecency, limit)
            .into_iter()
            .filter_map(|idx| self.items.get(idx))
            .collect()
    }
}

fn category_base_priority(cat: PaletteCategory) -> i64 {
    match cat {
        PaletteCategory::NeedsYou => 500,
        PaletteCategory::Navigation => 340,
        PaletteCategory::Wizard => 300,
        PaletteCategory::Entity => 260,
        PaletteCategory::Command => 220,
        PaletteCategory::Workspace => 200,
        PaletteCategory::Utility => 160,
        PaletteCategory::Settings => 100,
    }
}

/// Zero-allocation ASCII case-insensitive substring check (`needle` may be any case).
#[inline]
#[must_use]
pub fn contains_ascii_case_insensitive(haystack: &str, needle: &str) -> bool {
    let h = haystack.as_bytes();
    let n = needle.as_bytes();
    let Some((&last, prefix)) = n.split_last() else {
        return true;
    };
    if h.len() < n.len() {
        return false;
    }
    memchr::memchr2_iter(
        last.to_ascii_lowercase(),
        last.to_ascii_uppercase(),
        &h[prefix.len()..],
    )
    .any(|index| h[index..index + prefix.len()].eq_ignore_ascii_case(prefix))
}

/// Case-insensitive substring search without allocations for ASCII, with Unicode lowercase fallback.
#[inline]
#[must_use]
pub fn contains_case_insensitive(haystack: &str, needle: &str) -> bool {
    if contains_ascii_case_insensitive(haystack, needle) {
        return true;
    }
    if needle.is_ascii() && haystack.is_ascii() {
        return false;
    }
    let folded = if needle
        .chars()
        .all(|ch| ch.to_lowercase().eq(std::iter::once(ch)))
    {
        std::borrow::Cow::Borrowed(needle)
    } else {
        std::borrow::Cow::Owned(needle.to_lowercase())
    };
    if haystack.is_ascii() {
        return contains_ascii_case_insensitive(haystack, &folded);
    }
    haystack.to_lowercase().contains(folded.as_ref())
}

#[cfg(test)]
pub(crate) fn fuzzy_score(query: &str, title: &str, keywords: &str) -> Option<i64> {
    let q_lower = query.to_lowercase();
    fuzzy_score_with_lower(query, Some(&q_lower), title, None, keywords, None)
}

fn fuzzy_score_with_lower(
    query: &str,
    query_lower: Option<&str>,
    title: &str,
    title_lower: Option<&str>,
    keywords: &str,
    keywords_lower: Option<&str>,
) -> Option<i64> {
    let title_score = score_single_field(query, query_lower, title, title_lower, true);
    let kw_score = score_single_field(query, query_lower, keywords, keywords_lower, false);
    match (title_score, kw_score) {
        (Some(t), Some(k)) => Some(t.max(k)),
        (Some(t), None) => Some(t),
        (None, Some(k)) => Some(k),
        (None, None) => None,
    }
}

fn score_single_field(
    query: &str,
    query_lower: Option<&str>,
    field: &str,
    precomputed_lower: Option<&str>,
    is_title: bool,
) -> Option<i64> {
    if field.is_empty() {
        return None;
    }
    if query.is_ascii() && field.is_ascii() {
        let q_bytes = query.as_bytes();
        let f_bytes = field.as_bytes();
        if f_bytes.eq_ignore_ascii_case(q_bytes) {
            return Some(if is_title { 1_000 } else { 700 });
        }
        if f_bytes.len() >= q_bytes.len() && f_bytes[..q_bytes.len()].eq_ignore_ascii_case(q_bytes)
        {
            return Some(if is_title { 800 } else { 550 });
        }
        if contains_ascii_case_insensitive(field, query) {
            return Some(if is_title { 600 } else { 400 });
        }
        let mut q_idx = 0usize;
        let mut consecutive = 0_i64;
        let mut score = if is_title { 120_i64 } else { 80_i64 };
        for &b in f_bytes {
            if b.eq_ignore_ascii_case(&q_bytes[q_idx]) {
                q_idx += 1;
                consecutive += 1;
                score += 10 + consecutive * 4;
                if q_idx == q_bytes.len() {
                    return Some(score);
                }
            } else {
                consecutive = 0;
            }
        }
        return None;
    }
    let q = query_lower.unwrap_or(query);
    let owned_lower;
    let field_lower = match precomputed_lower {
        Some(s) => s,
        None => {
            owned_lower = field.to_lowercase();
            owned_lower.as_str()
        }
    };
    if field_lower == q {
        return Some(if is_title { 1_000 } else { 700 });
    }
    if field_lower.starts_with(q) {
        return Some(if is_title { 800 } else { 550 });
    }
    if field_lower.contains(q) {
        return Some(if is_title { 600 } else { 400 });
    }
    // Ordered subsequence strictly within this single field (never across title + keywords).
    let mut chars = q.chars().peekable();
    let mut consecutive = 0_i64;
    let mut score = if is_title { 120_i64 } else { 80_i64 };
    for ch in field_lower.chars() {
        if chars.peek() == Some(&ch) {
            chars.next();
            consecutive += 1;
            score += 10 + consecutive * 4;
            if chars.peek().is_none() {
                return Some(score);
            }
        } else {
            consecutive = 0;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    impl PaletteEngine {
        fn build_default(
            lang: Language,
            workspaces: &[(String, String)],
            attention_sessions: &[(String, String)],
        ) -> Self {
            Self::build_full(
                lang,
                workspaces,
                attention_sessions,
                &PaletteDynamicItems::default(),
            )
        }
    }

    #[test]
    fn ranks_needs_you_first_and_matches_bilingual_queries() {
        let engine = PaletteEngine::build_default(
            Language::ZhCn,
            &[("ws1".into(), "Payment API".into())],
            &[("chat1".into(), "Fix 502".into())],
        );
        let empty = BTreeMap::new();
        let top = engine.search("", &empty, 5);
        assert_eq!(top[0].category, PaletteCategory::NeedsYou);

        let hits = engine.search("mcp", &empty, 5);
        assert!(
            hits.iter()
                .any(|h| h.action == PaletteAction::OpenSettings(SettingsSection::Mcp))
        );

        let ws_hits = engine.search("payment", &empty, 5);
        assert!(
            ws_hits
                .iter()
                .any(|h| h.action == PaletteAction::SwitchWorkspace("ws1".into()))
        );
    }

    #[test]
    fn leading_gt_filters_to_commands_and_wizards_only() {
        let engine = PaletteEngine::build_default(
            Language::En,
            &[("ws1".into(), "Payment API".into())],
            &[],
        );
        let empty = BTreeMap::new();
        let cmds = engine.search(">", &empty, 30);
        assert!(!cmds.is_empty());
        assert!(cmds.iter().all(|item| {
            matches!(
                item.category,
                PaletteCategory::Command | PaletteCategory::Wizard | PaletteCategory::Utility
            )
        }));
    }

    #[test]
    fn palette_shortcuts_reflect_live_overrides_and_platform() {
        let mut overrides = BTreeMap::new();
        overrides.insert("app.sidebar".to_owned(), "secondary-shift-k".to_owned());
        overrides.insert("nav.1".to_owned(), "secondary-shift-1".to_owned());
        let engine = PaletteEngine::build_full_with_shortcuts(
            Language::En,
            &[],
            &[],
            &PaletteDynamicItems::default(),
            &overrides,
            crate::shortcuts::ShortcutOs::Linux,
        );
        let empty = BTreeMap::new();
        let sidebar = engine
            .search("> toggle sidebar", &empty, 10)
            .into_iter()
            .find(|i| i.id == "cmd:toggle-sidebar")
            .expect("toggle-sidebar command");
        assert_eq!(sidebar.shortcut.as_deref(), Some("Ctrl+Shift+K"));
        let cheatsheet = engine
            .search("> shortcuts", &empty, 10)
            .into_iter()
            .find(|i| i.id == "cmd:shortcuts-overlay")
            .expect("shortcuts-overlay command");
        assert_eq!(cheatsheet.shortcut.as_deref(), Some("Ctrl+/"));
        let req_nav = engine
            .search("requests", &empty, 10)
            .into_iter()
            .find(|i| i.action == PaletteAction::Navigate(NavModule::Requests))
            .expect("requests nav item");
        assert_eq!(req_nav.shortcut.as_deref(), Some("Ctrl+Shift+1"));
    }

    #[test]
    fn zero_alloc_case_insensitive_helpers_match_ascii_and_unicode() {
        assert!(contains_ascii_case_insensitive(
            "Payment API /v1/orders",
            "API"
        ));
        assert!(contains_ascii_case_insensitive("Payment API", "payment"));
        assert!(!contains_ascii_case_insensitive("Payment", "payment-api"));
        assert!(contains_case_insensitive("智能体网关 MCP Server", "mcp"));
        assert!(contains_case_insensitive("智能体网关 MCP Server", "网关"));
        assert!(!contains_case_insensitive("Payment API", "网关"));
        assert!(contains_case_insensitive("Kelvin", "K"));
        assert!(contains_case_insensitive("KELVIN", "K"));
        assert!(fuzzy_score("kel", "Kelvin", "").is_some());
        assert_eq!(
            fuzzy_score("payapi", "Payment API", ""),
            fuzzy_score("PAYAPI", "Payment API", "")
        );
    }

    #[test]
    fn precomputed_search_preserves_unicode_targets_and_frecency_order() {
        let dynamic = PaletteDynamicItems {
            requests: vec![
                ("order-a".into(), HttpMethod::Get, "Order Alpha".into()),
                ("order-b".into(), HttpMethod::Get, "Order Beta".into()),
                ("unicode".into(), HttpMethod::Get, "Éléphant".into()),
            ],
            ..PaletteDynamicItems::default()
        };
        let engine = PaletteEngine::build_full(Language::En, &[], &[], &dynamic);
        let empty = BTreeMap::new();
        let unicode = engine.search_indices("ÉLÉPHANT", &empty, 24);
        assert!(
            unicode.iter().any(|&idx| engine.items()[idx].action
                == PaletteAction::OpenRequestById("unicode".into()))
        );
        let order = engine.search_indices("Order", &empty, 24);
        let request_items: Vec<_> = order
            .iter()
            .filter_map(|&idx| match &engine.items()[idx].action {
                PaletteAction::OpenRequestById(id) => Some(id.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(request_items, ["order-a", "order-b"]);
        let boosted = engine
            .items()
            .iter()
            .find(|item| item.action == PaletteAction::OpenRequestById("order-b".into()))
            .expect("order-b");
        let frecency = BTreeMap::from([(boosted.id.clone(), (10, 100))]);
        let order = engine.search_indices("Order", &frecency, 24);
        assert_eq!(
            engine.items()[order[0]].action,
            PaletteAction::OpenRequestById("order-b".into())
        );
        assert!(
            !engine
                .search("> Order", &empty, 24)
                .iter()
                .any(|item| matches!(item.action, PaletteAction::OpenRequestById(_)))
        );
    }
}
