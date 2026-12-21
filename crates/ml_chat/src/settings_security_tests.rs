// SPDX-License-Identifier: AGPL-3.0-only

use std::collections::HashMap;

use serde_json::json;

use super::*;

fn store(me: User, config: serde_json::Value) -> Store {
    let mut store = Store::new(me);
    store.set_config(serde_json::from_value(config).unwrap());
    store
}

fn me() -> User {
    User {
        id: "me".into(),
        username: "tester".into(),
        ..User::default()
    }
}

fn session(id: &str, props: &[(&str, &str)]) -> UserSession {
    UserSession {
        id: id.to_owned(),
        last_activity_at: 1_766_000_000_000,
        create_at: 1_765_000_000_000,
        props: props
            .iter()
            .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
            .collect::<HashMap<_, _>>(),
        ..UserSession::default()
    }
}

fn loaded() -> Security {
    Security {
        sessions: Some(vec![
            session("s1", &[("browser", "Chrome/120.0"), ("os", "Windows 10")]),
            session("s2", &[("platform", "Linux")]),
        ]),
        tokens: Some(Some(vec![UserAccessToken {
            id: "t1".into(),
            description: "CI".into(),
            is_active: true,
        }])),
        ..Security::default()
    }
}

fn keys(sections: &[Section]) -> Vec<SettingKey> {
    sections
        .iter()
        .flat_map(|section| section.rows.iter().map(|row| row.key))
        .collect()
}

fn row(sections: &[Section], key: SettingKey) -> Row {
    sections
        .iter()
        .flat_map(|section| &section.rows)
        .find(|row| row.key == key)
        .unwrap_or_else(|| panic!("no {key:?}"))
        .clone()
}

#[test]
fn the_page_lists_the_password_tokens_and_sessions() {
    let store = store(me(), json!({"EnableMultifactorAuthentication": "false"}));
    let sections = security_sections(&store, Some(&loaded()));
    assert_eq!(
        keys(&sections),
        [
            SettingKey::Password,
            SettingKey::CreateToken,
            SettingKey::AccessToken(0),
            SettingKey::UserSession(0),
            SettingKey::UserSession(1),
        ]
    );
    assert_eq!(row(&sections, SettingKey::AccessToken(0)).label, "CI");
    assert_eq!(
        row(&sections, SettingKey::UserSession(0)).label,
        "Chrome on Windows 10"
    );
    assert_eq!(row(&sections, SettingKey::UserSession(1)).label, "Linux");
    // Not listed yet: "Loading…" rows.
    let sections = security_sections(&store, None);
    assert!(matches!(
        row(&sections, SettingKey::CreateToken).control,
        Control::Info(text) if text.starts_with("Loading")
    ));
    // Tokens not allowed: said so, nothing to create.
    let security = Security {
        tokens: Some(None),
        ..loaded()
    };
    let sections = security_sections(&store, Some(&security));
    let tokens = row(&sections, SettingKey::CreateToken);
    assert!(matches!(tokens.control, Control::Info(_)));
    assert!(tokens.description.starts_with("Not allowed"));
}

#[test]
fn mfa_shows_where_the_server_has_it() {
    let on = json!({"EnableMultifactorAuthentication": "true"});
    let sections = security_sections(&store(me(), on.clone()), Some(&loaded()));
    assert!(matches!(
        row(&sections, SettingKey::Mfa).control,
        Control::Button { value, label } if value == "Off" && label.starts_with("Set up")
    ));
    let active = User {
        mfa_active: true,
        ..me()
    };
    let sections = security_sections(&store(active.clone(), on), Some(&loaded()));
    let mfa = row(&sections, SettingKey::Mfa);
    assert!(mfa.enabled);
    assert!(matches!(mfa.control, Control::Button { label, .. } if label == "Turn off"));
    // Required by the server: can't be turned off.
    let enforced = json!({"EnableMultifactorAuthentication": "true",
                          "EnforceMultifactorAuthentication": "true"});
    let sections = security_sections(&store(active, enforced), Some(&loaded()));
    assert!(!row(&sections, SettingKey::Mfa).enabled);
    // Single sign-on (not AD/LDAP): no MFA here, and the password is the provider's.
    let gitlab = User {
        auth_service: "gitlab".into(),
        ..me()
    };
    let sections = security_sections(
        &store(gitlab, json!({"EnableMultifactorAuthentication": "true"})),
        Some(&loaded()),
    );
    assert!(!keys(&sections).contains(&SettingKey::Mfa));
    assert!(!row(&sections, SettingKey::Password).enabled);
}

#[test]
fn the_password_rules_are_the_servers() {
    let store = store(
        me(),
        json!({"PasswordMinimumLength": "10", "PasswordRequireUppercase": "true",
               "PasswordRequireNumber": "true"}),
    );
    assert_eq!(
        password_rules(&store),
        "At least 10 characters, with an upper-case letter and a number."
    );
    let texts = |current: &str, new: &str, again: &str| {
        [current.to_owned(), new.to_owned(), again.to_owned()]
    };
    assert!(password_command(&texts("", "Abcdefghi1", "Abcdefghi1"), &store).is_err());
    assert_eq!(
        password_command(&texts("old", "Abcdefghi1", "Abcdefghi2"), &store).unwrap_err(),
        "The new passwords don't match."
    );
    assert!(password_command(&texts("old", "Short1", "Short1"), &store).is_err());
    assert!(matches!(
        password_command(&texts("old", "Abcdefghi1", "Abcdefghi1"), &store),
        Ok(Command::ChangePassword { current, new }) if current == "old" && new == "Abcdefghi1"
    ));
}

#[test]
fn the_forms_check_their_texts() {
    assert!(matches!(
        mfa_command(&["123 456".to_owned()]),
        Ok(Command::SetMfa { activate: true, code }) if code == "123456"
    ));
    assert!(mfa_command(&["12345".to_owned()]).is_err());
    assert!(mfa_command(&["abcdef".to_owned()]).is_err());
    assert!(matches!(
        token_command(&[" CI bot ".to_owned()]),
        Ok(Command::CreateAccessToken(description)) if description == "CI bot"
    ));
    assert!(token_command(&["  ".to_owned()]).is_err());
}

#[test]
fn signing_out_and_revoking_ask_first_and_name_the_right_one() {
    let security = loaded();
    assert_eq!(
        confirm_label(SettingKey::UserSession(1)).as_deref(),
        Some("Sign it out")
    );
    assert!(matches!(
        confirmed_command(SettingKey::UserSession(1), &security),
        Some(Command::RevokeSession(id)) if id == "s2"
    ));
    assert!(matches!(
        confirmed_command(SettingKey::AccessToken(0), &security),
        Some(Command::RevokeAccessToken(id)) if id == "t1"
    ));
    assert!(matches!(
        confirmed_command(SettingKey::Mfa, &security),
        Some(Command::SetMfa {
            activate: false,
            ..
        })
    ));
    // A row that has gone: nothing.
    assert!(confirmed_command(SettingKey::UserSession(7), &security).is_none());
}

#[test]
fn sessions_are_named_by_their_browser_and_system() {
    assert_eq!(
        session_name(&session(
            "a",
            &[("browser", "MatterLite/0.1"), ("platform", "Windows")]
        )),
        "MatterLite on Windows"
    );
    let mut mobile = session("b", &[]);
    mobile.device_id = "apple_rn:x".into();
    assert_eq!(session_name(&mobile), "Mobile app");
    assert_eq!(session_name(&session("c", &[])), "Unknown device");
    // What MatterLite's own sessions look like on the server.
    assert_eq!(
        session_name(&session(
            "d",
            &[
                ("browser", "Unknown/0.0"),
                ("os", "Windows 10"),
                ("platform", "Windows")
            ]
        )),
        "Windows 10"
    );
    assert_eq!(
        session_name(&session(
            "e",
            &[
                ("browser", "Unknown/0.0"),
                ("os", ""),
                ("platform", "Unknown")
            ]
        )),
        "Unknown device"
    );
}
