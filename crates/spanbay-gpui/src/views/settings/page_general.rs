//! Settings › General page: interface language, startup behavior, and background notifications.

use gpui_kit::{Context, IntoElement as _, ParentElement as _, SharedString, Styled as _, div, px};
use spanbay_desktop::core::model::settings::{
    LanguagePreference, NotifyWhenAway, SettingsSection as CoreSection,
};

use crate::ui::{
    Disableable as _, UiIcon, btn_ghost, icon_xs, segmented_toggle, select_dropdown, setting_row,
    settings_section, toggle_switch, v_col,
};

use super::SettingsView;

const LANG_EN_LABEL: &str = "English";

/// Returns the Settings › General language dropdown label for `pref` in the active UI language.
///
/// Only [`LanguagePreference::System`] is localized (`跟随系统` / `Follow system`); the Chinese
/// and English options always render as their endonyms (`中文` / `English`).
#[must_use]
pub(crate) fn language_dropdown_label(
    pref: LanguagePreference,
    cx: &gpui_kit::App,
) -> &'static str {
    let s = crate::ui::tr(cx).settings();
    match pref {
        LanguagePreference::System => s.language_system(),
        // Endonym stored identically in en/zh-CN locales so check-i18n stays clean while never translating.
        LanguagePreference::ZhCn => s.language_zh_label(),
        LanguagePreference::En => LANG_EN_LABEL,
    }
}

pub fn render_general(view: &SettingsView, cx: &mut Context<SettingsView>) -> gpui_kit::Div {
    let general = &view.settings.general;
    let notif_idx = match general.notify_when_away {
        NotifyWhenAway::Off => 0,
        NotifyWhenAway::Gates => 1,
        NotifyWhenAway::GatesAndFinished => 2,
    };

    let s = crate::ui::tr(cx).settings();
    let lang_label = language_dropdown_label(general.language, cx);
    let lang_options = vec![
        (
            SharedString::from(language_dropdown_label(LanguagePreference::System, cx)),
            LanguagePreference::System,
        ),
        (
            SharedString::from(language_dropdown_label(LanguagePreference::ZhCn, cx)),
            LanguagePreference::ZhCn,
        ),
        (
            SharedString::from(language_dropdown_label(LanguagePreference::En, cx)),
            LanguagePreference::En,
        ),
    ];
    let ent_lang = cx.entity().clone();
    let ent_notif = cx.entity().clone();
    let notif_labels = [
        s.notify_off(),
        s.page_general_gates_only(),
        s.page_general_gates_finished(),
    ];

    v_col()
        .w_full()
        .gap(px(20.0))
        .child(settings_section(
            crate::ui::tr(cx).settings().page_general_language_startup(),
            Some(
                btn_ghost(
                    "gen-reset-sec",
                    crate::ui::tr(cx).settings().page_defaults_reset(),
                )
                .icon(icon_xs(UiIcon::RotateCcw))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.reset_keys(
                        CoreSection::General,
                        Some(vec!["language".into(), "restore_session".into()]),
                        cx,
                    );
                }))
                .into_any_element(),
            ),
            v_col()
                .w_full()
                .child(setting_row(
                    crate::ui::tr(cx).settings().f_general_language(),
                    None,
                    Some(SharedString::from(
                        crate::ui::tr(cx)
                            .settings()
                            .page_general_switch_ui_copy_immediately_ai(),
                    )),
                    select_dropdown(
                        "gen-lang",
                        lang_label,
                        false,
                        160.0,
                        lang_options,
                        general.language,
                        move |pref, _, cx| {
                            let val = match pref {
                                LanguagePreference::System => "system",
                                LanguagePreference::ZhCn => "zh-CN",
                                LanguagePreference::En => "en",
                            };
                            ent_lang.update(cx, |this, cx| {
                                this.patch_section(
                                    CoreSection::General,
                                    serde_json::json!({ "language": val }),
                                    cx,
                                );
                            });
                        },
                        cx,
                    ),
                    cx,
                ))
                .child(setting_row(
                    crate::ui::tr(cx)
                        .settings()
                        .page_general_restore_session_on_launch(),
                    None,
                    Some(SharedString::from(
                        crate::ui::tr(cx)
                            .settings()
                            .page_general_reopen_your_last_active_workspace(),
                    )),
                    toggle_switch("gen-restore", general.restore_session).on_change(cx.listener(
                        |this, checked: &bool, _, cx| {
                            this.patch_section(
                                CoreSection::General,
                                serde_json::json!({ "restore_session": *checked }),
                                cx,
                            );
                        },
                    )),
                    cx,
                )),
            cx,
        ))
        .child(settings_section(
            crate::ui::tr(cx)
                .settings()
                .page_general_background_notifications(),
            Some(
                btn_ghost(
                    "gen-reset-notif",
                    crate::ui::tr(cx).settings().page_defaults_reset(),
                )
                .icon(icon_xs(UiIcon::RotateCcw))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.reset_keys(
                        CoreSection::General,
                        Some(vec!["notify_when_away".into(), "dock_bounce".into()]),
                        cx,
                    );
                }))
                .into_any_element(),
            ),
            v_col()
                .w_full()
                .child(setting_row(
                    crate::ui::tr(cx)
                        .settings()
                        .page_general_notify_when_window_is_unfocused(),
                    None,
                    Some(SharedString::from(
                        crate::ui::tr(cx)
                            .settings()
                            .page_general_sent_only_while_spanbay_is(),
                    )),
                    segmented_toggle(
                        "gen-notify-seg",
                        &notif_labels,
                        notif_idx,
                        move |idx, _, cx| {
                            let val = match idx {
                                0 => "off",
                                2 => "gates_and_finished",
                                _ => "gates",
                            };
                            ent_notif.update(cx, |this, cx| {
                                this.patch_section(
                                    CoreSection::General,
                                    serde_json::json!({ "notify_when_away": val }),
                                    cx,
                                );
                            });
                        },
                        cx,
                    ),
                    cx,
                ))
                .child(setting_row(
                    crate::ui::tr(cx)
                        .settings()
                        .page_general_dock_attention_bounce(),
                    (general.notify_when_away == NotifyWhenAway::Off).then(|| {
                        SharedString::from(
                            crate::ui::tr(cx)
                                .settings()
                                .page_general_muted_by_setting_above(),
                        )
                    }),
                    Some(SharedString::from(
                        crate::ui::tr(cx)
                            .settings()
                            .page_general_bounce_the_dock_icon_once(),
                    )),
                    div().child(
                        toggle_switch("gen-dock-bounce", general.dock_bounce)
                            .disabled(general.notify_when_away == NotifyWhenAway::Off)
                            .on_change(cx.listener(|this, checked: &bool, _, cx| {
                                this.patch_section(
                                    CoreSection::General,
                                    serde_json::json!({ "dock_bounce": *checked }),
                                    cx,
                                );
                            })),
                    ),
                    cx,
                )),
            cx,
        ))
}
