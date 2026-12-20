// SPDX-License-Identifier: AGPL-3.0-only

//! The Appearance page's rows that act on the active theme (M9 step 6c, MatterLite.md §11.4):
//!
//! - **Save as YAML** writes the theme as it shows (the account's theme with its chat colours,
//!   say) into the themes folder, to edit or share it there.
//! - **Upload to Mattermost** makes it the account's theme (the `theme` preference, as the
//!   webapp's custom theme), so the webapp and the other apps show it too. It asks first.

use std::cell::RefCell;

use ml_themes::settings::active_theme_kind;
use ml_themes::{AppearanceManager, ThemeKind, ThemeSettings, mattermost, theme_files};
use mm_model::Preference;
use mm_model::preference::keys;
use mm_sync::Command;
use warpui::{AppContext, SingletonEntity as _};

use crate::account_theme::AccountThemeFollower;
use crate::session::Session;
use crate::settings_pages::{Change, Control, Effect, Row, SettingKey};

thread_local! {
    /// What the last Save or Upload did, shown as that row's description.
    static NOTICE: RefCell<Option<(SettingKey, String)>> = const { RefCell::new(None) };
}

fn notice(key: SettingKey) -> Option<String> {
    NOTICE.with(|notice| {
        notice
            .borrow()
            .as_ref()
            .filter(|(of, _)| *of == key)
            .map(|(_, text)| text.clone())
    })
}

fn set_notice(key: SettingKey, text: String) {
    NOTICE.with(|notice| *notice.borrow_mut() = Some((key, text)));
}

fn active_kind(app: &AppContext) -> ThemeKind {
    active_theme_kind(ThemeSettings::as_ref(app), app)
}

/// The signed-in account, when it can save to the server.
fn ready_session(app: &AppContext) -> Option<&Session> {
    if !app.has_singleton_model::<Session>() {
        return None;
    }
    let session = Session::as_ref(app);
    session
        .active()
        .is_some_and(|active| active.ready)
        .then_some(session)
}

pub(crate) fn rows(app: &AppContext) -> Vec<Row> {
    let save = Row {
        key: SettingKey::SaveThemeYaml,
        label: "Save as YAML".into(),
        description: notice(SettingKey::SaveThemeYaml).unwrap_or_else(|| {
            "Write the theme as it shows into the themes folder, to edit it there or share it."
                .to_owned()
        }),
        control: Control::Button {
            value: String::new(),
            label: "Save as YAML",
        },
        enabled: true,
        chat: None,
    };
    let (description, enabled) = if active_kind(app) == ThemeKind::MattermostAccount {
        (
            "The theme is your Mattermost account's already.".to_owned(),
            false,
        )
    } else if ready_session(app).is_none() {
        (
            "Sign in, and be online, to save the theme to your Mattermost account.".to_owned(),
            false,
        )
    } else {
        (
            notice(SettingKey::UploadTheme).unwrap_or_else(|| {
                "Make the theme your Mattermost account's, so the webapp and the other apps \
                 show it too. Saved to your Mattermost account."
                    .to_owned()
            }),
            true,
        )
    };
    let upload = Row {
        key: SettingKey::UploadTheme,
        label: "Upload to Mattermost".into(),
        description,
        control: Control::Button {
            value: String::new(),
            label: "Upload…",
        },
        enabled,
        chat: None,
    };
    vec![save, upload]
}

/// A change to one of these rows: `None` when `key` isn't one of them.
pub(crate) fn apply(
    key: SettingKey,
    change: Change,
    app: &mut AppContext,
) -> Option<Option<Effect>> {
    match (key, change) {
        (SettingKey::SaveThemeYaml, Change::Press) => {
            let text = match theme_files::save_active_theme(app) {
                Ok(path) => format!(
                    "Saved as {} in the themes folder.",
                    path.file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_default()
                ),
                Err(error) => {
                    log::warn!("Couldn't save the theme: {error:#}");
                    format!("Couldn't save the theme: {error:#}")
                }
            };
            set_notice(key, text);
            Some(None)
        }
        (SettingKey::UploadTheme, Change::Press) => Some(
            (ready_session(app).is_some() && active_kind(app) != ThemeKind::MattermostAccount)
                .then_some(Effect::Confirm(key)),
        ),
        _ => None,
    }
}

pub(crate) fn confirm_label(key: SettingKey) -> Option<String> {
    (key == SettingKey::UploadTheme).then(|| "Replace my Mattermost theme".to_owned())
}

/// Uploads the theme once confirmed: the account's theme for the shown team if it has its own,
/// else for all teams.
pub(crate) fn confirmed(key: SettingKey, app: &mut AppContext) {
    if key != SettingKey::UploadTheme {
        return;
    }
    let kind = active_kind(app);
    let theme = AppearanceManager::as_ref(app).themes().theme(&kind);
    let Some(session) = ready_session(app) else {
        return;
    };
    let team = app
        .has_singleton_model::<AccountThemeFollower>()
        .then(|| AccountThemeFollower::as_ref(app).team().cloned())
        .flatten();
    let name = team
        .filter(|team| {
            session
                .store()
                .and_then(|store| store.read().ok())
                .is_some_and(|store| store.preference(keys::THEME, team.as_str()).is_some())
        })
        .map(|team| team.as_str().to_owned())
        .unwrap_or_default();
    session.send(Command::SavePreferences(vec![upload_preference(
        mattermost::to_mattermost_json(&theme),
        name,
    )]));
    set_notice(
        key,
        format!(
            "Sent {kind} to your Mattermost account. To follow it here as well, choose the \
             theme \"Mattermost account\"."
        ),
    );
}

/// The `theme` preference that uploads `json`: for the team `name`, or all teams ("").
pub(crate) fn upload_preference(json: String, name: String) -> Preference {
    Preference {
        user_id: Default::default(),
        category: keys::THEME.to_owned(),
        name,
        value: json,
    }
}

#[cfg(test)]
#[path = "settings_themes_tests.rs"]
mod tests;
