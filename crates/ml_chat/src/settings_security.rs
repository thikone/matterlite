// SPDX-License-Identifier: AGPL-3.0-only

//! The Security page of the Mattermost account (M9 step 7d), the webapp's Security settings:
//! the password, multi-factor authentication, personal access tokens and the signed-in
//! sessions. Its lists come from the engine (`Command::LoadSecurity`) and are kept by
//! [`Session::security`]; the changes that need more than a press open a form
//! (`account_form.rs`), and signing out or revoking asks first.

use mm_model::{User, UserAccessToken, UserSession};
use mm_store::Store;
use mm_sync::Command;
use warpui::{AppContext, SingletonEntity as _};

use crate::Session;
use crate::session::Security;
use crate::settings_pages::{Change, Control, Effect, Row, Section, SettingKey, SettingsPage};

/// At most this many tokens and sessions are listed (each has a row of its own).
pub const MAX_ROWS: usize = 40;

pub(crate) fn security_page(app: &AppContext) -> Vec<Section> {
    let security = app
        .has_singleton_model::<Session>()
        .then(|| Session::as_ref(app).security().cloned())
        .flatten();
    crate::settings_account::page(SettingsPage::Security, app, |store| {
        security_sections(store, security.as_ref())
    })
}

/// The login provider's name (empty: a password account).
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

/// The server's password rules, as the webapp says them.
pub(crate) fn password_rules(store: &Store) -> String {
    let min = store
        .config
        .get("PasswordMinimumLength")
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(8);
    let mut needs = Vec::new();
    for (key, what) in [
        ("PasswordRequireLowercase", "a lower-case letter"),
        ("PasswordRequireUppercase", "an upper-case letter"),
        ("PasswordRequireNumber", "a number"),
        ("PasswordRequireSymbol", "a symbol"),
    ] {
        if store.config.get(key) == Some("true") {
            needs.push(what);
        }
    }
    let mut rules = format!("At least {min} characters");
    match needs.as_slice() {
        [] => {}
        [one] => rules.push_str(&format!(", with {one}")),
        [rest @ .., last] => rules.push_str(&format!(", with {} and {last}", rest.join(", "))),
    }
    rules.push('.');
    rules
}

fn button_row(
    key: SettingKey,
    label: impl Into<std::borrow::Cow<'static, str>>,
    description: String,
    value: String,
    button: &'static str,
    enabled: bool,
) -> Row {
    Row {
        key,
        label: label.into(),
        description,
        control: Control::Button {
            value,
            label: button,
        },
        enabled,
        chat: None,
    }
}

fn info_row(key: SettingKey, label: &'static str, description: &str, text: String) -> Row {
    Row {
        key,
        label: label.into(),
        description: description.to_owned(),
        control: Control::Info(text),
        enabled: true,
        chat: None,
    }
}

/// "12 Dec 2026, 09:41" in local time.
fn when(millis: i64) -> String {
    use chrono::TimeZone as _;
    chrono::Local
        .timestamp_millis_opt(millis)
        .single()
        .map_or_else(String::new, |time| {
            time.format("%-d %b %Y, %H:%M").to_string()
        })
}

/// "Chrome on Windows 10", "MatterLite on Linux", a mobile app's platform…
pub(crate) fn session_name(session: &UserSession) -> String {
    // The server says "Unknown" (and "Unknown/0.0") for what it can't tell, MatterLite
    // among them.
    let prop = |key: &str| {
        session
            .props
            .get(key)
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty() && !value.starts_with("Unknown"))
    };
    let browser = prop("browser").map(|browser| {
        // "Chrome/120.0" → "Chrome"
        browser.split('/').next().unwrap_or(&browser).to_owned()
    });
    let os = prop("os").or_else(|| prop("platform"));
    let mobile = !session.device_id.is_empty() || prop("is_mobile").as_deref() == Some("true");
    match (browser, os) {
        (Some(browser), Some(os)) => format!("{browser} on {os}"),
        (Some(browser), None) => browser,
        (None, Some(os)) => os,
        (None, None) if mobile => "Mobile app".to_owned(),
        (None, None) => "Unknown device".to_owned(),
    }
}

pub(crate) fn security_sections(store: &Store, security: Option<&Security>) -> Vec<Section> {
    let Some(me) = store.users.get(&store.me) else {
        return Vec::new();
    };
    let provider = provider(me);
    let mut sections = Vec::new();
    if let Some(notice) = security.and_then(|security| security.notice.clone()) {
        sections.push(Section {
            title: "Done",
            rows: vec![info_row(
                SettingKey::SecurityNotice,
                "Last change",
                "",
                notice,
            )],
        });
    }

    sections.push(Section {
        title: "Password",
        rows: vec![if provider.is_empty() {
            button_row(
                SettingKey::Password,
                "Password",
                format!(
                    "{} Changing it signs out your other sessions if the server says so.",
                    password_rules(store)
                ),
                String::new(),
                "Change\u{2026}",
                true,
            )
        } else {
            button_row(
                SettingKey::Password,
                "Password",
                format!("You sign in with {provider}; change the password there."),
                String::new(),
                "Change\u{2026}",
                false,
            )
        }],
    });

    // MFA is for password and AD/LDAP accounts (the webapp's rule).
    if store.config.get("EnableMultifactorAuthentication") == Some("true")
        && matches!(me.auth_service.as_str(), "" | "email" | "ldap")
    {
        let enforced = store.config.get("EnforceMultifactorAuthentication") == Some("true");
        let row = if me.mfa_active {
            button_row(
                SettingKey::Mfa,
                "Multi-factor authentication",
                if enforced {
                    "On. The server requires it, so it can't be turned off.".to_owned()
                } else {
                    "On: signing in asks for a code from your authenticator app.".to_owned()
                },
                "On".to_owned(),
                "Turn off",
                !enforced,
            )
        } else {
            button_row(
                SettingKey::Mfa,
                "Multi-factor authentication",
                "Off. With it on, signing in also asks for a code from an authenticator app \
                 on your phone."
                    .to_owned(),
                "Off".to_owned(),
                "Set up\u{2026}",
                true,
            )
        };
        sections.push(Section {
            title: "Multi-factor authentication",
            rows: vec![row],
        });
    }

    let mut token_rows = Vec::new();
    match security.and_then(|security| security.tokens.as_ref()) {
        None => token_rows.push(info_row(
            SettingKey::CreateToken,
            "Personal access tokens",
            "",
            "Loading\u{2026}".to_owned(),
        )),
        Some(None) => token_rows.push(info_row(
            SettingKey::CreateToken,
            "Personal access tokens",
            "Not allowed on this server, or not for your account.",
            String::new(),
        )),
        Some(Some(tokens)) => {
            token_rows.push(button_row(
                SettingKey::CreateToken,
                "New token",
                "A token signs a script or a bot in as you, without your password. It is \
                 shown once, when it is made."
                    .to_owned(),
                String::new(),
                "Create\u{2026}",
                true,
            ));
            for (index, token) in tokens.iter().take(MAX_ROWS).enumerate() {
                token_rows.push(token_row(index, token));
            }
        }
    }
    sections.push(Section {
        title: "Personal access tokens",
        rows: token_rows,
    });

    let session_rows = match security.and_then(|security| security.sessions.as_ref()) {
        None => vec![info_row(
            SettingKey::UserSession(0),
            "Sessions",
            "",
            "Loading\u{2026}".to_owned(),
        )],
        Some(sessions) => sessions
            .iter()
            .take(MAX_ROWS)
            .enumerate()
            .map(|(index, session)| {
                button_row(
                    SettingKey::UserSession(index as u8),
                    session_name(session),
                    format!(
                        "Last active {} · signed in {}",
                        when(session.last_activity_at),
                        when(session.create_at)
                    ),
                    String::new(),
                    "Sign out",
                    true,
                )
            })
            .collect(),
    };
    sections.push(Section {
        title: "Sessions",
        rows: session_rows,
    });
    sections
}

fn token_row(index: usize, token: &UserAccessToken) -> Row {
    let name = if token.description.trim().is_empty() {
        "(no description)".to_owned()
    } else {
        token.description.clone()
    };
    button_row(
        SettingKey::AccessToken(index as u8),
        name,
        format!(
            "Token ID {}{}",
            token.id,
            if token.is_active { "" } else { " · disabled" }
        ),
        String::new(),
        "Revoke",
        true,
    )
}

pub(crate) fn is_security_key(key: SettingKey) -> bool {
    matches!(
        key,
        SettingKey::Password
            | SettingKey::Mfa
            | SettingKey::CreateToken
            | SettingKey::AccessToken(_)
            | SettingKey::UserSession(_)
            | SettingKey::SecurityNotice
    )
}

/// A button on the page: what the view does next.
pub(crate) fn apply(key: SettingKey, change: Change, app: &mut AppContext) -> Option<Effect> {
    let (session, true) = crate::settings_account::account(app)? else {
        return None;
    };
    if change != Change::Press {
        return None;
    }
    let mfa_on = session
        .store()
        .and_then(|store| store.read().ok())
        .and_then(|store| store.users.get(&store.me).map(|me| me.mfa_active))
        .unwrap_or(false);
    match key {
        SettingKey::Password => Some(Effect::ChangePassword),
        SettingKey::Mfa if mfa_on => Some(Effect::Confirm(key)),
        SettingKey::Mfa => {
            session.send(Command::GenerateMfa);
            Some(Effect::SetUpMfa)
        }
        SettingKey::CreateToken => Some(Effect::CreateToken),
        SettingKey::AccessToken(_) | SettingKey::UserSession(_) => Some(Effect::Confirm(key)),
        _ => None,
    }
}

/// The confirm button's label for a sign-out, a revoke or turning MFA off.
pub(crate) fn confirm_label(key: SettingKey) -> Option<String> {
    match key {
        SettingKey::Mfa => Some("Turn MFA off".to_owned()),
        SettingKey::AccessToken(_) => Some("Revoke the token".to_owned()),
        SettingKey::UserSession(_) => Some("Sign it out".to_owned()),
        _ => None,
    }
}

/// The command a confirmed change sends.
pub(crate) fn confirmed_command(key: SettingKey, security: &Security) -> Option<Command> {
    match key {
        SettingKey::Mfa => Some(Command::SetMfa {
            activate: false,
            code: String::new(),
        }),
        SettingKey::AccessToken(index) => security
            .tokens
            .as_ref()
            .and_then(Option::as_ref)
            .and_then(|tokens| tokens.get(index as usize))
            .map(|token| Command::RevokeAccessToken(token.id.clone())),
        SettingKey::UserSession(index) => security
            .sessions
            .as_ref()
            .and_then(|sessions| sessions.get(index as usize))
            .map(|session| Command::RevokeSession(session.id.clone())),
        _ => None,
    }
}

pub(crate) fn confirmed(key: SettingKey, app: &mut AppContext) {
    if !is_security_key(key) || !app.has_singleton_model::<Session>() {
        return;
    }
    let session = Session::as_ref(app);
    if let Some(command) = session
        .security()
        .and_then(|security| confirmed_command(key, security))
    {
        session.send(command);
    }
}

/// The password form's texts (current, new, again): the command, or what's wrong.
pub(crate) fn password_command(texts: &[String], store: &Store) -> Result<Command, String> {
    let [current, new, again] = texts else {
        return Err("Fill in the three fields.".to_owned());
    };
    if current.is_empty() {
        return Err("Enter your current password.".to_owned());
    }
    if new.is_empty() {
        return Err("Enter the new password.".to_owned());
    }
    if new != again {
        return Err("The new passwords don't match.".to_owned());
    }
    if new == current {
        return Err("The new password is the one you have.".to_owned());
    }
    let min = store
        .config
        .get("PasswordMinimumLength")
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(8);
    if new.chars().count() < min {
        return Err(password_rules(store));
    }
    Ok(Command::ChangePassword {
        current: current.clone(),
        new: new.clone(),
    })
}

/// The MFA form's code: six digits.
pub(crate) fn mfa_command(texts: &[String]) -> Result<Command, String> {
    let code: String = texts
        .first()
        .map(|code| code.chars().filter(|c| !c.is_whitespace()).collect())
        .unwrap_or_default();
    if code.len() != 6 || !code.chars().all(|c| c.is_ascii_digit()) {
        return Err("Enter the 6-digit code your app shows.".to_owned());
    }
    Ok(Command::SetMfa {
        activate: true,
        code,
    })
}

/// The token form's description.
pub(crate) fn token_command(texts: &[String]) -> Result<Command, String> {
    let description = texts.first().map(|text| text.trim()).unwrap_or_default();
    if description.is_empty() {
        return Err("Describe what the token is for.".to_owned());
    }
    Ok(Command::CreateAccessToken(description.to_owned()))
}

#[cfg(test)]
#[path = "settings_security_tests.rs"]
mod tests;
