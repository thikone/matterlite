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
            SettingKey::AvailabilityOnPosts,
            SettingKey::QuickReactions,
            SettingKey::EmoticonsAsEmoji,
            SettingKey::ImagePreviews,
            SettingKey::AutomaticTimezone,
            SettingKey::ManualTimezone,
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
            SettingKey::AvailabilityOnPosts,
            SettingKey::QuickReactions,
            SettingKey::EmoticonsAsEmoji,
            SettingKey::LinkPreviews,
            SettingKey::ImagePreviews,
            SettingKey::AutomaticTimezone,
            SettingKey::ManualTimezone,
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

/// The store with my notify props set.
fn with_notify_props(mut store: Store, props: &[(&str, &str)]) -> Store {
    let me = store.me.clone();
    let user = std::sync::Arc::make_mut(store.users.get_mut(&me).unwrap());
    user.first_name = "Alice".into();
    user.username = "alice".into();
    user.notify_props = props
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect();
    store
}

fn notify(key: SettingKey, change: Change, store: &Store) -> AccountChange {
    changes_for(key, change, store).unwrap()
}

fn props(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect()
}

#[test]
fn the_notifications_page_follows_the_server() {
    // CRT always on, no email, no automatic replies, no licence.
    let threads = with_notify_props(
        store(json!({"CollapsedThreads": "always_on"}), &[]),
        &[
            ("desktop", "mention"),
            ("mention_keys", "alice,release, outage"),
        ],
    );
    let sections = notifications_sections(&threads);
    assert_eq!(
        keys(&sections),
        [
            SettingKey::DesktopLevel,
            SettingKey::ThreadReplies,
            SettingKey::NotificationSound,
            SettingKey::FirstNameMention,
            SettingKey::UsernameMention,
            SettingKey::ChannelMentions,
            SettingKey::MentionKeywords,
            SettingKey::AutoFollowChannelMentions,
            SettingKey::TestNotification,
        ]
    );
    assert_eq!(
        control(&sections, SettingKey::UsernameMention),
        Control::Toggle(true)
    );
    assert_eq!(
        control(&sections, SettingKey::MentionKeywords),
        Control::Text {
            value: "release, outage".into(),
            placeholder: "e.g. release, outage",
        },
        "without the username"
    );
    // Without CRT: replies instead of thread settings; email and automatic replies where the
    // server has them; highlights with a licence.
    let mut store = with_notify_props(
        store(
            json!({"SendEmailNotifications": "true", "EnableEmailBatching": "true",
                   "ExperimentalEnableAutomaticReplies": "true",
                   "BuildEnterpriseReady": "true"}),
            &[],
        ),
        &[("desktop", "all")],
    );
    store.set_license(
        serde_json::from_value(json!({"IsLicensed": "true", "SkuShortName": "professional"}))
            .unwrap(),
    );
    let sections = notifications_sections(&store);
    let keys = keys(&sections);
    for key in [
        SettingKey::EmailNotifications,
        SettingKey::HighlightKeywords,
        SettingKey::ReplyNotifications,
        SettingKey::AutoReply,
        SettingKey::AutoReplyMessage,
    ] {
        assert!(keys.contains(&key), "{key:?} missing");
    }
    assert!(!keys.contains(&SettingKey::ThreadReplies));
    let Control::Choice { options, selected } = control(&sections, SettingKey::EmailNotifications)
    else {
        panic!("a choice");
    };
    assert_eq!(options.len(), 4);
    assert_eq!(options[selected], "Every 15 minutes", "batching's default");
}

#[test]
fn notification_changes_save_the_webapps_notify_props() {
    let store = with_notify_props(
        store(json!({"SendEmailNotifications": "true"}), &[]),
        &[("desktop", "all"), ("mention_keys", "release")],
    );
    assert_eq!(
        notify(SettingKey::DesktopLevel, Change::Choose(1), &store).notify_props,
        props(&[("desktop", "mention")])
    );
    assert_eq!(
        notify(SettingKey::NotificationSound, Change::Toggle, &store).notify_props,
        props(&[("desktop_sound", "false")])
    );
    assert_eq!(
        notify(SettingKey::ChannelMentions, Change::Toggle, &store).notify_props,
        props(&[("channel", "false")])
    );
    // The username switch adds the username to the keywords, first.
    assert_eq!(
        notify(SettingKey::UsernameMention, Change::Toggle, &store).notify_props,
        props(&[("mention_keys", "alice,release")])
    );
    // Without batching: immediately or never; never turns email off.
    let never = notify(SettingKey::EmailNotifications, Change::Choose(1), &store);
    assert_eq!(never.notify_props, props(&[("email", "false")]));
    assert_eq!(never.preferences[0].name, "email_interval");
    assert_eq!(never.preferences[0].value, "0");
    // Automatic replies get the webapp's message when there is none.
    assert_eq!(
        notify(SettingKey::AutoReply, Change::Toggle, &store).notify_props,
        props(&[
            ("auto_responder_active", "true"),
            ("auto_responder_message", DEFAULT_AUTO_REPLY)
        ])
    );
    assert!(notify(SettingKey::TestNotification, Change::Press, &store).test_notification);
}

#[test]
fn keywords_are_saved_trimmed_once_each_and_the_username_kept() {
    let store = with_notify_props(store(json!({}), &[]), &[("mention_keys", "alice,release")]);
    assert_eq!(
        text_props(
            SettingKey::MentionKeywords,
            " release , Outage,outage,, ALICE ",
            &store
        ),
        props(&[("mention_keys", "alice,release,Outage")])
    );
    // Unchanged: nothing to save.
    assert!(text_props(SettingKey::MentionKeywords, "release", &store).is_empty());
    assert_eq!(
        text_props(SettingKey::AutoReplyMessage, "  ", &store),
        props(&[("auto_responder_message", DEFAULT_AUTO_REPLY)])
    );
}

#[test]
fn the_webapps_display_and_advanced_switches_save_their_preferences() {
    let store = store(
        json!({}),
        &[("display_settings", "render_emoticons_as_emoji", "false")],
    );
    let display = display_sections(&store);
    // On by default, as in the webapp; a saved value wins.
    assert_eq!(
        control(&display, SettingKey::QuickReactions),
        Control::Toggle(true)
    );
    assert_eq!(
        control(&display, SettingKey::EmoticonsAsEmoji),
        Control::Toggle(false)
    );
    assert_eq!(
        saved(SettingKey::AvailabilityOnPosts, Change::Toggle, &store),
        [pref(
            "display_settings",
            "availability_status_on_posts",
            "false"
        )]
    );
    assert_eq!(
        saved(SettingKey::QuickReactions, Change::Toggle, &store),
        [pref(
            "display_settings",
            "one_click_reactions_enabled",
            "false"
        )]
    );
    assert_eq!(
        saved(SettingKey::EmoticonsAsEmoji, Change::Toggle, &store),
        [pref(
            "display_settings",
            "render_emoticons_as_emoji",
            "true"
        )]
    );
    assert_eq!(
        saved(SettingKey::PostFormatting, Change::Toggle, &store),
        [pref("advanced_settings", "formatting", "false")]
    );
    assert_eq!(
        saved(SettingKey::UnreadScrollPosition, Change::Choose(1), &store),
        [pref(
            "advanced_settings",
            "unread_scroll_position",
            "start_from_newest"
        )]
    );
}

/// The store with my timezone set.
fn with_timezone(timezone: serde_json::Value) -> Store {
    let mut store = store(json!({}), &[]);
    let me = store.me.clone();
    std::sync::Arc::make_mut(store.users.get_mut(&me).unwrap()).timezone =
        serde_json::from_value(timezone).unwrap();
    store
}

#[test]
fn the_timezone_is_automatic_or_a_valid_name() {
    let store = with_timezone(json!({
        "useAutomaticTimezone": "true", "automaticTimezone": "Asia/Tokyo", "manualTimezone": ""
    }));
    let rows = display_sections(&store);
    assert_eq!(
        control(&rows, SettingKey::AutomaticTimezone),
        Control::Toggle(true)
    );
    // While automatic, the (greyed-out) manual field saves nothing.
    assert_eq!(
        text_change(SettingKey::ManualTimezone, "Europe/Berlin", &store),
        AccountChange::default()
    );
    // Automatic off: the manual zone starts as the automatic one, so times don't jump.
    let off = changes_for(SettingKey::AutomaticTimezone, Change::Toggle, &store)
        .unwrap()
        .timezone
        .unwrap();
    assert_eq!(off["useAutomaticTimezone"], "false");
    assert_eq!(off["manualTimezone"], "Asia/Tokyo");
    // A manual name must be an IANA name.
    let manual = with_timezone(json!({
        "useAutomaticTimezone": "false", "automaticTimezone": "", "manualTimezone": "Asia/Tokyo"
    }));
    assert_eq!(
        text_change(SettingKey::ManualTimezone, "Mars/Olympus", &manual),
        AccountChange::default()
    );
    let berlin = text_change(SettingKey::ManualTimezone, " Europe/Berlin ", &manual)
        .timezone
        .unwrap();
    assert_eq!(berlin["manualTimezone"], "Europe/Berlin");
    assert!(
        automatic_timezone_update(&manual).is_none(),
        "manual: left alone"
    );
    // Automatic: kept this computer's (when the system names its zone).
    if let Some(computer) = computer_timezone() {
        let elsewhere = with_timezone(json!({
            "useAutomaticTimezone": "true", "automaticTimezone": "Pacific/Chatham"
        }));
        let update = automatic_timezone_update(&elsewhere);
        if computer != "Pacific/Chatham" {
            assert_eq!(update.unwrap()["automaticTimezone"], computer);
        }
    }
}

#[test]
fn drafts_sync_is_offered_where_the_server_syncs_them() {
    let off = store(json!({"AllowSyncedDrafts": "false"}), &[]);
    assert!(
        !keys(&advanced_sections(&off)).contains(&SettingKey::SyncDrafts),
        "the server doesn't sync drafts"
    );
    let on = store(json!({"AllowSyncedDrafts": "true"}), &[]);
    assert_eq!(
        control(&advanced_sections(&on), SettingKey::SyncDrafts),
        Control::Toggle(true),
        "on unless turned off"
    );
    assert_eq!(
        saved(SettingKey::SyncDrafts, Change::Toggle, &on),
        [pref("advanced_settings", "sync_drafts", "false")]
    );
    let turned_off = store(
        json!({"AllowSyncedDrafts": "true"}),
        &[("advanced_settings", "sync_drafts", "false")],
    );
    assert!(!turned_off.syncs_drafts());
    assert_eq!(
        control(&advanced_sections(&turned_off), SettingKey::SyncDrafts),
        Control::Toggle(false)
    );
}
