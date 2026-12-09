// SPDX-License-Identifier: AGPL-3.0-only

use mm_model::{Channel, ChannelMember, PostList, User};
use mm_store::PageRequest;
use serde_json::{Value, json};

use super::*;

const ME: &str = "me";
/// 2026-01-10 12:00 UTC.
const NOON: i64 = 1_768_046_400_000;

fn store(posts: Vec<Value>, reaches_start: bool) -> Store {
    let me: User = serde_json::from_value(json!({
        "id": ME, "username": "me",
        "timezone": {"useAutomaticTimezone": "true", "automaticTimezone": "UTC"},
    }))
    .unwrap();
    let mut store = Store::new(me);
    store.add_users(vec![User {
        id: "bob".into(),
        username: "bob".into(),
        ..User::default()
    }]);
    store.set_channels(
        vec![Channel {
            id: "c".into(),
            ..Channel::default()
        }],
        vec![ChannelMember {
            channel_id: "c".into(),
            user_id: ME.into(),
            ..ChannelMember::default()
        }],
    );
    let order: Vec<Value> = posts.iter().rev().map(|post| post["id"].clone()).collect();
    let map: serde_json::Map<String, Value> = posts
        .into_iter()
        .map(|mut post| {
            post["channel_id"] = json!("c");
            (post["id"].as_str().unwrap().to_owned(), post)
        })
        .collect();
    let list: PostList = serde_json::from_value(json!({
        "order": order, "posts": map, "next_post_id": "",
        "prev_post_id": if reaches_start { "" } else { "older" },
    }))
    .unwrap();
    store.add_posts(&"c".into(), &list, PageRequest::Newest);
    store
}

fn post(id: &str, user: &str, at: i64, message: &str) -> Value {
    json!({"id": id, "user_id": user, "create_at": at, "message": message})
}

#[test]
fn matching_text_files_and_authors() {
    let store = store(
        vec![
            post("a", "bob", NOON, "Deploy is done"),
            json!({"id": "f", "user_id": ME, "create_at": NOON + 1, "message": "see file",
                   "metadata": {"files": [{"id": "x", "name": "deploy-log.txt"}]}}),
            post("c", ME, NOON + 2, "nothing here"),
        ],
        true,
    );
    let posts = messages(&store, &"c".into());
    let ids = |matcher: Matcher| {
        let mut found: Vec<String> = scan(&store, &posts, &matcher)
            .into_iter()
            .map(|id| id.to_string())
            .collect();
        found.sort();
        found
    };
    assert_eq!(
        ids(Matcher::new("deploy", false, false).unwrap()),
        ["a", "f"]
    );
    assert_eq!(ids(Matcher::new("Deploy", false, true).unwrap()), ["a"]);
    assert_eq!(ids(Matcher::new("^nothing", true, false).unwrap()), ["c"]);
    assert_eq!(ids(Matcher::new("bob", false, false).unwrap()), ["a"]);

    assert_eq!(excerpt("  a\n\nb  c ", 10), "a b c");
    assert_eq!(excerpt("abcdefghijkl", 5), "abcde…");
    let clock = Clock::of(&store);
    assert_eq!(
        coverage(&store, &"c".into(), &clock).as_deref(),
        Some("Local history: all of it, since 10 Jan 2026")
    );
}

fn post_with_files(id: &str, files: &[(&str, &str)]) -> Arc<Post> {
    let files: Vec<Value> = files
        .iter()
        .map(|(id, name)| json!({"id": id, "name": name}))
        .collect();
    Arc::new(
        serde_json::from_value(json!({
            "id": id, "channel_id": "c", "metadata": {"files": files},
        }))
        .unwrap(),
    )
}

fn hit(file: &str, post: &str, snippet: &str) -> FileTextHit {
    FileTextHit {
        file: FileId::new(file),
        channel: ChannelId::new("c"),
        post: PostId::new(post),
        snippet: snippet.to_owned(),
    }
}

#[test]
fn file_matches_group_hits_by_message_in_file_order() {
    let posts = vec![
        post_with_files("p1", &[("f1", "plan.docx"), ("f2", "budget.xlsx")]),
        post_with_files("p2", &[("f3", "notes.txt")]),
    ];
    let hits = vec![
        hit("f2", "p1", "the \u{2}Budget\u{3} total"),
        hit("f1", "p1", "a \u{2}budget\u{3} line"),
        // The same file twice, and a message that isn't shown.
        hit("f2", "p1", "\u{2}budget\u{3} again"),
        hit("f9", "gone", "\u{2}budget\u{3}"),
    ];
    let found = file_matches(hits, &posts, |_| true);
    assert_eq!(found.len(), 1);
    let names: Vec<&str> = found[&PostId::new("p1")]
        .iter()
        .map(|file| file.name.as_str())
        .collect();
    assert_eq!(names, ["plan.docx", "budget.xlsx"]);
}

#[test]
fn file_matches_keep_only_what_the_filter_accepts() {
    let posts = vec![post_with_files("p1", &[("f1", "a.txt"), ("f2", "b.txt")])];
    let hits = vec![
        hit("f1", "p1", "the \u{2}Budget\u{3} total"),
        hit("f2", "p1", "a \u{2}budget\u{3} line"),
    ];
    // A case-sensitive "Budget": the snippet's text without its marks.
    let found = file_matches(hits, &posts, |text| text.contains("Budget"));
    assert_eq!(found[&PostId::new("p1")].len(), 1);
    assert_eq!(found[&PostId::new("p1")][0].file, FileId::new("f1"));
}

#[test]
fn a_snippet_starts_shortly_before_its_match() {
    let text = "# Notes A Markdown attachment for the file viewers.";
    let first = text.find("viewers").unwrap();
    let highlighted: Vec<usize> = (first..first + 7).collect();
    let (cut, moved) = lead_to_match(text, &highlighted, 12);
    assert_eq!(cut, "…the file viewers.");
    let shown: String = moved.iter().map(|&i| cut.chars().nth(i).unwrap()).collect();
    assert_eq!(shown, "viewers");
    // A match near the start stays where it is.
    assert_eq!(
        lead_to_match("a viewers", &[2], 12),
        ("a viewers".to_owned(), vec![2])
    );
    assert_eq!(
        lead_to_match("plain", &[], 12),
        ("plain".to_owned(), Vec::new())
    );
}
