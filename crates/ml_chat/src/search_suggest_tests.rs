// SPDX-License-Identifier: AGPL-3.0-only

use mm_model::{Channel, ChannelMember, User};

use super::*;

fn user(id: &str, first: &str, last: &str) -> User {
    User {
        id: id.into(),
        username: id.into(),
        first_name: first.into(),
        last_name: last.into(),
        ..User::default()
    }
}

/// Alice in team t1 (Town Square, Dev, Private Ops), t2 (Elsewhere), a DM with bob and a GM.
fn store() -> Store {
    let mut store = Store::new(user("alice", "Alice", "Adams"));
    let mut dave = user("dave", "Dave", "Davis");
    dave.delete_at = 5;
    store.add_users(vec![
        user("bob", "Bob", "Brown"),
        user("carol", "Carol", "Chen"),
        dave,
    ]);
    let channel = |id: &str, team: &str, kind: ChannelType, display: &str| Channel {
        id: id.into(),
        team_id: team.into(),
        name: id.into(),
        display_name: display.into(),
        channel_type: kind,
        ..Channel::default()
    };
    let channels = vec![
        channel("town-square", "t1", ChannelType::Open, "Town Square"),
        channel("dev", "t1", ChannelType::Open, "Dev"),
        channel("ops", "t1", ChannelType::Private, "Private Ops"),
        channel("elsewhere", "t2", ChannelType::Open, "Elsewhere"),
        channel("alice__bob", "", ChannelType::Direct, ""),
        channel("gm1", "", ChannelType::Group, "alice, bob, carol"),
    ];
    let members = channels
        .iter()
        .map(|channel| ChannelMember {
            channel_id: channel.id.clone(),
            user_id: "alice".into(),
            ..ChannelMember::default()
        })
        .collect();
    store.set_channels(channels, members);
    store
}

fn today() -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 12, 15).unwrap()
}

fn terms(query: &str, team: Option<&str>) -> Vec<String> {
    let team = team.map(TeamId::from);
    suggestions(query, &store(), team.as_ref(), today())
        .into_iter()
        .map(|suggestion| suggestion.term)
        .collect()
}

#[test]
fn the_empty_field_lists_the_modifiers_and_a_word_completes_one() {
    assert_eq!(
        terms("", None),
        vec!["from:", "in:", "on:", "before:", "after:", "-"]
    );
    assert_eq!(terms("deploy fr", None), vec!["from:"]);
    assert_eq!(terms("af", None), vec!["after:"]);
    assert!(terms("a", None).is_empty(), "one letter is just a word");
    assert!(terms("deploy ", None).is_empty());
    assert!(terms("release", None).is_empty());
}

#[test]
fn from_suggests_active_users_by_any_name() {
    assert_eq!(terms("from:", None), vec!["alice", "bob", "carol"]);
    assert_eq!(terms("x FROM:b", None), vec!["bob"]);
    assert_eq!(
        terms("from:@ch", None),
        vec!["carol"],
        "the last name, @ ignored"
    );
    assert!(terms("from:dave", None).is_empty(), "deactivated");
    let found = suggestions("from:bo", &store(), None, today());
    assert_eq!(found[0].label, "@bob");
    assert_eq!(found[0].detail, "Bob Brown");
}

#[test]
fn in_suggests_my_chats_of_the_team_with_their_search_names() {
    assert_eq!(
        terms("in:", Some("t1")),
        vec!["dev", "town-square", "ops", "@bob", "@alice,bob,carol"]
    );
    assert!(
        terms("in:", None).contains(&"elsewhere".to_owned()),
        "all teams"
    );
    assert_eq!(terms("in:to", Some("t1")), vec!["town-square"]);
    assert_eq!(terms("in:priv", Some("t1")), vec!["ops"], "by display name");
    assert_eq!(terms("channel:~dev", Some("t1")), vec!["dev"]);
    assert_eq!(
        terms("in:@", Some("t1")),
        vec!["@bob", "@alice,bob,carol"],
        "@ lists DMs and GMs only"
    );
}

#[test]
fn dates_offer_recent_days_or_the_typed_date() {
    assert_eq!(
        terms("on:", None),
        vec!["2026-12-15", "2026-12-14", "2026-12-08", "2026-11-15"]
    );
    assert_eq!(
        terms("before:2026-12-1", None),
        vec!["2026-12-15", "2026-12-14"]
    );
    let typed = suggestions("after:2026-01-02", &store(), None, today());
    assert_eq!(typed[0].term, "2026-01-02");
    assert_eq!(typed[0].detail, "Friday, January 2, 2026");
}

#[test]
fn accepting_completes_the_word_being_typed() {
    let modifier = Suggestion {
        kind: Kind::Modifier,
        term: "from:".into(),
        label: String::new(),
        detail: String::new(),
    };
    assert_eq!(accept("deploy fr", &modifier), "deploy from:");
    assert_eq!(accept("", &modifier), "from:");
    let user = Suggestion {
        kind: Kind::User,
        term: "bob".into(),
        ..modifier.clone()
    };
    assert_eq!(accept("deploy from:b", &user), "deploy from:bob ");
    let chat = Suggestion {
        kind: Kind::Chat,
        term: "@bob".into(),
        ..modifier
    };
    assert_eq!(accept("in:@", &chat), "in:@bob ");
}
