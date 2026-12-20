// SPDX-License-Identifier: AGPL-3.0-only

use std::sync::Arc;

use mm_model::{Post, Preference, User};

use super::*;
use crate::timeline::{Range, Timeline};

const DAY: i64 = 86_400_000;

fn post(id: &str, root: &str, day: i64) -> Post {
    Post {
        id: id.into(),
        channel_id: "c".into(),
        root_id: root.into(),
        create_at: day * DAY,
        ..Post::default()
    }
}

/// Chat `c` with these posts, all in one range from the start to the newest root.
fn store(posts: &[Post]) -> Store {
    let mut store = Store::new(User {
        id: "me".into(),
        ..User::default()
    });
    let mut roots: Vec<(i64, PostId)> = posts
        .iter()
        .filter(|post| post.is_root())
        .map(|post| (post.create_at, post.id.clone()))
        .collect();
    roots.sort();
    let range = Range {
        oldest: roots[0].clone(),
        newest: roots.last().unwrap().clone(),
        recent: true,
        start: true,
    };
    store
        .timelines
        .insert("c".into(), Timeline::from_parts(roots, vec![range], false));
    for post in posts {
        store.posts.insert(post.id.clone(), Arc::new(post.clone()));
    }
    store
}

fn ids(ids: &[PostId]) -> Vec<&str> {
    ids.iter().map(PostId::as_str).collect()
}

#[test]
fn old_threads_go_saved_ones_and_threads_with_new_replies_stay() {
    let mut posts: Vec<Post> = (1..=8)
        .map(|day| post(&format!("p{day}"), "", day))
        .collect();
    posts.push(post("r2", "p2", 9));
    // A reply whose root isn't loaded, older than the window.
    posts.push(post("orphan", "elsewhere", 1));
    let mut store = store(&posts);
    store.set_preferences(vec![Preference {
        user_id: "me".into(),
        category: keys::FLAGGED_POST.into(),
        name: "p3".into(),
        value: "true".into(),
    }]);
    store
        .threads
        .insert("p1".into(), Timeline::from_parts(vec![], vec![], false));
    let before = 5 * DAY + DAY / 2;
    // p5, the newest post before the window, stays: the range still reaches past the window.
    assert_eq!(ids(&store.prune_plan(before, 2)), ["orphan", "p1", "p4"]);

    let deltas = store.prune_history(before, 2);
    assert_eq!(
        deltas,
        [
            StoreDelta::TimelineChanged("c".into()),
            StoreDelta::PostsRemoved(vec!["orphan".into(), "p1".into(), "p4".into()]),
        ]
    );
    assert!(!store.posts.contains_key(&PostId::from("p1")));
    assert!(!store.threads.contains_key(&PostId::from("p1")));
    let timeline = &store.timelines[&ChannelId::from("c")];
    let range = &timeline.ranges()[0];
    assert_eq!(range.oldest, (5 * DAY, "p5".into()));
    assert!(range.recent && !range.start);
    // Again: nothing more to do.
    assert!(store.prune_history(before, 2).is_empty());
}

#[test]
fn a_quiet_chat_keeps_its_newest_page() {
    let posts: Vec<Post> = (1..=3)
        .map(|day| post(&format!("p{day}"), "", day))
        .collect();
    let mut store = store(&posts);
    assert_eq!(ids(&store.prune_plan(100 * DAY, 2)), ["p1"]);
    store.prune_history(100 * DAY, 2);
    let range = &store.timelines[&ChannelId::from("c")].ranges()[0];
    assert_eq!(range.oldest, (2 * DAY, "p2".into()));
}

#[test]
fn posts_a_list_shows_stay() {
    let posts: Vec<Post> = (1..=6)
        .map(|day| post(&format!("p{day}"), "", day))
        .collect();
    let mut store = store(&posts);
    store.pinned.insert("c".into(), vec!["p1".into()]);
    store.mentions = Some(vec!["p2".into()]);
    assert_eq!(ids(&store.prune_plan(5 * DAY, 1)), ["p3"]);
}

#[test]
fn clearing_the_history_keeps_only_pending_posts() {
    let posts: Vec<Post> = (1..=3)
        .map(|day| post(&format!("p{day}"), "", day))
        .collect();
    let mut store = store(&posts);
    store
        .threads
        .insert("p1".into(), Timeline::from_parts(vec![], vec![], false));
    let deltas = store.clear_history();
    assert_eq!(
        deltas,
        [
            StoreDelta::TimelineChanged("c".into()),
            StoreDelta::PostsRemoved(vec!["p1".into(), "p2".into(), "p3".into()]),
        ]
    );
    assert!(store.posts.is_empty() && store.timelines.is_empty() && store.threads.is_empty());
}
