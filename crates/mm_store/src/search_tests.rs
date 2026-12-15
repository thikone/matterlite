// SPDX-License-Identifier: AGPL-3.0-only

use mm_model::User;
use serde_json::json;

use super::*;

/// Alice, a member of `c1` only.
fn store() -> Store {
    let mut store = Store::new(User {
        id: "alice".into(),
        username: "alice".into(),
        ..User::default()
    });
    store.set_channels(
        vec![mm_model::Channel {
            id: "c1".into(),
            ..Default::default()
        }],
        vec![mm_model::ChannelMember {
            channel_id: "c1".into(),
            user_id: "alice".into(),
            ..Default::default()
        }],
    );
    store
}

fn page(ids: &[&str]) -> PostList {
    let posts: serde_json::Map<String, serde_json::Value> = ids
        .iter()
        .map(|id| {
            (
                (*id).to_owned(),
                json!({"id": id, "channel_id": "c1", "user_id": "bob", "message": "deploy now",
                       "create_at": 100, "update_at": 100}),
            )
        })
        .collect();
    serde_json::from_value(json!({
        "order": ids, "posts": posts,
        "matches": ids.iter().map(|id| ((*id).to_owned(), json!(["deploy"])))
            .collect::<serde_json::Map<_, _>>(),
        "next_post_id": "", "prev_post_id": ""
    }))
    .unwrap()
}

#[test]
fn pages_accumulate_until_a_short_one() {
    let mut store = store();
    let team = TeamId::from("t1");
    assert_eq!(
        store.start_search("deploy", Some(&team)),
        vec![StoreDelta::SearchChanged]
    );
    assert!(store.search.as_ref().unwrap().loading);
    let deltas = store.set_search_page("deploy", Some(&team), 0, 2, Ok(page(&["p2", "p1"])));
    assert_eq!(
        deltas,
        vec![
            StoreDelta::PostsChanged(vec!["p2".into(), "p1".into()]),
            StoreDelta::SearchChanged
        ]
    );
    let search = store.search.clone().unwrap();
    assert_eq!(search.posts, vec![PostId::from("p2"), PostId::from("p1")]);
    assert_eq!(
        search.matches[&PostId::from("p1")],
        vec!["deploy".to_owned()]
    );
    assert!(!search.loading && !search.end);
    assert!(store.posts.contains_key(&PostId::from("p1")));

    store.start_search("deploy", Some(&team));
    store.set_search_page("deploy", Some(&team), 1, 2, Ok(page(&["p1", "p0"])));
    let search = store.search.clone().unwrap();
    assert_eq!(search.posts.len(), 3, "a post on two pages is listed once");
    assert_eq!(search.pages, 2);

    assert!(
        !store.search.as_ref().unwrap().end,
        "a full page: maybe more"
    );
    store.start_search("deploy", Some(&team));
    store.set_search_page("deploy", Some(&team), 2, 2, Ok(page(&["p-1"])));
    assert!(
        store.search.as_ref().unwrap().end,
        "a short page is the last"
    );
}

#[test]
fn a_new_query_replaces_the_old_and_late_answers_are_dropped() {
    let mut store = store();
    store.start_search("deploy", None);
    store.start_search("release", None);
    assert_eq!(
        store.set_search_page("deploy", None, 0, 2, Ok(page(&["p1"]))),
        vec![]
    );
    assert!(store.search.as_ref().unwrap().posts.is_empty());
    // The same words in another team are another search.
    store.start_search("release", Some(&"t1".into()));
    assert!(
        store
            .set_search_page("release", None, 0, 2, Ok(page(&["p1"])))
            .is_empty()
    );
}

#[test]
fn failures_are_kept_and_clearing_forgets_the_search() {
    let mut store = store();
    store.start_search("deploy", None);
    store.set_search_page("deploy", None, 0, 2, Err("offline".into()));
    let search = store.search.clone().unwrap();
    assert_eq!(search.error.as_deref(), Some("offline"));
    assert!(!search.loading);
    store.set_search_chat_names([("c9".into(), "Town Square".to_owned())].into());
    assert_eq!(
        store.search.as_ref().unwrap().chat_names[&ChannelId::from("c9")],
        "Town Square"
    );
    assert_eq!(store.clear_search(), vec![StoreDelta::SearchChanged]);
    assert!(store.clear_search().is_empty());
}

#[test]
fn posts_of_chats_i_am_not_in_are_not_reported_to_the_cache() {
    let mut store = store();
    store.start_search("deploy", None);
    let mut list = page(&["p1"]);
    list.posts.get_mut(&PostId::from("p1")).unwrap().channel_id = "public".into();
    assert_eq!(
        store.set_search_page("deploy", None, 0, 2, Ok(list)),
        vec![StoreDelta::SearchChanged]
    );
    assert!(store.posts.contains_key(&PostId::from("p1")), "still shown");
}

fn file(id: &str, deleted: bool) -> FileInfo {
    FileInfo {
        id: id.into(),
        channel_id: "c1".into(),
        name: format!("{id}.pdf"),
        delete_at: if deleted { 5 } else { 0 },
        ..FileInfo::default()
    }
}

#[test]
fn file_pages_accumulate_skip_deleted_files_and_clear_with_the_messages() {
    let mut store = store();
    let team = TeamId::from("t1");
    store.start_search("plan", Some(&team));
    store.start_file_search("plan ext:pdf", Some(&team));
    store.set_file_search_page(
        "plan ext:pdf",
        Some(&team),
        0,
        2,
        Ok(vec![file("f2", false), file("gone", true)]),
    );
    let files = store.file_search.clone().unwrap();
    assert_eq!(files.files.len(), 1);
    assert!(
        !files.end,
        "a full page (deleted files count) may have more"
    );
    // Another filter is another search: a late page of the old one is dropped.
    store.start_file_search("plan", Some(&team));
    assert!(
        store
            .set_file_search_page(
                "plan ext:pdf",
                Some(&team),
                1,
                2,
                Ok(vec![file("f1", false)])
            )
            .is_empty()
    );
    store.set_file_search_page("plan", Some(&team), 0, 2, Err("denied".into()));
    assert_eq!(
        store.file_search.as_ref().unwrap().error.as_deref(),
        Some("denied")
    );
    store.clear_search();
    assert!(store.search.is_none() && store.file_search.is_none());
}
