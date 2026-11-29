// SPDX-License-Identifier: AGPL-3.0-only

use std::time::Duration;

use mm_model::{Channel, ChannelMember, PostList, User};
use mm_store::PageRequest;
use serde_json::{Value, json};

use super::*;

const WAIT: Duration = Duration::from_secs(20);
const SUBJECTS: [&str; 3] = [
    "pump valve tank leak pressure gauge",
    "pizza cheese menu oven dough tomato",
    "garden hedge frost soil compost rake",
];

fn store() -> Store {
    let me: User = serde_json::from_value(json!({"id": "me", "username": "me"})).unwrap();
    let mut store = Store::new(me);
    store.set_channels(
        vec![Channel {
            id: "c".into(),
            ..Channel::default()
        }],
        vec![ChannelMember {
            channel_id: "c".into(),
            user_id: "me".into(),
            ..ChannelMember::default()
        }],
    );
    store
}

/// Conversations `from..to` of 10 posts, on the subjects in turn, 7 hours apart.
fn add_posts(store: &mut Store, from: usize, to: usize) {
    let posts: Vec<Value> = (from * 10..to * 10)
        .map(|n| {
            let (c, k) = (n / 10, n % 10);
            json!({
                "id": format!("p{n:04}"), "channel_id": "c", "user_id": "me",
                "create_at": (c as i64 * 7 * 60 + k as i64) * 60_000,
                "message": SUBJECTS[c % 3],
            })
        })
        .collect();
    let order: Vec<Value> = posts.iter().rev().map(|p| p["id"].clone()).collect();
    let map: serde_json::Map<String, Value> = posts
        .into_iter()
        .map(|p| (p["id"].as_str().unwrap().to_owned(), p))
        .collect();
    let list: PostList = serde_json::from_value(
        json!({"order": order, "posts": map, "next_post_id": "", "prev_post_id": ""}),
    )
    .unwrap();
    store.add_posts(&"c".into(), &list, PageRequest::Newest);
}

struct Setup {
    store: SharedStore,
    results: SharedSense,
    events: async_channel::Receiver<Event>,
    worker: SenseWorker,
}

fn setup(conversations: usize) -> Setup {
    let mut store = store();
    add_posts(&mut store, 0, conversations);
    let store = SharedStore::new(RwLock::new(store));
    let results = SharedSense::default();
    let (events_tx, events) = async_channel::unbounded();
    let worker = SenseWorker::start(store.clone(), results.clone(), None, events_tx);
    Setup {
        store,
        results,
        events,
        worker,
    }
}

fn load(worker: &SenseWorker, stored: HashMap<ChannelId, StoredChat>) {
    worker.send(Request::Load {
        stored,
        corrections: HashMap::new(),
    });
}

fn updated(events: &async_channel::Receiver<Event>) {
    let deadline = Instant::now() + WAIT;
    loop {
        match events.try_recv() {
            Ok(Event::SenseUpdated { .. }) => return,
            Ok(_) => {}
            Err(_) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
            Err(_) => panic!("no SenseUpdated"),
        }
    }
}

fn sense(results: &SharedSense) -> Arc<ChatSense> {
    results.read().unwrap()[&ChannelId::from("c")].clone()
}

#[test]
fn chats_are_analysed_and_kept_up_to_date() {
    let s = setup(6);
    s.worker.send(Request::Active(Some("c".into())));
    load(&s.worker, HashMap::new());
    updated(&s.events);
    assert_eq!(sense(&s.results).segments.len(), 6);

    // Two more conversations.
    add_posts(&mut s.store.write().unwrap(), 6, 8);
    s.worker.send(Request::Changed(vec!["c".into()]));
    updated(&s.events);
    assert_eq!(sense(&s.results).segments.len(), 8);

    // A split by the user.
    s.worker.send(Request::Correct {
        channel: "c".into(),
        change: SenseChange::Set(Correction::Start("p0015".into())),
    });
    updated(&s.events);
    let split = sense(&s.results);
    assert_eq!(split.segments.len(), 9);
    assert!(split.segments[2].split_by_user);

    // Six conversations had two topics; with half as many segments again a full analysis
    // ran, and the nine segments have three, one per subject, the first under its old number.
    let used = |sense: &ChatSense| {
        sense
            .specific
            .iter()
            .filter(|t| !t.segments.is_empty())
            .count()
    };
    assert_eq!(used(&split), 3);
    // Analysed from scratch again: the same result, so nothing to report.
    s.worker.send(Request::Reanalyse("c".into()));
    std::thread::sleep(Duration::from_millis(1500));
    s.worker.stop();
    assert!(s.events.try_recv().is_err());
    assert_eq!(sense(&s.results), split);
}

#[test]
fn stored_results_show_at_once_and_carry_on() {
    let s = setup(6);
    load(&s.worker, HashMap::new());
    updated(&s.events);
    let stored = {
        let sense = sense(&s.results);
        StoredChat::of(&sense, 0, sense.segments.len(), 0)
    };
    s.worker.stop();

    // A restart with one more conversation: the stored result first, then the update.
    let s = setup(7);
    s.worker.send(Request::Active(Some("c".into())));
    load(&s.worker, [("c".into(), stored)].into());
    updated(&s.events);
    assert_eq!(sense(&s.results).segments.len(), 6);
    updated(&s.events);
    assert_eq!(sense(&s.results).segments.len(), 7);
    s.worker.stop();
}
