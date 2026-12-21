// SPDX-License-Identifier: AGPL-3.0-only

//! The Profile page of the Mattermost account (M9 step 7c), the webapp's Profile settings:
//! the name, nickname and position, the username, the email (with the current password, as
//! the server asks) and the picture. Saved with `PUT /users/me/patch` and `/users/me/image`
//! (`Command::PatchProfile`, `SetProfileImage`, `RemoveProfileImage`).
//!
//! What the login provider fills in can't be changed here, as in the webapp: the fields an
//! LDAP or SAML server sets (`Ldap…AttributeSet`, `Saml…AttributeSet` in the client config),
//! the username of an LDAP or SAML account and the email of any single sign-on account.

use std::cell::RefCell;

use mm_model::User;
use mm_store::Store;
use mm_sync::Command;
use warpui::AppContext;

use crate::settings_pages::{Change, Control, Effect, Row, Section, SettingKey, SettingsPage};

/// The profile's text fields, in the view's text fields.
pub(crate) const TEXT_KEYS: [SettingKey; 5] = [
    SettingKey::FirstName,
    SettingKey::LastName,
    SettingKey::Nickname,
    SettingKey::Position,
    SettingKey::Username,
];

/// The Mattermost limits (`model.UserNicknameMaxRunes`, …).
const MAX_NAME: usize = 64;
const MAX_POSITION: usize = 128;

thread_local! {
    /// Why a field's text wasn't saved, shown as that row's description until it is.
    static NOTICE: RefCell<Option<(SettingKey, String)>> = const { RefCell::new(None) };
}

fn set_notice(notice: Option<(SettingKey, String)>) {
    NOTICE.with(|cell| *cell.borrow_mut() = notice);
}

pub(crate) fn profile_page(app: &AppContext) -> Vec<Section> {
    let mut sections = crate::settings_account::page(SettingsPage::Profile, app, profile_sections);
    NOTICE.with(|notice| {
        if let Some((key, text)) = notice.borrow().as_ref() {
            for row in sections
                .iter_mut()
                .flat_map(|section| section.rows.iter_mut())
            {
                if row.key == *key {
                    row.description = text.clone();
                }
            }
        }
    });
    sections
}

/// A button on the page; `None` when the view has nothing more to do.
pub(crate) fn apply(key: SettingKey, change: Change, app: &mut AppContext) -> Option<Effect> {
    let (session, true) = crate::settings_account::account(app)? else {
        return None;
    };
    match press(key, change)? {
        Ok(effect) => Some(effect),
        Err(command) => {
            session.send(command);
            None
        }
    }
}

/// Saves a field's new text (on Enter, or when it loses the focus), unless it is wrong: then
/// the row says why.
pub(crate) fn set_text(key: SettingKey, text: &str, app: &mut AppContext) {
    let Some((session, true)) = crate::settings_account::account(app) else {
        return;
    };
    let Some(store) = session.store().and_then(|store| store.read().ok()) else {
        return;
    };
    let patch = text_patch(key, text, &store);
    drop(store);
    match patch {
        Ok(Some(patch)) => {
            set_notice(None);
            session.send(Command::PatchProfile(patch));
        }
        Ok(None) => set_notice(None),
        Err(problem) => set_notice(Some((key, problem))),
    }
}

/// The email form's texts: the patch is sent, or the form says what's wrong.
pub(crate) fn submit_email(texts: &[String], app: &AppContext) -> Result<(), String> {
    let (session, ready) =
        crate::settings_account::account(app).ok_or_else(|| "Not signed in.".to_owned())?;
    if !ready {
        return Err("Offline: it can't be saved now.".to_owned());
    }
    let store = session
        .store()
        .and_then(|store| store.read().ok())
        .ok_or_else(|| "Not signed in.".to_owned())?;
    let (email, password) = match texts {
        [email, password] => (email, password),
        _ => return Err("Enter the email and your password.".to_owned()),
    };
    let patch = email_patch(email, password, &store)?;
    drop(store);
    session.send(Command::PatchProfile(patch));
    Ok(())
}

/// The login provider's name, for "Set by …" (empty: a password account).
fn provider(me: &User) -> &str {
    match me.auth_service.as_str() {
        "" | "email" => "",
        "ldap" => "AD/LDAP",
        "saml" => "SAML",
        "gitlab" => "GitLab",
        "google" => "Google",
        "office365" => "Microsoft Entra ID",
        "openid" => "OpenID Connect",
        other => other,
    }
}

/// Whether the login provider sets `attribute` ("FirstName", "Picture", …).
fn set_by_provider(me: &User, store: &Store, attribute: &str) -> bool {
    let prefix = match me.auth_service.as_str() {
        "ldap" => "Ldap",
        "saml" => "Saml",
        _ => return false,
    };
    store
        .config
        .get(&format!("{prefix}{attribute}AttributeSet"))
        == Some("true")
}

fn text_row(
    key: SettingKey,
    label: &'static str,
    description: &str,
    value: &str,
    locked: Option<&str>,
) -> Row {
    Row {
        key,
        label: label.into(),
        description: match locked {
            Some(provider) => format!("Set by {provider}; it can't be changed here."),
            None => description.to_owned(),
        },
        control: Control::Text {
            value: value.to_owned(),
            placeholder: "",
        },
        enabled: locked.is_none(),
        chat: None,
    }
}

pub(crate) fn profile_sections(store: &Store) -> Vec<Section> {
    let Some(me) = store.users.get(&store.me) else {
        return Vec::new();
    };
    let provider = provider(me);
    let locked = |attribute: &str| set_by_provider(me, store, attribute).then_some(provider);
    let sso = !provider.is_empty();
    let directory = matches!(me.auth_service.as_str(), "ldap" | "saml");
    let custom_picture = me.last_picture_update > 0;
    let picture_locked = locked("Picture");
    vec![
        Section {
            title: "Name",
            rows: vec![
                text_row(
                    SettingKey::FirstName,
                    "First name",
                    "Shown with your last name, as your teammates' display setting says.",
                    &me.first_name,
                    locked("FirstName"),
                ),
                text_row(
                    SettingKey::LastName,
                    "Last name",
                    "",
                    &me.last_name,
                    locked("LastName"),
                ),
                text_row(
                    SettingKey::Nickname,
                    "Nickname",
                    "Shown instead of your name where the display setting asks for nicknames.",
                    &me.nickname,
                    locked("Nickname"),
                ),
                text_row(
                    SettingKey::Position,
                    "Position",
                    "Your role or job title, shown in your profile popover.",
                    &me.position,
                    locked("Position"),
                ),
            ],
        },
        Section {
            title: "Login",
            rows: vec![
                text_row(
                    SettingKey::Username,
                    "Username",
                    "How others mention you (@username). Letters, digits, '.', '-' and '_'; it \
                     starts with a letter.",
                    &me.username,
                    directory.then_some(provider),
                ),
                Row {
                    key: SettingKey::Email,
                    label: "Email".into(),
                    description: if sso {
                        format!("You sign in with {provider}; the email can't be changed here.")
                    } else {
                        "Where Mattermost sends your notifications by email. Changing it asks \
                         for your password."
                            .to_owned()
                    },
                    control: Control::Button {
                        value: me.email.clone(),
                        label: "Change\u{2026}",
                    },
                    enabled: !sso,
                    chat: None,
                },
            ],
        },
        Section {
            title: "Picture",
            rows: vec![
                Row {
                    key: SettingKey::ProfilePicture,
                    label: "Profile picture".into(),
                    description: match picture_locked {
                        Some(provider) => format!("Set by {provider}; it can't be changed here."),
                        None => "A JPEG, PNG or BMP image, shown beside your messages.".to_owned(),
                    },
                    control: Control::Button {
                        value: if custom_picture {
                            "Your picture".to_owned()
                        } else {
                            "Your initials".to_owned()
                        },
                        label: "Choose image\u{2026}",
                    },
                    enabled: picture_locked.is_none(),
                    chat: None,
                },
                Row {
                    key: SettingKey::RemovePicture,
                    label: "Use your initials".into(),
                    description: "Removes your picture: your initials show instead.".to_owned(),
                    control: Control::Button {
                        value: String::new(),
                        label: "Remove",
                    },
                    enabled: custom_picture && picture_locked.is_none(),
                    chat: None,
                },
            ],
        },
    ]
}

pub(crate) fn is_profile_key(key: SettingKey) -> bool {
    TEXT_KEYS.contains(&key)
        || matches!(
            key,
            SettingKey::Email | SettingKey::ProfilePicture | SettingKey::RemovePicture
        )
}

/// A button on the page: what the view does next, or the command to send.
pub(crate) fn press(key: SettingKey, change: Change) -> Option<Result<Effect, Command>> {
    match (key, change) {
        (SettingKey::Email, Change::Press) => Some(Ok(Effect::ChangeEmail)),
        (SettingKey::ProfilePicture, Change::Press) => Some(Ok(Effect::ChooseProfileImage)),
        (SettingKey::RemovePicture, Change::Press) => Some(Err(Command::RemoveProfileImage)),
        _ => None,
    }
}

/// The patch a field's new text makes, or why it isn't saved. `Ok(None)`: nothing changed.
pub(crate) fn text_patch(
    key: SettingKey,
    text: &str,
    store: &Store,
) -> Result<Option<serde_json::Value>, String> {
    let Some(me) = store.users.get(&store.me) else {
        return Ok(None);
    };
    let text = text.trim();
    let (field, current, max) = match key {
        SettingKey::FirstName => ("first_name", &me.first_name, MAX_NAME),
        SettingKey::LastName => ("last_name", &me.last_name, MAX_NAME),
        SettingKey::Nickname => ("nickname", &me.nickname, MAX_NAME),
        SettingKey::Position => ("position", &me.position, MAX_POSITION),
        SettingKey::Username => ("username", &me.username, MAX_NAME),
        _ => return Ok(None),
    };
    if text == current {
        return Ok(None);
    }
    if text.chars().count() > max {
        return Err(format!("At most {max} characters."));
    }
    if key == SettingKey::Username {
        let text = text.to_lowercase();
        if let Some(problem) = username_problem(&text) {
            return Err(problem.to_owned());
        }
        if text == *current {
            return Ok(None);
        }
        return Ok(Some(serde_json::json!({ "username": text })));
    }
    Ok(Some(serde_json::json!({ field: text })))
}

/// What's wrong with a username, by the webapp's rules (`user_settings_general`), stricter
/// than the server's (`model.IsValidUsername`): 3 to 22 characters, lower-case letters,
/// digits, '.', '-' and '_', starting with a letter.
pub(crate) fn username_problem(name: &str) -> Option<&'static str> {
    let count = name.chars().count();
    if !(3..=22).contains(&count) {
        return Some("A username has 3 to 22 characters.");
    }
    if !name.starts_with(|c: char| c.is_ascii_lowercase()) {
        return Some("A username starts with a letter.");
    }
    if !name
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '-' | '_'))
    {
        return Some("A username has only letters, digits, '.', '-' and '_'.");
    }
    None
}

/// The patch for a new email, or what's wrong with the form.
pub(crate) fn email_patch(
    email: &str,
    password: &str,
    store: &Store,
) -> Result<serde_json::Value, String> {
    let email = email.trim();
    let at = email.find('@');
    if email.is_empty() || at.is_none_or(|at| at == 0 || at + 1 == email.len()) {
        return Err("Enter a valid email address.".to_owned());
    }
    if store
        .users
        .get(&store.me)
        .is_some_and(|me| me.email.eq_ignore_ascii_case(email))
    {
        return Err("That is your email already.".to_owned());
    }
    if password.is_empty() {
        return Err("Enter your current password.".to_owned());
    }
    Ok(serde_json::json!({ "email": email, "password": password }))
}

#[cfg(test)]
#[path = "settings_profile_tests.rs"]
mod tests;
