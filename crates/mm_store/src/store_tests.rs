// SPDX-License-Identifier: AGPL-3.0-only

use serde_json::json;

use super::*;

fn user(id: &str, username: &str, first: &str, last: &str) -> User {
    User {
        id: id.into(),
        username: username.into(),
        first_name: first.into(),
        last_name: last.into(),
        ..User::default()
    }
}

fn store() -> Store {
    let mut store = Store::new(user("aaa", "alice", "Alice", "Anderson"));
    store.add_users(vec![
        user("bbb", "bob", "Bob", "Brown"),
        user("ccc", "carol", "Carol", "Chen"),
    ]);
    let channels = vec![
        Channel {
            id: "dm".into(),
            channel_type: ChannelType::Direct,
            name: "aaa__bbb".into(),
            ..Channel::default()
        },
        Channel {
            id: "self".into(),
            channel_type: ChannelType::Direct,
            name: "aaa__aaa".into(),
            ..Channel::default()
        },
        Channel {
            id: "gm".into(),
            channel_type: ChannelType::Group,
            display_name: "alice, bob, carol, zed".into(),
            ..Channel::default()
        },
        Channel {
            id: "not-mine".into(),
            ..Channel::default()
        },
    ];
    let members = ["dm", "self", "gm"]
        .into_iter()
        .map(|id| ChannelMember {
            channel_id: id.into(),
            user_id: "aaa".into(),
            ..ChannelMember::default()
        })
        .collect();
    store.set_channels(channels, members);
    store
}

#[test]
fn channels_without_my_membership_are_dropped() {
    let store = store();
    assert_eq!(store.channels.len(), 3);
    assert!(!store.channels.contains_key(&ChannelId::from("not-mine")));
}

#[test]
fn dm_and_gm_names_follow_the_name_format() {
    let mut store = store();
    assert_eq!(store.channel_name(&"dm".into()).as_deref(), Some("bob"));
    assert_eq!(store.channel_name(&"self".into()).as_deref(), Some("alice"));
    // `zed` has no profile loaded: the username stays.
    assert_eq!(
        store.channel_name(&"gm".into()).as_deref(),
        Some("bob, carol, zed")
    );

    store.set_preferences(vec![Preference {
        user_id: "aaa".into(),
        category: "display_settings".into(),
        name: "name_format".into(),
        value: "full_name".into(),
    }]);
    assert_eq!(
        store.channel_name(&"dm".into()).as_deref(),
        Some("Bob Brown")
    );
    assert_eq!(
        store.channel_name(&"gm".into()).as_deref(),
        Some("Bob Brown, Carol Chen, zed")
    );
}

#[test]
fn a_licensed_server_can_lock_the_name_format() {
    let mut store = store();
    store.set_preferences(vec![Preference {
        category: "display_settings".into(),
        name: "name_format".into(),
        value: "full_name".into(),
        ..Preference::default()
    }]);
    let config = |value: serde_json::Value| serde_json::from_value::<ClientConfig>(value).unwrap();
    store.set_config(config(json!({
        "TeammateNameDisplay": "username", "LockTeammateNameDisplay": "true"
    })));
    assert_eq!(
        store.name_format(),
        NameFormat::FullName,
        "unlicensed: no lock"
    );
    store.set_license(config(json!({"LockTeammateNameDisplay": "true"})));
    assert_eq!(store.name_format(), NameFormat::Username);
}

#[test]
fn categories_follow_the_server_order() {
    let mut store = store();
    let ordered: OrderedSidebarCategories = serde_json::from_value(json!({
        "categories": [
            {"id": "dms", "type": "direct_messages", "sort_order": 20},
            {"id": "fav", "type": "favorites", "sort_order": 0},
            {"id": "custom", "type": "custom", "sort_order": 30},
            {"id": "chan", "type": "channels", "sort_order": 10}
        ],
        "order": ["fav", "chan", "dms"]
    }))
    .unwrap();
    store.set_categories("t1".into(), ordered);
    let ids: Vec<&str> = store.categories[&TeamId::from("t1")]
        .iter()
        .map(|category| category.id.as_str())
        .collect();
    assert_eq!(ids, ["fav", "chan", "dms", "custom"]);
}

#[test]
fn permissions_come_from_all_my_roles() {
    let mut store = store();
    store.set_roles(vec![
        Role {
            name: "channel_user".into(),
            permissions: vec!["create_post".into()],
            ..Role::default()
        },
        Role {
            name: "system_user".into(),
            permissions: vec!["create_direct_channel".into()],
            ..Role::default()
        },
    ]);
    store
        .channel_members
        .get_mut(&ChannelId::from("dm"))
        .unwrap()
        .roles = "channel_user".into();
    Arc::make_mut(store.users.get_mut(&UserId::from("aaa")).unwrap()).roles = "system_user".into();
    assert!(store.has_channel_permission(&"dm".into(), "create_post"));
    assert!(store.has_channel_permission(&"gm".into(), "create_direct_channel"));
    assert!(!store.has_channel_permission(&"gm".into(), "create_post"));
}

fn bookmark(id: &str, channel: &str, order: i64) -> ChannelBookmark {
    ChannelBookmark {
        id: id.into(),
        channel_id: channel.into(),
        display_name: id.to_uppercase(),
        sort_order: order,
        kind: "link".into(),
        link_url: format!("https://example.com/{id}"),
        ..ChannelBookmark::default()
    }
}

#[test]
fn bookmarks_keep_their_order_and_follow_changes() {
    let mut store = store();
    let dm = ChannelId::from("dm");
    // Not loaded: events about the chat are left for when its list is read.
    assert!(store.put_bookmark(&bookmark("a", "dm", 1)).is_empty());
    let mut gone = bookmark("x", "dm", 0);
    gone.delete_at = 5;
    store.set_bookmarks(
        dm.clone(),
        vec![bookmark("b", "dm", 2), gone, bookmark("a", "dm", 1)],
    );
    let ids = |store: &Store| -> Vec<String> {
        store.bookmarks[&ChannelId::from("dm")]
            .iter()
            .map(|bookmark| bookmark.id.clone())
            .collect()
    };
    assert_eq!(ids(&store), ["a", "b"]);
    assert_eq!(
        store.put_bookmark(&bookmark("c", "dm", 0)),
        [StoreDelta::BookmarksChanged(dm.clone())]
    );
    assert_eq!(ids(&store), ["c", "a", "b"]);
    let mut deleted = bookmark("a", "dm", 1);
    deleted.delete_at = 9;
    store.put_bookmark(&deleted);
    assert_eq!(ids(&store), ["c", "b"]);
    store.remove_bookmark(&dm, "c");
    assert_eq!(ids(&store), ["b"]);
}

#[test]
fn bookmark_permissions_follow_the_channel_type() {
    let mut store = store();
    // A DM or GM I'm in: yes.
    assert!(store.bookmark_permission(&"dm".into(), BookmarkAction::Add));
    // A channel: its role permission.
    store.channels.insert(
        "town".into(),
        Arc::new(Channel {
            id: "town".into(),
            channel_type: ChannelType::Open,
            ..Channel::default()
        }),
    );
    store.channel_members.insert(
        "town".into(),
        ChannelMember {
            channel_id: "town".into(),
            user_id: "aaa".into(),
            roles: "channel_user".into(),
            ..ChannelMember::default()
        },
    );
    store.set_roles(vec![Role {
        name: "channel_user".into(),
        permissions: vec!["add_bookmark_public_channel".into()],
        ..Role::default()
    }]);
    assert!(store.bookmark_permission(&"town".into(), BookmarkAction::Add));
    assert!(!store.bookmark_permission(&"town".into(), BookmarkAction::Delete));
    // Archived: never.
    Arc::make_mut(store.channels.get_mut(&ChannelId::from("town")).unwrap()).delete_at = 1;
    assert!(!store.bookmark_permission(&"town".into(), BookmarkAction::Add));
}

#[test]
fn scheduled_posts_follow_their_events_and_count_per_chat_and_thread() {
    // ReportedIssues.md COMP-003: the composer's line counts what waits in its chat or thread
    let scheduled = |id: &str, channel: &str, root: &str, at: i64| mm_model::ScheduledPost {
        id: id.into(),
        channel_id: channel.into(),
        root_id: root.into(),
        scheduled_at: at,
        ..Default::default()
    };
    let mut store = store();
    let town = Channel {
        id: "town".into(),
        team_id: "t1".into(),
        ..Channel::default()
    };
    let members = ["dm", "town"]
        .into_iter()
        .map(|id| ChannelMember {
            channel_id: id.into(),
            user_id: "aaa".into(),
            ..ChannelMember::default()
        })
        .collect();
    let dm = Channel {
        id: "dm".into(),
        channel_type: ChannelType::Direct,
        name: "aaa__bbb".into(),
        ..Channel::default()
    };
    store.set_channels(vec![dm, town], members);
    // nothing is listed before a team's list is loaded
    assert!(
        store
            .upsert_scheduled(&scheduled("s0", "town", "", 5))
            .is_empty()
    );
    store.set_scheduled("t1".into(), vec![scheduled("s1", "town", "", 30)]);
    store.set_scheduled("t2".into(), Vec::new());
    // a channel's post goes to its team's list, a DM's to every list
    store.upsert_scheduled(&scheduled("s2", "town", "", 10));
    store.upsert_scheduled(&scheduled("s3", "town", "root", 20));
    store.upsert_scheduled(&scheduled("s4", "dm", "", 40));
    let ids = |store: &Store, team: &str| -> Vec<String> {
        store.scheduled[&TeamId::from(team)]
            .iter()
            .map(|post| post.id.clone())
            .collect()
    };
    assert_eq!(ids(&store, "t1"), ["s2", "s3", "s1", "s4"]);
    assert_eq!(ids(&store, "t2"), ["s4"]);
    let waiting = |store: &Store, channel: &str, root: &str| -> Vec<String> {
        store
            .scheduled_in(&channel.into(), &root.into())
            .iter()
            .map(|post| post.id.clone())
            .collect()
    };
    assert_eq!(waiting(&store, "town", ""), ["s2", "s1"]);
    assert_eq!(waiting(&store, "town", "root"), ["s3"]);
    // a DM's post counts once
    assert_eq!(waiting(&store, "dm", ""), ["s4"]);
    // a post that failed isn't counted; a sent or deleted one is gone
    let mut failed = scheduled("s2", "town", "", 10);
    failed.error_code = "channel_archived".into();
    store.upsert_scheduled(&failed);
    assert_eq!(waiting(&store, "town", ""), ["s1"]);
    assert!(!store.remove_scheduled("s4").is_empty());
    assert!(waiting(&store, "dm", "").is_empty());
    assert!(store.remove_scheduled("s4").is_empty());
}
