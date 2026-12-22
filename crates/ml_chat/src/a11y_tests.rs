// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

#[test]
fn a_message_is_read_with_its_author_and_cut_when_long() {
    assert_eq!(
        message("bob", "Hi  there\nAlice", None),
        "bob: Hi there Alice"
    );
    assert_eq!(
        message("bob", "ship it", Some("Dev")),
        "bob in Dev: ship it"
    );
    let long = "word ".repeat(100);
    let read = message("bob", &long, None);
    assert!(read.ends_with('…'), "{read}");
    assert_eq!(read.chars().count(), "bob: ".len() + MAX_MESSAGE + 1);
}

#[test]
fn a_chat_is_read_with_its_kind() {
    let store = Store::new(mm_model::User {
        id: "me".into(),
        username: "me".into(),
        ..Default::default()
    });
    assert_eq!(chat(&store, &"nope".into()), "A chat, chat");
}

fn row(control: Control) -> Row {
    Row {
        key: crate::settings_pages::SettingKey::VimMode,
        label: "Vim mode".into(),
        description: String::new(),
        control,
        enabled: true,
        chat: None,
    }
}

#[test]
fn a_changed_setting_is_read_with_its_new_value() {
    assert_eq!(
        setting(&row(Control::Toggle(false)), Change::Toggle).as_deref(),
        Some("Vim mode, on")
    );
    assert_eq!(
        setting(&row(Control::Toggle(true)), Change::Toggle).as_deref(),
        Some("Vim mode, off")
    );
    let choice = row(Control::Choice {
        options: vec!["Light".into(), "Dark".into()],
        selected: 0,
    });
    assert_eq!(
        setting(&choice, Change::Choose(1)).as_deref(),
        Some("Vim mode, Dark")
    );
    assert_eq!(setting(&choice, Change::Choose(5)), None);
    let number = row(Control::Number {
        value: 10,
        min: 5,
        max: 12,
        step: 5,
    });
    assert_eq!(
        setting(&number, Change::Step(true)).as_deref(),
        Some("Vim mode, 12")
    );
    assert_eq!(
        setting(&number, Change::Step(false)).as_deref(),
        Some("Vim mode, 5")
    );
    assert_eq!(
        setting(&row(Control::Info("x".into())), Change::Press),
        None
    );
}
