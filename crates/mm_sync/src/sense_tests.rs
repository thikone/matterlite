// SPDX-License-Identifier: AGPL-3.0-only

use std::time::Duration;

use mm_model::{Channel, ChannelMember, PostList, User};
use mm_sense::TitleSource;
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
    setup_with(conversations, None)
}

fn setup_with(conversations: usize, export: Option<PathBuf>) -> Setup {
    setup_full(conversations, export, None)
}

fn setup_full(
    conversations: usize,
    export: Option<PathBuf>,
    embedder: Option<EmbedderLoader>,
) -> Setup {
    let mut store = store();
    add_posts(&mut store, 0, conversations);
    let store = SharedStore::new(RwLock::new(store));
    let results = SharedSense::default();
    let (events_tx, events) = async_channel::unbounded();
    let worker = SenseWorker::start(
        store.clone(),
        results.clone(),
        None,
        events_tx,
        export,
        embedder,
        SenseModes::default(),
    );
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
        labels: HashMap::new(),
        vectors: HashMap::new(),
        answers: HashMap::new(),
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

/// Every chat in `default` mode.
fn modes(default: ChatMode) -> SenseModes {
    SenseModes {
        default,
        ..SenseModes::default()
    }
}

/// Waits until `check` holds for the results.
fn until(
    results: &SharedSense,
    what: &str,
    check: impl Fn(&HashMap<ChannelId, Arc<ChatSense>>) -> bool,
) {
    let deadline = Instant::now() + WAIT;
    while !check(&results.read().unwrap()) {
        assert!(Instant::now() < deadline, "{what}");
        std::thread::sleep(Duration::from_millis(20));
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

    // A restart with one more conversation: the stored result first, then the update. Two
    // updates say so; the results are shared, so what is read after the first may already
    // be the second (a fast machine analyses 70 posts while the test waits for the event).
    let s = setup(7);
    s.worker.send(Request::Active(Some("c".into())));
    load(&s.worker, [("c".into(), stored)].into());
    updated(&s.events);
    assert!(matches!(sense(&s.results).segments.len(), 6 | 7));
    updated(&s.events);
    assert_eq!(sense(&s.results).segments.len(), 7);
    s.worker.stop();
}

#[test]
fn corrections_are_exported_and_restored_into_an_empty_cache() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sense.json");
    let s = setup_with(6, Some(path.clone()));
    s.worker.send(Request::Active(Some("c".into())));
    load(&s.worker, HashMap::new());
    updated(&s.events);
    assert_eq!(sense(&s.results).segments.len(), 6);
    s.worker.send(Request::Correct {
        channel: "c".into(),
        change: SenseChange::Set(Correction::Start("p0015".into())),
    });
    s.worker.send(Request::Correct {
        channel: "c".into(),
        change: SenseChange::Set(Correction::Title("p0016".into(), "Valves".into())),
    });
    updated(&s.events);
    s.worker.stop();
    let saved = parse_export(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(saved.corrections[&ChannelId::from("c")].list().len(), 2);

    // A fresh cache (no corrections): they come back from the file.
    let s = setup_with(6, Some(path));
    s.worker.send(Request::Active(Some("c".into())));
    load(&s.worker, HashMap::new());
    updated(&s.events);
    let restored = sense(&s.results);
    s.worker.stop();
    assert_eq!(restored.segments.len(), 7);
    assert!(restored.segments[2].split_by_user);
    assert_eq!(restored.segments[2].title, "Valves");
}

#[test]
fn the_export_reads_back_what_it_wrote() {
    let mut c = Corrections::default();
    c.set(Correction::Start("a".into()));
    c.set(Correction::Join("b".into()));
    c.set(Correction::Title("a".into(), "Q3 \"plans\"".into()));
    c.set(Correction::Label(
        "d".into(),
        LabelChoice {
            label: "Work".into(),
            topic: Some("CI".into()),
        },
    ));
    let chats: HashMap<ChannelId, Corrections> =
        [("c".into(), c), ("empty".into(), Corrections::default())].into();
    let set = LabelSet {
        labels: vec![
            Label {
                name: "Work".into(),
                description: "build \"release\" CI".into(),
                catch_all: false,
            },
            Label {
                name: "Other".into(),
                description: String::new(),
                catch_all: true,
            },
        ],
    };
    let labels: HashMap<ChannelId, LabelSet> =
        [("c".into(), set), ("none".into(), LabelSet::default())].into();
    let text = export_text(&chats, &labels);
    let back = parse_export(&text).unwrap();
    assert_eq!(back.corrections.len(), 1);
    assert_eq!(
        back.corrections[&ChannelId::from("c")],
        chats[&ChannelId::from("c")]
    );
    assert_eq!(back.labels.len(), 1);
    assert_eq!(
        back.labels[&ChannelId::from("c")],
        labels[&ChannelId::from("c")]
    );
    assert!(parse_export("not json").is_none());
    // A file from before label sets.
    let old = parse_export(r#"{"version": 1, "corrections": {}}"#).unwrap();
    assert_eq!(old, Saved::default());
}

#[test]
fn a_split_of_a_stored_result_restores_it_first() {
    let s = setup(6);
    load(&s.worker, HashMap::new());
    updated(&s.events);
    let stored = {
        let sense = sense(&s.results);
        StoredChat::of(&sense, 0, sense.segments.len(), 0)
    };
    s.worker.stop();

    // After a restart the chat is current, so the split is the first thing that analyses it:
    // the stored result is restored with the new start applied.
    let s = setup(6);
    s.worker.send(Request::Active(Some("c".into())));
    load(&s.worker, [("c".into(), stored)].into());
    updated(&s.events);
    s.worker.send(Request::Correct {
        channel: "c".into(),
        change: SenseChange::Set(Correction::Start("p0015".into())),
    });
    updated(&s.events);
    let split = sense(&s.results);
    s.worker.stop();
    assert_eq!(split.segments.len(), 7);
    assert!(split.segments[2].split_by_user);
}

#[test]
fn a_correction_newer_than_the_stored_result_is_applied_at_load() {
    let s = setup(6);
    load(&s.worker, HashMap::new());
    updated(&s.events);
    let stored = {
        let sense = sense(&s.results);
        StoredChat::of(&sense, 0, sense.segments.len(), 0)
    };
    s.worker.stop();

    // The split was stored, but the app stopped before its analysis was.
    let s = setup(6);
    s.worker.send(Request::Active(Some("c".into())));
    s.worker.send(Request::Load {
        stored: [("c".into(), stored)].into(),
        corrections: [(
            "c".into(),
            Corrections {
                starts: ["p0015".into()].into(),
                ..Corrections::default()
            },
        )]
        .into(),
        labels: HashMap::new(),
        vectors: HashMap::new(),
        answers: HashMap::new(),
    });
    updated(&s.events);
    // Shown at once with the split, then analysed again.
    assert_eq!(sense(&s.results).segments.len(), 7);
    updated(&s.events);
    let split = sense(&s.results);
    s.worker.stop();
    assert_eq!(split.segments.len(), 7);
    assert!(split.segments[2].split_by_user);
}

fn labels() -> LabelSet {
    LabelSet {
        labels: vec![
            Label {
                name: "Plumbing".into(),
                description: "pump valve tank".into(),
                catch_all: false,
            },
            Label {
                name: "Other".into(),
                description: String::new(),
                catch_all: true,
            },
        ],
    }
}

#[test]
fn a_label_set_relabels_the_chat_and_is_exported() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sense.json");
    let s = setup_with(6, Some(path.clone()));
    s.worker.send(Request::Active(Some("c".into())));
    load(&s.worker, HashMap::new());
    updated(&s.events);
    let before = sense(&s.results);
    assert_eq!(before.labels, None);
    s.worker.send(Request::Labels {
        channel: "c".into(),
        labels: Some(labels()),
    });
    updated(&s.events);
    let after = sense(&s.results);
    // The same segments, filed under the labels: pumps, then the rest.
    let starts = |s: &ChatSense| s.segments.iter().map(|s| s.span.start).collect::<Vec<_>>();
    assert_eq!(starts(&after), starts(&before));
    let broad: Vec<usize> = after.segments.iter().map(|s| s.broad).collect();
    assert_eq!(broad, [0, 1, 1, 0, 1, 1]);
    assert_eq!(after.labels, Some(labels()));
    s.worker.stop();
    let saved = parse_export(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(saved.labels[&ChannelId::from("c")], labels());

    // A fresh cache gets the set back from the file.
    let s = setup_with(6, Some(path));
    s.worker.send(Request::Active(Some("c".into())));
    load(&s.worker, HashMap::new());
    updated(&s.events);
    let restored = sense(&s.results);
    // Removing the set gives the discovered topics back.
    s.worker.send(Request::Labels {
        channel: "c".into(),
        labels: None,
    });
    updated(&s.events);
    let plain = sense(&s.results);
    s.worker.stop();
    assert_eq!(restored.labels, Some(labels()));
    assert_eq!(plain.labels, None);
    assert_eq!(starts(&plain), starts(&before));
}

/// A stand-in for the model: words hashed into 16 dimensions, normalised; it fails on "boom".
struct HashEmbedder;

impl TextEmbedder for HashEmbedder {
    fn model_id(&self) -> &str {
        "hash"
    }

    fn embed(&mut self, text: &str) -> Result<Vec<f32>, EmbedError> {
        if text.contains("boom") {
            return Err(EmbedError::Runtime("boom".into()));
        }
        let mut v = [0.0f32; 16];
        for word in text.split_whitespace() {
            v[(text_hash(word) as u64 % 16) as usize] += 1.0;
        }
        let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-6);
        Ok(v.iter().map(|x| x / norm).collect())
    }
}

fn hash_embedder() -> Option<EmbedderLoader> {
    Some(Box::new(|| {
        Ok(Box::new(HashEmbedder) as Box<dyn TextEmbedder>)
    }))
}

/// The next event of the chat that `pick` takes, skipping others.
fn next<T>(events: &async_channel::Receiver<Event>, pick: impl Fn(&Event) -> Option<T>) -> T {
    let deadline = Instant::now() + WAIT;
    loop {
        match events.try_recv() {
            Ok(event) => {
                if let Some(found) = pick(&event) {
                    return found;
                }
            }
            Err(_) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
            Err(_) => panic!("no such event"),
        }
    }
}

#[test]
fn a_small_chat_is_embedded_at_once() {
    let s = setup_full(6, None, hash_embedder());
    s.worker.send(Request::Active(Some("c".into())));
    load(&s.worker, HashMap::new());
    updated(&s.events);
    let first = sense(&s.results);
    // New posts are embedded and folded in, at the embedding level.
    add_posts(&mut s.store.write().unwrap(), 6, 7);
    s.worker.send(Request::Changed(vec!["c".into()]));
    updated(&s.events);
    let second = sense(&s.results);
    s.worker.stop();
    assert_eq!(first.level, Level::Embedding);
    assert_eq!(first.segments.len(), 6);
    assert_eq!((second.level, second.segments.len()), (Level::Embedding, 7));
}

#[test]
fn a_big_chat_shows_the_no_model_result_while_it_is_embedded() {
    // 250 messages: more than are embedded at once.
    let s = setup_full(25, None, hash_embedder());
    s.worker.send(Request::Active(Some("c".into())));
    load(&s.worker, HashMap::new());
    // A result before the embedding's progress: the no-model one (the results are shared,
    // so reading them here could already give the embedded one).
    let first = next(&s.events, |event| match event {
        Event::SenseUpdated { .. } => Some(true),
        Event::SenseProgress { .. } => Some(false),
        _ => None,
    });
    let progress = next(&s.events, |event| match event {
        Event::SenseProgress { done, total, .. } => Some((*done, *total)),
        _ => None,
    });
    updated(&s.events);
    let embedded = sense(&s.results);
    s.worker.stop();
    assert!(first, "no result before the embedding");
    assert_eq!(progress, (250, 250));
    assert_eq!(embedded.level, Level::Embedding);
    assert_eq!(embedded.segments.len(), 25);
}

#[test]
fn without_a_working_model_chats_are_analysed_without_one() {
    let missing: Option<EmbedderLoader> =
        Some(Box::new(|| Err(EmbedError::Missing("models".into()))));
    let s = setup_full(6, None, missing);
    s.worker.send(Request::Active(Some("c".into())));
    load(&s.worker, HashMap::new());
    updated(&s.events);
    let words = sense(&s.results);
    s.worker.stop();
    assert_eq!(words.level, Level::Words);

    // A model that fails on a message: words from then on.
    let s = setup_full(6, None, hash_embedder());
    s.worker.send(Request::Active(Some("c".into())));
    load(&s.worker, HashMap::new());
    updated(&s.events);
    s.store.write().unwrap().add_posts(
        &"c".into(),
        &serde_json::from_value(json!({
            "order": ["boom"],
            "posts": {"boom": {"id": "boom", "channel_id": "c", "user_id": "me",
                "create_at": 99 * 3_600_000, "message": "boom goes the pump"}},
            "next_post_id": "", "prev_post_id": ""
        }))
        .unwrap(),
        PageRequest::Newest,
    );
    s.worker.send(Request::Changed(vec!["c".into()]));
    updated(&s.events);
    let after = sense(&s.results);
    s.worker.stop();
    assert_eq!(after.level, Level::Words);
}

/// A mock OpenAI-compatible server answering every question with `body` (its runtime kept
/// alive with it), and the setup pointing at it.
fn llm_server(
    status: u16,
    body: Value,
) -> (tokio::runtime::Runtime, wiremock::MockServer, LlmSetup) {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    let server = runtime.block_on(async {
        let server = wiremock::MockServer::start().await;
        wiremock::Mock::given(wiremock::matchers::method("POST"))
            .respond_with(wiremock::ResponseTemplate::new(status).set_body_json(body))
            .mount(&server)
            .await;
        server
    });
    let setup = LlmSetup {
        endpoint: mm_sense::llm::Endpoint {
            protocol: mm_sense::llm::Protocol::OpenAi,
            url: format!("{}/v1", server.uri()),
            model: "test".into(),
            api_key: None,
        },
        tasks: LlmTasks {
            titles: true,
            ..LlmTasks::default()
        },
        consented: false,
    };
    (runtime, server, setup)
}

fn requests(runtime: &tokio::runtime::Runtime, server: &wiremock::MockServer) -> usize {
    runtime
        .block_on(server.received_requests())
        .map_or(0, |r| r.len())
}

#[test]
fn titles_come_from_the_language_model_once_it_is_allowed() {
    let answer =
        json!({"choices": [{"message": {"content": "{\"title\": \"Pumps and valves\"}"}}]});
    let (runtime, server, llm) = llm_server(200, answer);
    let s = setup(6);
    s.worker.send(Request::Active(Some("c".into())));
    s.worker.send(Request::Modes(modes(ChatMode::Llm)));
    load(&s.worker, HashMap::new());
    // Set up but not allowed: nothing is sent.
    s.worker.send(Request::Llm(Some(llm.clone())));
    updated(&s.events);
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(requests(&runtime, &server), 0);
    assert!(
        sense(&s.results)
            .segments
            .iter()
            .all(|seg| seg.title_source != TitleSource::Llm)
    );
    // Allowed: titles, then topic names, as they come.
    s.worker.send(Request::Llm(Some(LlmSetup {
        consented: true,
        ..llm.clone()
    })));
    let deadline = Instant::now() + WAIT;
    let named = loop {
        let sense = sense(&s.results);
        if sense.specific.iter().any(|t| t.name == "Pumps and valves") {
            break sense;
        }
        assert!(Instant::now() < deadline, "no topic names");
        std::thread::sleep(Duration::from_millis(20));
    };
    assert!(
        named
            .segments
            .iter()
            .all(|seg| seg.title == "Pumps and valves" && seg.title_source == TitleSource::Llm)
    );
    // A chat set to the embedding alone goes back to its own titles and asks nothing more.
    s.worker.send(Request::Modes(modes(ChatMode::Embedding)));
    let deadline = Instant::now() + WAIT;
    while sense(&s.results).segments[0].title_source == TitleSource::Llm {
        assert!(Instant::now() < deadline, "still the model's titles");
        std::thread::sleep(Duration::from_millis(20));
    }
    // Counted once the mode is in: a name asked for just before it may still have
    // arrived (it did on a loaded Linux run).
    let asked = requests(&runtime, &server);
    std::thread::sleep(Duration::from_millis(300));
    s.worker.stop();
    assert_eq!(requests(&runtime, &server), asked);
    // Identical segments ask once: one question per distinct excerpt, then the names.
    assert!(asked <= 6 + 3 + 3, "{asked}");
}

#[test]
fn a_failing_model_is_paused() {
    let (runtime, server, llm) = llm_server(500, json!({"error": {"type": "server_error"}}));
    let s = setup(6);
    s.worker.send(Request::Active(Some("c".into())));
    s.worker.send(Request::Modes(modes(ChatMode::Llm)));
    load(&s.worker, HashMap::new());
    s.worker.send(Request::Llm(Some(LlmSetup {
        consented: true,
        ..llm
    })));
    let error = next(&s.events, |event| match event {
        Event::SenseLlm {
            error: Some(error), ..
        } => Some(error.clone()),
        _ => None,
    });
    std::thread::sleep(Duration::from_millis(300));
    s.worker.stop();
    assert_eq!(error, "HTTP 500 server_error");
    assert_eq!(requests(&runtime, &server), 3);
}

#[test]
fn a_language_model_labels_the_chat_and_suggests_labels() {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    let reply = |data: Value| {
        wiremock::ResponseTemplate::new(200).set_body_json(json!({
            "choices": [{"message": {"content": data.to_string()}}],
        }))
    };
    let server = runtime.block_on(async {
        let server = wiremock::MockServer::start().await;
        wiremock::Mock::given(wiremock::matchers::body_string_contains("Propose up to 6"))
            .respond_with(reply(json!({"labels": [
                {"name": "Gardening", "description": "hedge frost compost", "segments": [2, 5]},
            ]})))
            .with_priority(1)
            .mount(&server)
            .await;
        // Every segment to the catch-all.
        let all: Vec<Value> = (0..6)
            .map(|k| json!({"segment": k, "label": "Other"}))
            .collect();
        wiremock::Mock::given(wiremock::matchers::method("POST"))
            .respond_with(reply(json!({"assignments": all})))
            .mount(&server)
            .await;
        server
    });
    let s = setup(6);
    s.worker.send(Request::Active(Some("c".into())));
    s.worker.send(Request::Modes(modes(ChatMode::Llm)));
    load(&s.worker, HashMap::new());
    updated(&s.events);
    s.worker.send(Request::Labels {
        channel: "c".into(),
        labels: Some(labels()),
    });
    updated(&s.events);
    assert_eq!(sense(&s.results).segments[0].broad, 0);
    s.worker.send(Request::Llm(Some(LlmSetup {
        endpoint: mm_sense::llm::Endpoint {
            protocol: mm_sense::llm::Protocol::OpenAi,
            url: format!("{}/v1", server.uri()),
            model: "test".into(),
            api_key: None,
        },
        tasks: LlmTasks {
            labels: true,
            ..LlmTasks::default()
        },
        consented: true,
    })));
    let deadline = Instant::now() + WAIT;
    while sense(&s.results).segments.iter().any(|seg| seg.broad != 1) {
        assert!(Instant::now() < deadline, "not labelled by the model");
        std::thread::sleep(Duration::from_millis(20));
    }
    s.worker.send(Request::Suggest("c".into()));
    let suggestions = next(&s.events, |event| match event {
        Event::SenseSuggestions { result, .. } => Some(result.clone()),
        _ => None,
    });
    // Asked again: from the cache.
    s.worker.send(Request::Suggest("c".into()));
    let again = next(&s.events, |event| match event {
        Event::SenseSuggestions { result, .. } => Some(result.clone()),
        _ => None,
    });
    let asked = runtime
        .block_on(server.received_requests())
        .map_or(0, |r| r.len());
    s.worker.stop();
    let suggestions = suggestions.unwrap();
    assert_eq!(suggestions.len(), 1);
    assert_eq!(suggestions[0].name, "Gardening");
    assert_eq!(again.unwrap(), suggestions);
    // One labelling batch and one suggestion.
    assert_eq!(asked, 2);
}

#[test]
fn a_language_model_segments_and_groups_the_chat() {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    let reply = |data: Value| {
        wiremock::ResponseTemplate::new(200).set_body_json(json!({
            "choices": [{"message": {"content": data.to_string()}}],
        }))
    };
    let server = runtime.block_on(async {
        let server = wiremock::MockServer::start().await;
        wiremock::Mock::given(wiremock::matchers::body_string_contains(
            "You split a chat log",
        ))
        .respond_with(reply(json!({"segments": [
            {"start": 0, "title": "Pumps and pizza"},
            {"start": 30, "title": "Second half"},
        ]})))
        .mount(&server)
        .await;
        wiremock::Mock::given(wiremock::matchers::body_string_contains("You organise"))
            .respond_with(reply(json!({"groups": [
                {"name": "Everyday", "topics": [{"name": "Chatter", "segments": [0, 1]}]},
            ]})))
            .mount(&server)
            .await;
        server
    });
    let s = setup(6);
    s.worker.send(Request::Active(Some("c".into())));
    s.worker.send(Request::Modes(modes(ChatMode::Llm)));
    load(&s.worker, HashMap::new());
    updated(&s.events);
    assert_eq!(sense(&s.results).segments.len(), 6);
    s.worker.send(Request::Llm(Some(LlmSetup {
        endpoint: mm_sense::llm::Endpoint {
            protocol: mm_sense::llm::Protocol::OpenAi,
            url: format!("{}/v1", server.uri()),
            model: "test".into(),
            api_key: None,
        },
        tasks: LlmTasks {
            titles: true,
            segments: true,
            ..LlmTasks::default()
        },
        consented: true,
    })));
    let deadline = Instant::now() + WAIT;
    let grouped = loop {
        let sense = sense(&s.results);
        if sense.specific.iter().any(|t| t.name == "Chatter") {
            break sense;
        }
        assert!(Instant::now() < deadline, "not segmented by the model");
        std::thread::sleep(Duration::from_millis(20));
    };
    let asked = runtime
        .block_on(server.received_requests())
        .map_or(0, |r| r.len());
    s.worker.stop();
    let starts: Vec<usize> = grouped.segments.iter().map(|seg| seg.span.start).collect();
    assert_eq!(starts, [0, 30]);
    assert_eq!(grouped.segments[1].title, "Second half");
    assert_eq!(grouped.segments[1].title_source, TitleSource::Llm);
    assert_eq!(grouped.broad[grouped.segments[0].broad].name, "Everyday");
    // One window and the grouping; the model's titles and names aren't asked again.
    assert_eq!(asked, 2);
}

#[test]
fn a_chat_turned_off_loses_its_analysis_until_it_is_on_again() {
    let s = setup_full(6, None, hash_embedder());
    s.worker.send(Request::Active(Some("c".into())));
    load(&s.worker, HashMap::new());
    updated(&s.events);
    assert_eq!(sense(&s.results).level, Level::Embedding);
    let off = SenseModes {
        chats: [("c".into(), ChatMode::Off)].into(),
        ..SenseModes::default()
    };
    s.worker.send(Request::Modes(off));
    until(&s.results, "still analysed", |results| results.is_empty());
    // New posts in a chat that is off aren't analysed.
    add_posts(&mut s.store.write().unwrap(), 6, 7);
    s.worker.send(Request::Changed(vec!["c".into()]));
    std::thread::sleep(Duration::from_millis(600));
    assert!(s.results.read().unwrap().is_empty());
    // Words: analysed again, without the embedding model.
    s.worker.send(Request::Modes(SenseModes {
        chats: [("c".into(), ChatMode::Words)].into(),
        ..SenseModes::default()
    }));
    until(&s.results, "not analysed with words", |results| {
        results
            .get(&ChannelId::from("c"))
            .is_some_and(|sense| sense.level == Level::Words && sense.segments.len() == 7)
    });
    // Sense switched off turns every chat off.
    s.worker.send(Request::Modes(SenseModes {
        enabled: false,
        ..SenseModes::default()
    }));
    until(&s.results, "still analysed", |results| results.is_empty());
    s.worker.stop();
}

#[test]
fn chats_in_words_mode_never_load_the_embedding_model() {
    let loaded = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let flag = loaded.clone();
    let loader: EmbedderLoader = Box::new(move || {
        flag.store(true, std::sync::atomic::Ordering::SeqCst);
        Ok(Box::new(HashEmbedder) as Box<dyn TextEmbedder>)
    });
    let s = setup_full(6, None, Some(loader));
    s.worker.send(Request::Modes(modes(ChatMode::Words)));
    s.worker.send(Request::Active(Some("c".into())));
    load(&s.worker, HashMap::new());
    updated(&s.events);
    let words = sense(&s.results);
    assert_eq!(words.level, Level::Words);
    assert!(!loaded.load(std::sync::atomic::Ordering::SeqCst));
    // The chat set to the embedding: the model loads, and the chat is analysed with it.
    s.worker.send(Request::Modes(SenseModes {
        chats: [("c".into(), ChatMode::Embedding)].into(),
        ..modes(ChatMode::Words)
    }));
    until(&s.results, "not embedded", |results| {
        results
            .get(&ChannelId::from("c"))
            .is_some_and(|sense| sense.level == Level::Embedding)
    });
    s.worker.stop();
    assert!(loaded.load(std::sync::atomic::Ordering::SeqCst));
}
