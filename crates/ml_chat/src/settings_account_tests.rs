// SPDX-License-Identifier: AGPL-3.0-only

use mm_model::User;
use serde_json::json;

use super::*;

fn store(config: serde_json::Value, preferences: &[(&str, &str, &str)]) -> Store {
    let mut store = Store::new(User {
        id: "me".into(),
        username: "me".into(),
        ..User::default()
    });
    store.set_config(serde_json::from_value(config).unwrap());
    store.set_preferences(
        preferences
            .iter()
            .map(|(category, name, value)| Preference {
                user_id: "me".into(),
                category: (*category).to_owned(),
                name: (*name).to_owned(),
                value: (*value).to_owned(),
            })
            .collect(),
    );
    store
}

fn keys(sections: &[Section]) -> Vec<SettingKey> {
    sections
        .iter()
        .flat_map(|section| section.rows.iter().map(|row| row.key))
        .collect()
}

fn control(sections: &[Section], key: SettingKey) -> Control {
    sections
        .iter()
        .flat_map(|section| &section.rows)
        .find(|row| row.key == key)
        .unwrap_or_else(|| panic!("no {key:?}"))
        .control
        .clone()
}

/// The (category, name, value) a change saves.
fn saved(key: SettingKey, change: Change, store: &Store) -> Vec<(String, String, String)> {
    preferences_for(key, change, store)
        .unwrap()
        .into_iter()
        .map(|p| (p.category, p.name, p.value))
        .collect()
}

fn pref(category: &str, name: &str, value: &str) -> (String, String, String) {
    (category.to_owned(), name.to_owned(), value.to_owned())
}

#[test]
fn the_display_page_shows_what_the_server_allows() {
    // Threads and link previews only where the server has them.
    let plain = store(json!({}), &[]);
    assert_eq!(
        keys(&display_sections(&plain)),
        [
            SettingKey::Clock,
            SettingKey::TeammateNames,
            SettingKey::ImagePreviews
        ]
    );
    let full = store(
        json!({"CollapsedThreads": "default_on", "EnableLinkPreviews": "true",
               "TeammateNameDisplay": "full_name"}),
        &[("display_settings", "use_military_time", "true")],
    );
    let sections = display_sections(&full);
    assert_eq!(
        keys(&sections),
        [
            SettingKey::ThreadedDiscussions,
            SettingKey::Clock,
            SettingKey::TeammateNames,
            SettingKey::LinkPreviews,
            SettingKey::ImagePreviews
        ]
    );
    assert_eq!(
        control(&sections, SettingKey::ThreadedDiscussions),
        Control::Toggle(true),
        "on by the server's default"
    );
    assert_eq!(
        control(&sections, SettingKey::LinkPreviews),
        Control::Toggle(true)
    );
    let Control::Choice { selected, .. } = control(&sections, SettingKey::Clock) else {
        panic!("a choice");
    };
    assert_eq!(selected, 1, "24-hour");
    let Control::Choice { selected, .. } = control(&sections, SettingKey::TeammateNames) else {
        panic!("a choice");
    };
    assert_eq!(selected, 2, "the server's full name");
}

#[test]
fn changes_save_the_webapps_preferences() {
    let store = store(json!({"CollapsedThreads": "default_off"}), &[]);
    assert_eq!(
        saved(SettingKey::ThreadedDiscussions, Change::Toggle, &store),
        [pref("display_settings", "collapsed_reply_threads", "on")]
    );
    assert_eq!(
        saved(SettingKey::Clock, Change::Choose(1), &store),
        [pref("display_settings", "use_military_time", "true")]
    );
    assert_eq!(
        saved(SettingKey::TeammateNames, Change::Choose(1), &store),
        [pref(
            "display_settings",
            "name_format",
            "nickname_full_name"
        )]
    );
    assert_eq!(
        saved(SettingKey::LinkPreviews, Change::Toggle, &store),
        [pref("display_settings", "link_previews", "false")]
    );
    assert_eq!(
        saved(SettingKey::ImagePreviews, Change::Choose(1), &store),
        [pref("display_settings", "collapse_previews", "true")]
    );
    assert_eq!(
        saved(SettingKey::GroupUnreads, Change::Toggle, &store),
        [pref("sidebar_settings", "show_unread_section", "true")]
    );
    assert_eq!(
        saved(SettingKey::DirectMessages, Change::Choose(0), &store),
        [pref("sidebar_settings", "limit_visible_dms_gms", "10")]
    );
    // Ctrl+Enter is two preferences, as in the webapp.
    assert_eq!(
        saved(SettingKey::CtrlEnter, Change::Choose(2), &store),
        [
            pref("advanced_settings", "send_on_ctrl_enter", "false"),
            pref("advanced_settings", "code_block_ctrl_enter", "false"),
        ]
    );
    assert_eq!(
        saved(SettingKey::JoinLeave, Change::Toggle, &store),
        [pref("advanced_settings", "join_leave", "false")],
        "on unless the server says otherwise"
    );
    assert!(preferences_for(SettingKey::VimMode, Change::Toggle, &store).is_none());
}

#[test]
fn sidebar_and_advanced_read_back_what_is_saved() {
    let store = store(
        json!({"EnableJoinLeaveMessageByDefault": "true"}),
        &[
            ("sidebar_settings", "limit_visible_dms_gms", "25"),
            ("advanced_settings", "code_block_ctrl_enter", "false"),
        ],
    );
    // A limit the webapp doesn't offer (25) is offered too.
    assert_eq!(
        control(&sidebar_sections(&store), SettingKey::DirectMessages),
        Control::Choice {
            options: ["10", "15", "20", "25", "40"].map(str::to_owned).to_vec(),
            selected: 3,
        }
    );
    let advanced = advanced_sections(&store);
    let Control::Choice { selected, .. } = control(&advanced, SettingKey::CtrlEnter) else {
        panic!("a choice");
    };
    assert_eq!(selected, 2, "off");
    assert_eq!(
        control(&advanced, SettingKey::JoinLeave),
        Control::Toggle(true),
        "the server's default"
    );
}

#[test]
fn a_locked_name_format_is_shown_but_not_offered() {
    let mut store = store(
        json!({"LockTeammateNameDisplay": "true", "TeammateNameDisplay": "full_name"}),
        &[("display_settings", "name_format", "username")],
    );
    store.set_license(serde_json::from_value(json!({"LockTeammateNameDisplay": "true"})).unwrap());
    let row = display_sections(&store)
        .into_iter()
        .flat_map(|section| section.rows)
        .find(|row| row.key == SettingKey::TeammateNames)
        .unwrap();
    assert!(!row.enabled);
    let Control::Choice { selected, .. } = row.control else {
        panic!("a choice");
    };
    assert_eq!(selected, 2, "the server's");
}
