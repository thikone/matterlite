// SPDX-License-Identifier: AGPL-3.0-only

use std::collections::HashMap;

use mm_model::ws::Posted;
use mm_model::{Channel, ChannelMember, ChannelType, ClientConfig, Status, User};
use serde_json::{Value, json};

use super::*;

const ME: &str = "alice";

fn props(pairs: &[(&str, &str)]) -> HashMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect()
}

/// Alice (desktop: mention, channel mentions on, first name counts) in `dev` (open), a DM
/// `dm` and a GM `gm`; bob and carol are known.
fn store_with(user_props: &[(&str, &str)], crt: &str) -> Store {
    let mut store = Store::new(User {
        id: ME.into(),
        username: "alice".into(),
        first_name: "Alice".into(),
        notify_props: props(user_props),
        ..User::default()
    });
    store.set_config(
        serde_json::from_value::<ClientConfig>(json!({"CollapsedThreads": crt})).unwrap(),
    );
    store.add_users(vec![
        User {
            id: "bob".into(),
            username: "bob".into(),
            ..User::default()
        },
        User {
            id: "carol".into(),
            username: "carol".into(),
            ..User::default()
        },
    ]);
    let channel = |id: &str, kind: ChannelType, name: &str| Channel {
        id: id.into(),
        team_id: if kind == ChannelType::Open {
            "t1".into()
        } else {
            "".into()
        },
        name: id.into(),
        display_name: name.into(),
        channel_type: kind,
        ..Channel::default()
    };
    let member = |id: &str| ChannelMember {
        channel_id: id.into(),
        user_id: ME.into(),
        ..ChannelMember::default()
    };
    store.set_channels(
        vec![
            channel("dev", ChannelType::Open, "Dev"),
            channel("dm", ChannelType::Direct, "bob"),
            channel("gm", ChannelType::Group, "alice, bob, carol"),
        ],
        vec![member("dev"), member("dm"), member("gm")],
    );
    store
}

fn default_store() -> Store {
    store_with(
        &[
            ("desktop", "mention"),
            ("channel", "true"),
            ("first_name", "true"),
            ("mention_keys", "deploy,@ally"),
        ],
        "always_on",
    )
}

fn posted(post: Value, mentions: &[&str], followers: &[&str]) -> Posted {
    serde_json::from_value(json!({
        "post": post.to_string(),
        "team_id": "t1",
        "channel_display_name": "From event",
        "sender_name": "@bob",
        "mentions": serde_json::to_string(mentions).unwrap(),
        "followers": serde_json::to_string(followers).unwrap(),
    }))
    .unwrap()
}

fn post_in(channel: &str, message: &str) -> Value {
    json!({"id": "p1", "channel_id": channel, "user_id": "bob", "create_at": 200,
           "message": message})
}

fn set_member_props(store: &mut Store, channel: &str, pairs: &[(&str, &str)]) {
    let member = store
        .channel_members
        .get_mut(&ChannelId::from(channel))
        .unwrap();
    member.notify_props = props(pairs);
}

#[test]
fn a_mention_notifies_with_the_chat_and_sender() {
    let store = default_store();
    let note = store
        .notification(&posted(post_in("dev", "@alice look"), &[ME], &[]))
        .unwrap();
    assert_eq!(note.title, "Dev");
    assert_eq!(note.sender, "bob");
    assert_eq!(note.channel, ChannelId::from("dev"));
    assert_eq!(note.team, TeamId::from("t1"));
    assert!(note.thread.as_str().is_empty());
    assert_eq!(note.body("@alice look"), "@bob: @alice look");
    assert_eq!(note.sound.as_deref(), Some("Bing"));
    assert!(!note.forced);
}

#[test]
fn without_a_mention_the_mention_level_stays_quiet() {
    let store = default_store();
    assert_eq!(
        store.notification(&posted(post_in("dev", "hello"), &[], &[])),
        Err(Skip::NotMentioned)
    );
}

#[test]
fn at_the_all_level_every_message_notifies() {
    let mut store = default_store();
    set_member_props(&mut store, "dev", &[("desktop", "all")]);
    assert!(
        store
            .notification(&posted(post_in("dev", "hello"), &[], &[]))
            .is_ok()
    );
    set_member_props(&mut store, "dev", &[("desktop", "none")]);
    assert_eq!(
        store.notification(&posted(post_in("dev", "@alice"), &[ME], &[])),
        Err(Skip::LevelNone)
    );
}

#[test]
fn own_posts_and_system_messages_are_skipped() {
    let store = default_store();
    let mut own = post_in("dev", "@alice note to self");
    own["user_id"] = json!(ME);
    assert_eq!(
        store.notification(&posted(own.clone(), &[ME], &[])),
        Err(Skip::OwnPost)
    );
    // A webhook posting as me still notifies.
    own["props"] = json!({"from_webhook": "true"});
    assert!(store.notification(&posted(own, &[ME], &[])).is_ok());

    let mut joined = post_in("dev", "carol joined");
    joined["type"] = json!("system_join_channel");
    assert_eq!(
        store.notification(&posted(joined, &[ME], &[])),
        Err(Skip::SystemMessage)
    );
    let mut added = post_in("dev", "bob added you");
    added["type"] = json!("system_add_to_channel");
    added["props"] = json!({"addedUserId": ME});
    assert!(store.notification(&posted(added, &[ME], &[])).is_ok());
}

#[test]
fn silent_posts_muted_chats_and_unknown_chats_are_skipped() {
    let mut store = default_store();
    let mut silent = post_in("dev", "@alice");
    silent["props"] = json!({"silent_notification": true});
    assert_eq!(
        store.notification(&posted(silent, &[ME], &[])),
        Err(Skip::Suppressed)
    );
    assert_eq!(
        store.notification(&posted(post_in("elsewhere", "@alice"), &[ME], &[])),
        Err(Skip::NotMember)
    );
    set_member_props(&mut store, "dev", &[("mark_unread", "mention")]);
    assert_eq!(
        store.notification(&posted(post_in("dev", "@alice"), &[ME], &[])),
        Err(Skip::Muted)
    );
    // force_notification gets through a muted chat.
    let mut forced = post_in("dev", "maintenance");
    forced["props"] = json!({"force_notification": true});
    let note = store.notification(&posted(forced, &[], &[])).unwrap();
    assert!(note.forced);
}

#[test]
fn do_not_disturb_and_out_of_office_are_quiet() {
    let mut store = default_store();
    for status in ["dnd", "ooo"] {
        store.set_statuses(vec![Status {
            user_id: ME.into(),
            status: status.into(),
            ..Status::default()
        }]);
        assert_eq!(
            store.notification(&posted(post_in("dev", "@alice"), &[ME], &[])),
            Err(Skip::Status)
        );
    }
    store.set_statuses(vec![Status {
        user_id: ME.into(),
        status: "away".into(),
        ..Status::default()
    }]);
    assert!(
        store
            .notification(&posted(post_in("dev", "@alice"), &[ME], &[]))
            .is_ok()
    );
}

#[test]
fn direct_messages_notify_at_the_mention_level() {
    let store = default_store();
    let note = store
        .notification(&posted(post_in("dm", "lunch?"), &[], &[]))
        .unwrap();
    assert_eq!(note.title, "Direct Message");
}

#[test]
fn group_messages_count_as_all_when_my_default_is_mention() {
    let store = default_store();
    let note = store
        .notification(&posted(post_in("gm", "lunch?"), &[], &[]))
        .unwrap();
    assert_eq!(note.title, "alice, bob, carol");
}

#[test]
fn group_messages_at_the_mention_level_match_my_keys_in_the_text() {
    let mut store = default_store();
    set_member_props(&mut store, "gm", &[("desktop", "mention")]);
    let check = |store: &Store, message: &str| {
        store
            .notification(&posted(post_in("gm", message), &[], &[]))
            .is_ok()
    };
    assert!(check(&store, "hey @alice, look"));
    assert!(check(&store, "@ALICE"));
    assert!(check(&store, "ping @alice__"));
    assert!(!check(&store, "@alicex"));
    assert!(!check(&store, "@alice_x"));
    assert!(!check(&store, "see `@alice` and\n```\n@alice\n```"));
    assert!(check(&store, "the Deploy is done"));
    assert!(check(&store, "Alice?"));
    assert!(!check(&store, "alice?"), "the first name is case-sensitive");
    assert!(check(&store, "@here meeting"));
    set_member_props(
        &mut store,
        "gm",
        &[("desktop", "mention"), ("ignore_channel_mentions", "on")],
    );
    assert!(!check(&store, "@here meeting"));

    // Attachments count too.
    let mut post = post_in("gm", "");
    post["props"] = json!({"attachments": [{"fields": [{"title": "Owner", "value": "@alice"}]}]});
    assert!(store.notification(&posted(post, &[], &[])).is_ok());
}

#[test]
fn thread_replies_under_crt_need_me_to_follow_the_thread() {
    let mut store = default_store();
    set_member_props(&mut store, "dev", &[("desktop", "all")]);
    let mut reply = post_in("dev", "a reply");
    reply["root_id"] = json!("root1");
    assert_eq!(
        store.notification(&posted(reply.clone(), &[], &["bob"])),
        Err(Skip::NotFollowingThread)
    );
    let note = store
        .notification(&posted(reply.clone(), &[], &["bob", ME]))
        .unwrap();
    assert_eq!(note.title, "Reply in Dev");
    assert_eq!(note.thread, PostId::from("root1"));

    // Without CRT a reply is an ordinary message of the chat.
    let mut store = store_with(&[("desktop", "all")], "disabled");
    set_member_props(&mut store, "dev", &[]);
    let note = store.notification(&posted(reply, &[], &[])).unwrap();
    assert_eq!(note.title, "Dev");
    assert!(note.thread.as_str().is_empty());
}

#[test]
fn bodies_without_text_say_what_was_sent() {
    let store = default_store();
    let mut post = post_in("dm", "");
    post["file_ids"] = json!(["f1"]);
    let mut event = posted(post.clone(), &[], &[]);
    event.other_file = "true".into();
    let note = store.notification(&event).unwrap();
    assert_eq!(note.body(""), "@bob uploaded a file");
    event.image = "true".into();
    let note = store.notification(&event).unwrap();
    assert_eq!(note.body(""), "@bob uploaded an image");

    let mut post = post_in("dm", "");
    post["props"] = json!({"attachments": [{"image_url": "https://example.com/a.png"}]});
    let note = store.notification(&posted(post, &[], &[])).unwrap();
    assert_eq!(note.body(""), "@bob posted an image");

    let mut post = post_in("dm", "");
    post["props"] = json!({"attachments": [{"fallback": "Build passed", "text": "x"}]});
    let note = store.notification(&posted(post, &[], &[])).unwrap();
    assert_eq!(note.text, "Build passed");
}

#[test]
fn the_sender_is_the_override_name_only_when_the_server_allows_it() {
    let mut store = default_store();
    let mut post = post_in("dm", "hi");
    post["props"] = json!({"override_username": "CI"});
    let note = store.notification(&posted(post.clone(), &[], &[])).unwrap();
    assert_eq!(note.sender, "bob");
    store.set_config(
        serde_json::from_value::<ClientConfig>(
            json!({"CollapsedThreads": "always_on", "EnablePostUsernameOverride": "true"}),
        )
        .unwrap(),
    );
    let note = store.notification(&posted(post.clone(), &[], &[])).unwrap();
    assert_eq!(note.sender, "CI");

    // An unknown sender: the event's name.
    post["user_id"] = json!("dave");
    post["props"] = json!({});
    let note = store.notification(&posted(post, &[], &[])).unwrap();
    assert_eq!(note.sender, "bob");
}

#[test]
fn sound_follows_the_chat_then_my_settings() {
    let mut store = store_with(
        &[
            ("desktop", "all"),
            ("desktop_sound", "false"),
            ("desktop_notification_sound", "Crackle"),
        ],
        "always_on",
    );
    let event = posted(post_in("dev", "hi"), &[], &[]);
    assert_eq!(store.notification(&event).unwrap().sound, None);
    set_member_props(&mut store, "dev", &[("desktop_sound", "on")]);
    assert_eq!(
        store.notification(&event).unwrap().sound.as_deref(),
        Some("Crackle")
    );
    set_member_props(
        &mut store,
        "dev",
        &[
            ("desktop_sound", "on"),
            ("desktop_notification_sound", "Down"),
        ],
    );
    assert_eq!(
        store.notification(&event).unwrap().sound.as_deref(),
        Some("Down")
    );
}

#[test]
fn mention_keys_match_like_the_webapp() {
    let key = MentionKey::new("@alice", false);
    assert!(key.matches("@alice"));
    assert!(key.matches("(@alice)"));
    assert!(key.matches("hi @Alice."));
    assert!(
        key.matches("é@alice"),
        "non-ASCII letters are \\W in the webapp's pattern"
    );
    assert!(!key.matches("x@alice"));
    assert!(!key.matches("@alice2"));
    assert!(key.matches("@alice-bob"));
    let name = MentionKey::new("Alice", true);
    assert!(name.matches("Alice"));
    assert!(!name.matches("ALICE"));
    let cjk = MentionKey::new("山田", false);
    assert!(cjk.matches("こんにちは山田さん"));
    assert!(!MentionKey::new("", false).matches("anything"));
    assert!(!MentionKey::new("long key", false).matches("long"));
}
