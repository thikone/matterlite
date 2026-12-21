// SPDX-License-Identifier: AGPL-3.0-only

use serde_json::json;

use super::*;

fn store(me: User, config: serde_json::Value) -> Store {
    let mut store = Store::new(me);
    store.set_config(serde_json::from_value(config).unwrap());
    store
}

fn alice() -> User {
    User {
        id: "me".into(),
        username: "alice".into(),
        email: "alice@example.com".into(),
        first_name: "Alice".into(),
        last_name: "Liddell".into(),
        ..User::default()
    }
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
fn the_page_shows_the_profile() {
    let store = store(alice(), json!({}));
    let sections = profile_sections(&store);
    assert_eq!(
        sections
            .iter()
            .map(|section| section.title)
            .collect::<Vec<_>>(),
        ["Name", "Login", "Picture"]
    );
    assert_eq!(
        row(&sections, SettingKey::FirstName).control,
        Control::Text {
            value: "Alice".to_owned(),
            placeholder: ""
        }
    );
    let email = row(&sections, SettingKey::Email);
    assert!(email.enabled);
    assert!(matches!(email.control, Control::Button { value, .. } if value == "alice@example.com"));
    // No picture of my own: nothing to remove.
    assert!(!row(&sections, SettingKey::RemovePicture).enabled);
    assert!(matches!(
        row(&sections, SettingKey::ProfilePicture).control,
        Control::Button { value, .. } if value == "Your initials"
    ));
}

#[test]
fn what_the_login_provider_sets_is_locked() {
    let me = User {
        auth_service: "ldap".into(),
        last_picture_update: 1_700_000_000_000,
        ..alice()
    };
    let store = store(
        me,
        json!({"LdapFirstNameAttributeSet": "true", "LdapPictureAttributeSet": "false"}),
    );
    let sections = profile_sections(&store);
    let first = row(&sections, SettingKey::FirstName);
    assert!(!first.enabled);
    assert_eq!(
        first.description,
        "Set by AD/LDAP; it can't be changed here."
    );
    assert!(row(&sections, SettingKey::LastName).enabled);
    assert!(!row(&sections, SettingKey::Username).enabled);
    assert!(!row(&sections, SettingKey::Email).enabled);
    // The picture is mine to change, and there is one to remove.
    assert!(row(&sections, SettingKey::ProfilePicture).enabled);
    assert!(row(&sections, SettingKey::RemovePicture).enabled);

    // Another single sign-on: only the email is locked.
    let gitlab = store_with_service("gitlab");
    let sections = profile_sections(&gitlab);
    assert!(row(&sections, SettingKey::Username).enabled);
    assert!(!row(&sections, SettingKey::Email).enabled);
}

fn store_with_service(service: &str) -> Store {
    store(
        User {
            auth_service: service.into(),
            ..alice()
        },
        json!({}),
    )
}

#[test]
fn a_changed_field_is_patched_alone() {
    let store = store(alice(), json!({}));
    assert_eq!(
        text_patch(SettingKey::FirstName, " Alice ", &store),
        Ok(None)
    );
    assert_eq!(
        text_patch(SettingKey::Nickname, "Al", &store),
        Ok(Some(json!({"nickname": "Al"})))
    );
    assert_eq!(
        text_patch(SettingKey::LastName, "", &store),
        Ok(Some(json!({"last_name": ""})))
    );
    assert!(text_patch(SettingKey::Position, &"x".repeat(129), &store).is_err());
    assert!(text_patch(SettingKey::Position, &"x".repeat(128), &store).is_ok());
    // Usernames are lower case.
    assert_eq!(
        text_patch(SettingKey::Username, "Alice.L", &store),
        Ok(Some(json!({"username": "alice.l"})))
    );
    assert_eq!(text_patch(SettingKey::Username, "ALICE", &store), Ok(None));
}

#[test]
fn usernames_follow_the_webapp_rules() {
    assert_eq!(username_problem("alice"), None);
    assert_eq!(username_problem("a.b-c_9"), None);
    assert!(username_problem("al").is_some());
    assert!(username_problem(&"a".repeat(23)).is_some());
    assert!(username_problem("9lives").is_some());
    assert!(username_problem("al ice").is_some());
    assert!(username_problem("élise").is_some());
}

#[test]
fn an_email_change_carries_the_password() {
    let store = store(alice(), json!({}));
    assert_eq!(
        email_patch(" new@example.com ", "secret", &store),
        Ok(json!({"email": "new@example.com", "password": "secret"}))
    );
    assert!(email_patch("new@example.com", "", &store).is_err());
    assert!(email_patch("not-an-email", "secret", &store).is_err());
    assert!(email_patch("@example.com", "secret", &store).is_err());
    assert!(email_patch("ALICE@example.com", "secret", &store).is_err());
}

#[test]
fn the_buttons_ask_the_view_or_the_engine() {
    assert!(matches!(
        press(SettingKey::Email, Change::Press),
        Some(Ok(Effect::ChangeEmail))
    ));
    assert!(matches!(
        press(SettingKey::ProfilePicture, Change::Press),
        Some(Ok(Effect::ChooseProfileImage))
    ));
    assert!(matches!(
        press(SettingKey::RemovePicture, Change::Press),
        Some(Err(Command::RemoveProfileImage))
    ));
    assert!(press(SettingKey::FirstName, Change::Press).is_none());
}
