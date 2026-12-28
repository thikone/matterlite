// SPDX-License-Identifier: AGPL-3.0-only

//! The engine against a mock server that answers with the responses captured from the test
//! server (`mm_model/fixtures/captured`). The WebSocket upgrade fails against the mock, so
//! these runs are "online over REST, offline over WebSocket".

use std::path::Path;
use std::time::Duration;

use mm_api::ServerUrl;
use mm_cache::Cache;
use mm_model::{ChannelId, PostId, SessionToken};
use mm_sync::{Command, EngineConfig, EngineHandle, Event};
use serde_json::{Value, json};
use wiremock::matchers::{body_partial_json, method, path, path_regex};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

const ALICE: &str = "y5uhpy7zmpdi9q5kgnuwaa34sy";
const WAIT: Duration = Duration::from_secs(15);

macro_rules! captured {
    ($name:literal) => {
        include_str!(concat!("../../mm_model/fixtures/captured/", $name))
    };
}

fn json_body(text: &str) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_raw(text.to_owned(), "application/json")
}

fn dev_channel() -> String {
    let channels: Vec<Value> = serde_json::from_str(captured!("channels.json")).unwrap();
    channels
        .iter()
        .find(|channel| channel["name"] == "dev")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned()
}

/// Raises the process's limit of open files to what the tests need side by side. Each has two
/// Tokio runtimes (a kqueue per worker on macOS), its sockets and the cache's files, about 24
/// descriptors, and macOS starts a process with 256: over it, requests fail and tests can't end.
#[cfg(unix)]
fn raise_open_file_limit() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        const WANTED: libc::rlim_t = 4096;
        let mut limit = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        // SAFETY: `limit` is a valid `rlimit` for `getrlimit` to fill and `setrlimit` to read.
        unsafe {
            if libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) == 0 && limit.rlim_cur < WANTED {
                limit.rlim_cur = WANTED.min(limit.rlim_max);
                libc::setrlimit(libc::RLIMIT_NOFILE, &limit);
            }
        }
    });
}

/// A mock server. Every test starts with one, so the first raises the open-file limit.
async fn mock_server() -> MockServer {
    #[cfg(unix)]
    raise_open_file_limit();
    MockServer::start().await
}

async fn server() -> MockServer {
    let server = mock_server().await;
    let get = |route: &str, body: &str| {
        Mock::given(method("GET"))
            .and(path(format!("/api/v4{route}")))
            .respond_with(json_body(body))
    };
    for (route, body) in [
        ("/config/client", captured!("config_client.json")),
        ("/license/client", captured!("license_client.json")),
        ("/users/me", captured!("user_me.json")),
        ("/users/me/preferences", captured!("preferences.json")),
        ("/users/me/teams", captured!("teams.json")),
        ("/users/me/teams/members", captured!("team_members.json")),
        ("/users/me/teams/unread", captured!("team_unreads.json")),
        ("/users/me/channels", captured!("channels.json")),
    ] {
        get(route, body).mount(&server).await;
    }
    Mock::given(method("GET"))
        .and(path(format!("/api/v4/users/{ALICE}/channel_members")))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_raw(captured!("channel_members.ndjson"), "application/x-ndjson"),
        )
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path_regex(
            r"^/api/v4/users/[a-z0-9]+/teams/[a-z0-9]+/channels/categories$",
        ))
        .respond_with(json_body(captured!("sidebar_categories.json")))
        .mount(&server)
        .await;
    for (route, body) in [
        ("/roles/names", captured!("roles.json")),
        ("/users/ids", captured!("users.json")),
        ("/users/status/ids", captured!("statuses.json")),
    ] {
        Mock::given(method("POST"))
            .and(path(format!("/api/v4{route}")))
            .respond_with(json_body(body))
            .mount(&server)
            .await;
    }
    Mock::given(method("PUT"))
        .and(path_regex(r"^/api/v4/users/[a-z0-9]+/preferences$"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"status": "OK"})))
        .mount(&server)
        .await;
    let dev = dev_channel();
    Mock::given(method("GET"))
        .and(path(format!(
            "/api/v4/users/{ALICE}/channels/{dev}/posts/unread"
        )))
        .respond_with(json_body(captured!("dev_posts.json")))
        .mount(&server)
        .await;
    // `#dev` answers every page request with the captured page; other channels are empty.
    Mock::given(method("GET"))
        .and(path(format!("/api/v4/channels/{dev}/posts")))
        .respond_with(json_body(captured!("dev_posts.json")))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path_regex(r"^/api/v4/channels/[a-z0-9]+/posts$"))
        .respond_with(json_body(
            r#"{"order": [], "posts": {}, "next_post_id": "", "prev_post_id": ""}"#,
        ))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/v4/channels/members/me/view"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"status": "OK"})))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/v4/posts"))
        .respond_with(|request: &Request| {
            let body: Value = serde_json::from_slice(&request.body).unwrap();
            ResponseTemplate::new(201).set_body_json(json!({
                "id": "realpost00000000000000000a",
                "channel_id": body["channel_id"],
                "user_id": ALICE,
                "message": body["message"],
                "pending_post_id": body["pending_post_id"],
                "create_at": 1_900_000_000_000_i64,
                "update_at": 1_900_000_000_000_i64,
            }))
        })
        .mount(&server)
        .await;
    server
}

fn start(server: &MockServer, dir: &Path, known_user: bool) -> EngineHandle {
    let mut config = EngineConfig::new(
        ServerUrl::parse(&server.uri()).unwrap(),
        SessionToken::new("token"),
        dir.to_owned(),
    );
    if known_user {
        config.user_id = Some(ALICE.into());
    }
    mm_sync::start(config)
}

/// A first start that fills the cache (a shutdown before the server answers stops at once).
async fn bootstrap(server: &MockServer, dir: &Path) {
    let engine = start(server, dir, false);
    until(&engine, |event| matches!(event, Event::Ready { .. })).await;
    engine.shutdown();
}

/// Events until one matches; all of them, in order. Panics when none matched within [`WAIT`],
/// however many came: the engine's periodic events would keep a wait for each event alive for
/// ever.
async fn until(engine: &EngineHandle, matches: impl Fn(&Event) -> bool) -> Vec<Event> {
    let deadline = tokio::time::Instant::now() + WAIT;
    let mut seen = Vec::new();
    loop {
        let event = tokio::time::timeout_at(deadline, engine.events().recv())
            .await
            .unwrap_or_else(|_| panic!("timed out; events so far: {seen:#?}"))
            .unwrap();
        let done = matches(&event);
        seen.push(event);
        if done {
            return seen;
        }
    }
}

/// A channel's posts answered in pages as the server does: the newest `per_page` (or
/// `limit_before` for the unread posts), or those before `before`.
#[derive(Clone)]
struct PagedPosts {
    /// Newest first.
    order: Vec<String>,
    posts: serde_json::Map<String, Value>,
}

impl wiremock::Respond for PagedPosts {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let query = |key: &str| {
            request
                .url
                .query_pairs()
                .find(|(name, _)| name == key)
                .map(|(_, value)| value.into_owned())
        };
        let per_page = query("per_page")
            .or_else(|| query("limit_before"))
            .and_then(|value| value.parse::<usize>().ok())
            .unwrap_or(60);
        let start = match query("before") {
            Some(before) => match self.order.iter().position(|id| *id == before) {
                Some(at) => at + 1,
                None => self.order.len(),
            },
            None => 0,
        };
        let page: Vec<String> = self
            .order
            .iter()
            .skip(start)
            .take(per_page)
            .cloned()
            .collect();
        let posts: serde_json::Map<String, Value> = page
            .iter()
            .filter_map(|id| self.posts.get(id).map(|post| (id.clone(), post.clone())))
            .collect();
        let prev = self
            .order
            .get(start + page.len())
            .filter(|_| !page.is_empty())
            .cloned()
            .unwrap_or_default();
        ResponseTemplate::new(200).set_body_json(json!({
            "order": page, "posts": posts, "next_post_id": "", "prev_post_id": prev
        }))
    }
}

/// Waits for changes until the store satisfies `done`. Panics when it doesn't within [`WAIT`],
/// whatever events come meanwhile.
async fn until_store(engine: &EngineHandle, done: impl Fn(&mm_store::Store) -> bool) {
    let deadline = tokio::time::Instant::now() + WAIT;
    loop {
        if done(&engine.store().read().unwrap()) {
            return;
        }
        tokio::time::timeout_at(deadline, engine.events().recv())
            .await
            .expect("timed out waiting for the store")
            .unwrap();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn first_start_bootstraps_and_fills_the_cache() {
    let server = server().await;
    let dir = tempfile::tempdir().unwrap();
    let engine = start(&server, dir.path(), false);
    let events = until(&engine, |event| matches!(event, Event::Ready { .. })).await;
    assert!(!events.contains(&Event::Hydrated), "nothing cached yet");
    assert!(events.contains(&Event::Ready { resumed: false }));
    {
        let store = engine.store().read().unwrap();
        assert_eq!(store.me.as_str(), ALICE);
        assert_eq!(store.teams.len(), 2);
        assert!(store.crt_enabled());
    }
    // The unread DMs got their show preference (`direct_channel_show`).
    let saved: Vec<Value> = server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .filter(|request| request.method == wiremock::http::Method::PUT)
        .map(|request| serde_json::from_slice(&request.body).unwrap())
        .collect();
    assert_eq!(saved.len(), 1);
    assert!(
        saved[0]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["category"] == "direct_channel_show")
    );
    engine.shutdown();

    // Everything is in the cache now.
    let cache_dir = std::fs::read_dir(dir.path())
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let (mut cache, _) = Cache::open(&cache_dir.join("cache.sqlite")).unwrap();
    let hydrated = cache.hydrate().unwrap().unwrap();
    assert_eq!(hydrated.teams.len(), 2);
    assert_eq!(hydrated.channels.len(), 16);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_known_account_draws_from_the_cache_first() {
    let server = server().await;
    let dir = tempfile::tempdir().unwrap();
    bootstrap(&server, dir.path()).await;

    let engine = start(&server, dir.path(), true);
    let events = until(&engine, |event| matches!(event, Event::Ready { .. })).await;
    assert!(matches!(events[0], Event::CacheOpened(_)), "{events:#?}");
    assert_eq!(events[1], Event::Hydrated, "{events:#?}");
    // The WebSocket is down (the mock has none), so the saved session can't resume.
    assert!(events.contains(&Event::Ready { resumed: false }));
    engine.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn opening_a_channel_loads_the_unread_window_and_marks_it_read() {
    let server = server().await;
    let dir = tempfile::tempdir().unwrap();
    let engine = start(&server, dir.path(), false);
    until(&engine, |event| matches!(event, Event::Ready { .. })).await;
    let dev = ChannelId::new(dev_channel());
    assert!(
        engine
            .store()
            .read()
            .unwrap()
            .channel_unread(&dev)
            .unwrap()
            .is_unread()
    );

    engine.send(Command::OpenChannel(dev.clone()));
    let events = until(&engine, |event| {
        matches!(event, Event::ChannelOpened { .. })
    })
    .await;
    assert!(events.iter().any(
        |event| matches!(event, Event::ChannelOpened { channel, last_viewed_at }
                if *channel == dev && *last_viewed_at > 0)
    ));
    // The page arrives from a job, after the read mark.
    until_store(&engine, |store| {
        store.timeline_posts(&dev).iter().flatten().count() == 16
    })
    .await;
    {
        let store = engine.store().read().unwrap();
        assert_eq!(store.timeline_posts(&dev).iter().flatten().count(), 16);
        assert!(!store.channel_unread(&dev).unwrap().is_unread());
    }
    // The server is told too (in the background).
    let mut viewed = false;
    for _ in 0..50 {
        viewed = server
            .received_requests()
            .await
            .unwrap()
            .iter()
            .any(|request| request.url.path() == "/api/v4/channels/members/me/view");
        if viewed {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(viewed);
    engine.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_sent_post_replaces_its_pending_copy() {
    let server = server().await;
    let dir = tempfile::tempdir().unwrap();
    let engine = start(&server, dir.path(), false);
    until(&engine, |event| matches!(event, Event::Ready { .. })).await;
    let dev = ChannelId::new(dev_channel());
    engine.send(Command::OpenChannel(dev.clone()));
    until(&engine, |event| {
        matches!(event, Event::ChannelOpened { .. })
    })
    .await;

    engine.send(Command::SendPost {
        channel: dev.clone(),
        root: PostId::default(),
        message: "hello from the engine".into(),
        files: Vec::new(),
    });
    until(&engine, |event| {
        matches!(event, Event::Changed(deltas) if deltas.iter().any(|d|
            matches!(d, mm_store::StoreDelta::PostsRemoved(ids)
                if ids.iter().any(|id| id.as_str().starts_with(ALICE)))))
    })
    .await;
    {
        let store = engine.store().read().unwrap();
        assert!(store.pending.is_empty());
        // The captured page doesn't reach the newest post, so the timeline shows it below a
        // hole and the new post waits there; the store has the server's copy.
        let sent = &store.posts[&PostId::new("realpost00000000000000000a")];
        assert_eq!(sent.message, "hello from the engine");
        assert!(!store.posts.keys().any(|id| id.as_str().starts_with(ALICE)));
    }
    let sent = server
        .received_requests()
        .await
        .unwrap()
        .into_iter()
        .find(|request| request.url.path() == "/api/v4/posts")
        .unwrap();
    let body: Value = serde_json::from_slice(&sent.body).unwrap();
    assert!(
        body["pending_post_id"]
            .as_str()
            .unwrap()
            .starts_with(&format!("{ALICE}:"))
    );
    engine.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn an_expired_token_logs_out_and_keeps_the_cache() {
    let server = mock_server().await;
    Mock::given(method("GET"))
        .and(path("/api/v4/users/me"))
        .respond_with(ResponseTemplate::new(401).set_body_json(json!({
            "id": "api.context.session_expired.app_error",
            "message": "Invalid or expired session, please login again.",
            "status_code": 401
        })))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let engine = start(&server, dir.path(), true);
    let events = until(&engine, |event| *event == Event::LoggedOut).await;
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, Event::Ready { .. }))
    );
    until(&engine, |event| *event == Event::Stopped).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_429_pauses_the_sync_and_the_job_is_retried() {
    let server = server().await;
    let dev = dev_channel();
    // The first request for #dev's posts is rate limited.
    Mock::given(method("GET"))
        .and(path(format!("/api/v4/channels/{dev}/posts")))
        .respond_with(
            ResponseTemplate::new(429)
                .insert_header("Retry-After", "1")
                .set_body_string("rate limit exceeded"),
        )
        .up_to_n_times(1)
        .with_priority(1)
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let engine = start(&server, dir.path(), false);
    until(&engine, |event| matches!(event, Event::Ready { .. })).await;
    let ready = std::time::Instant::now();
    let dev_id = ChannelId::new(dev.clone());
    until_store(&engine, |store| {
        store
            .timelines
            .get(&dev_id)
            .is_some_and(|timeline| !timeline.is_empty())
    })
    .await;
    assert!(
        ready.elapsed() >= Duration::from_millis(900),
        "waited {:?}",
        ready.elapsed()
    );
    let dev_requests = server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .filter(|request| request.url.path() == format!("/api/v4/channels/{dev}/posts"))
        .count();
    assert_eq!(dev_requests, 2, "the 429 and the retry");
    engine.shutdown();
}

/// The cache file of alice on this mock server.
fn account_dir(server: &MockServer, servers: &Path) -> std::path::PathBuf {
    let url = ServerUrl::parse(&server.uri()).unwrap();
    servers.join(mm_cache::account_id(url.as_str(), &ALICE.into()))
}

fn outbox_entry(pending: &str, channel: &str, message: &str, at: i64) -> mm_cache::OutboxEntry {
    mm_cache::OutboxEntry {
        pending_post_id: pending.into(),
        channel_id: channel.into(),
        root_id: PostId::default(),
        message: message.into(),
        props: Default::default(),
        file_ids: Vec::new(),
        first_attempt_at: at,
        last_attempt_at: at,
        failed: false,
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64
}

fn town_square() -> String {
    let channels: Vec<Value> = serde_json::from_str(captured!("channels.json")).unwrap();
    channels
        .iter()
        .find(|channel| channel["name"] == "town-square")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_outbox_is_resent_or_reconciled_after_a_restart() {
    let server = server().await;
    let dir = tempfile::tempdir().unwrap();
    bootstrap(&server, dir.path()).await;

    // Three posts were being sent when the app stopped:
    let dev = dev_channel();
    let showcase: Vec<Value> = serde_json::from_str::<Value>(captured!("dev_posts.json")).unwrap()
        ["posts"]
        .as_object()
        .unwrap()
        .values()
        .filter(|post| post["message"].as_str().unwrap().starts_with("# Heading 1"))
        .cloned()
        .collect();
    let showcase_message = showcase[0]["message"].as_str().unwrap().to_owned();
    let entries = vec![
        // tried a moment ago: sent again with the same pending id;
        outbox_entry(&format!("{ALICE}:1"), &dev, "just now", now_ms() - 5_000),
        // tried long ago and on the server (the showcase post is by alice): confirmed;
        outbox_entry(
            &format!("{ALICE}:2"),
            &dev,
            &showcase_message,
            now_ms() - 3_600_000,
        ),
        // tried long ago and not on the server: failed, not re-sent.
        outbox_entry(
            &format!("{ALICE}:3"),
            &town_square(),
            "lost",
            now_ms() - 3_600_000,
        ),
    ];
    {
        let path = account_dir(&server, dir.path()).join("cache.sqlite");
        let (mut cache, _) = Cache::open(&path).unwrap();
        let ops: Vec<mm_cache::Op> = entries.into_iter().map(mm_cache::Op::PutOutbox).collect();
        cache.apply(&ops).unwrap();
    }

    let engine = start(&server, dir.path(), true);
    until(&engine, |event| matches!(event, Event::Ready { .. })).await;
    until_store(&engine, |store| {
        store.pending.len() == 1 && store.pending.values().all(|pending| pending.failed)
    })
    .await;
    {
        let store = engine.store().read().unwrap();
        assert!(store.pending.contains_key(&format!("{ALICE}:3")));
    }
    let sent: Vec<Value> = server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .filter(|request| request.url.path() == "/api/v4/posts")
        .map(|request| serde_json::from_slice(&request.body).unwrap())
        .collect();
    assert_eq!(sent.len(), 1, "{sent:#?}");
    assert_eq!(sent[0]["pending_post_id"], format!("{ALICE}:1"));
    engine.shutdown();

    // Only the failed one is left in the outbox.
    let path = account_dir(&server, dir.path()).join("cache.sqlite");
    let (mut cache, _) = Cache::open(&path).unwrap();
    let outbox = cache.outbox().unwrap();
    assert_eq!(outbox.len(), 1);
    assert_eq!(outbox[0].pending_post_id, format!("{ALICE}:3"));
    assert!(outbox[0].failed);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_reset_server_asks_and_archives_the_old_cache() {
    let server = server().await;
    let dir = tempfile::tempdir().unwrap();
    bootstrap(&server, dir.path()).await;
    let account = account_dir(&server, dir.path());
    {
        // The cache remembers a different server identity.
        let (mut cache, _) = Cache::open(&account.join("cache.sqlite")).unwrap();
        cache
            .apply(&[mm_cache::Op::Kv(
                mm_cache::kv::DIAGNOSTIC_ID.into(),
                Some("another-server".into()),
            )])
            .unwrap();
    }

    let engine = start(&server, dir.path(), true);
    let events = until(&engine, |event| *event == Event::ServerChanged).await;
    assert!(matches!(events[0], Event::CacheOpened(_)));
    assert_eq!(events[1], Event::Hydrated);
    engine.send(Command::ResolveServerChange(
        mm_sync::ServerChange::ArchiveAndStartFresh,
    ));
    until(&engine, |event| {
        matches!(event, Event::Ready { resumed: false })
    })
    .await;
    engine.shutdown();

    let archives: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .filter_map(Result::ok)
        .filter(|entry| entry.file_name().to_string_lossy().contains(".archived-"))
        .collect();
    assert_eq!(archives.len(), 1);
    // The new cache carries the new identity.
    let (mut cache, _) = Cache::open(&account.join("cache.sqlite")).unwrap();
    assert_eq!(
        cache
            .get_kv(mm_cache::kv::DIAGNOSTIC_ID)
            .unwrap()
            .as_deref(),
        Some("diagnosticidplaceholder000")
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn logout_keeps_the_data_unless_asked() {
    let server = server().await;
    Mock::given(method("POST"))
        .and(path("/api/v4/users/logout"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"status": "OK"})))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let account = account_dir(&server, dir.path());

    let engine = start(&server, dir.path(), false);
    until(&engine, |event| matches!(event, Event::Ready { .. })).await;
    engine.send(Command::Logout { delete_data: false });
    until(&engine, |event| *event == Event::Stopped).await;
    assert!(account.join("cache.sqlite").exists());
    assert_eq!(mm_cache::stored_accounts(dir.path()).len(), 1);

    let engine = start(&server, dir.path(), true);
    until(&engine, |event| matches!(event, Event::Ready { .. })).await;
    engine.send(Command::Logout { delete_data: true });
    until(&engine, |event| *event == Event::Stopped).await;
    assert!(!account.exists());
    let logouts = server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .filter(|request| request.url.path() == "/api/v4/users/logout")
        .count();
    assert_eq!(logouts, 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_access_token_account_logs_out_without_the_server() {
    let server = server().await;
    let dir = tempfile::tempdir().unwrap();
    let mut config = EngineConfig::new(
        ServerUrl::parse(&server.uri()).unwrap(),
        SessionToken::new("token"),
        dir.path().to_owned(),
    );
    config.access_token = true;
    let engine = mm_sync::start(config);
    until(&engine, |event| matches!(event, Event::Ready { .. })).await;
    engine.send(Command::Logout { delete_data: false });
    until(&engine, |event| *event == Event::Stopped).await;

    let accounts = mm_cache::stored_accounts(dir.path());
    assert!(
        accounts[0].access_token,
        "the account remembers its token kind"
    );
    let logouts = server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .filter(|request| request.url.path() == "/api/v4/users/logout")
        .count();
    assert_eq!(logouts, 0, "the token stays valid: no /users/logout");

    // A password login to the same account forgets the kind.
    let engine = start(&server, dir.path(), true);
    until(&engine, |event| matches!(event, Event::Ready { .. })).await;
    engine.shutdown();
    assert!(!mm_cache::stored_accounts(dir.path())[0].access_token);
}

#[tokio::test(flavor = "multi_thread")]
async fn offline_shows_the_cache_and_sends_nothing() {
    let server = server().await;
    let dir = tempfile::tempdir().unwrap();
    let engine = start(&server, dir.path(), true);
    until(&engine, |event| matches!(event, Event::Ready { .. })).await;
    engine.shutdown();
    let before = server.received_requests().await.unwrap().len();

    let mut config = EngineConfig::new(
        ServerUrl::parse(&server.uri()).unwrap(),
        SessionToken::new("token"),
        dir.path().to_owned(),
    );
    config.user_id = Some(ALICE.into());
    config.offline = true;
    let engine = mm_sync::start(config);
    let events = until(&engine, |event| matches!(event, Event::Connection(_))).await;
    assert!(events.contains(&Event::Hydrated), "{events:#?}");
    assert!(!engine.store().read().unwrap().channels.is_empty());
    // Opening a chat answers from the cache; a post to send is dropped.
    let dev: ChannelId = dev_channel().into();
    engine.send(Command::OpenChannel(dev.clone()));
    until(
        &engine,
        |event| matches!(event, Event::ChannelOpened { channel, .. } if *channel == dev),
    )
    .await;
    engine.send(Command::MarkUnread {
        post: "p1".into(),
        in_thread: false,
    });
    tokio::time::sleep(Duration::from_millis(300)).await;
    engine.shutdown();
    assert_eq!(server.received_requests().await.unwrap().len(), before);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_opened_file_is_downloaded_once_and_recorded() {
    let server = server().await;
    let body = vec![7u8; 300_000];
    Mock::given(method("GET"))
        .and(path("/api/v4/files/file1"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(body.clone()))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v4/files/denied1"))
        .respond_with(ResponseTemplate::new(403))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let engine = start(&server, dir.path(), false);
    until(&engine, |event| matches!(event, Event::Ready { .. })).await;
    let dev: ChannelId = dev_channel().into();
    let file = mm_model::FileInfo {
        id: "file1".into(),
        channel_id: dev.clone(),
        post_id: "post1".into(),
        name: "notes/../report.bin".into(),
        size: body.len() as i64,
        ..mm_model::FileInfo::default()
    };
    engine.send(Command::OpenFile(Box::new(file.clone())));
    let events = until(&engine, |event| {
        matches!(event, Event::FileReady { .. } | Event::FileFailed { .. })
    })
    .await;
    let Some(Event::FileReady { id, path }) = events.last() else {
        panic!("{events:#?}");
    };
    assert_eq!(id.as_str(), "file1");
    assert_eq!(path.file_name().unwrap(), "notes_.._report.bin");
    assert!(path.starts_with(account_dir(&server, dir.path()).join("files").join("file1")));
    assert_eq!(std::fs::read(path).unwrap(), body);
    assert!(
        events
            .iter()
            .any(|event| matches!(event, Event::FileProgress { done, .. } if *done == 300_000)),
        "{events:#?}"
    );
    // On disk: answered at once, without a request (the mock expects one).
    engine.send(Command::OpenFile(Box::new(file)));
    until(&engine, |event| matches!(event, Event::FileReady { .. })).await;

    // Denied: told, not retried.
    let denied = mm_model::FileInfo {
        id: "denied1".into(),
        channel_id: dev,
        name: "secret.txt".into(),
        ..mm_model::FileInfo::default()
    };
    engine.send(Command::OpenFile(Box::new(denied)));
    let events = until(&engine, |event| matches!(event, Event::FileFailed { .. })).await;
    assert!(
        matches!(events.last(), Some(Event::FileFailed { id, .. }) if id.as_str() == "denied1")
    );
    engine.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn an_upload_is_kept_locally_indexed_and_goes_with_the_post() {
    let server = server().await;
    Mock::given(method("POST"))
        .and(path("/api/v4/files"))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({
            "file_infos": [{"id": "upload1", "name": "notes.txt", "size": 11,
                            "extension": "txt", "mime_type": "text/plain"}],
            "client_ids": ["c1"]
        })))
        .expect(1)
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let engine = start(&server, dir.path(), false);
    until(&engine, |event| matches!(event, Event::Ready { .. })).await;
    let dev = ChannelId::new(dev_channel());

    engine.send(Command::UploadFile {
        channel: dev.clone(),
        client_id: "c1".into(),
        name: "notes.txt".into(),
        source: mm_sync::UploadSource::Bytes(b"hello notes".to_vec()),
    });
    let events = until(&engine, |event| {
        matches!(event, Event::Uploaded { .. } | Event::UploadFailed { .. })
    })
    .await;
    assert!(
        events.iter().any(|event| matches!(event,
            Event::UploadProgress { client_id, done: 11, total: 11 } if client_id == "c1")),
        "{events:#?}"
    );
    let Some(Event::Uploaded { client_id, info }) = events.last() else {
        panic!("{events:#?}");
    };
    assert_eq!((client_id.as_str(), info.id.as_str()), ("c1", "upload1"));
    // The local copy: opening it needs no download.
    let local = account_dir(&server, dir.path())
        .join("files")
        .join("upload1")
        .join("notes.txt");
    assert_eq!(std::fs::read(&local).unwrap(), b"hello notes");
    // Its text goes to the content index (the mock's file info has no chat).
    until(
        &engine,
        |event| matches!(event, Event::FileIndexed(id) if id.as_str() == "upload1"),
    )
    .await;
    let mut reader =
        mm_cache::open_reader(&account_dir(&server, dir.path()).join("cache.sqlite")).unwrap();
    // Searches and coverage count it once it is in a post, not while it is only an
    // attachment chip.
    assert_eq!(
        mm_cache::text_coverage(&mut reader, None).unwrap().indexed,
        0
    );
    assert!(
        mm_cache::search_file_texts(&mut reader, "hello", None, 5)
            .unwrap()
            .is_empty()
    );
    drop(reader);
    let request = server
        .received_requests()
        .await
        .unwrap()
        .into_iter()
        .find(|request| request.url.path() == "/api/v4/files")
        .unwrap();
    let body = String::from_utf8_lossy(&request.body);
    assert!(body.find("channel_id").unwrap() < body.find("hello notes").unwrap());

    // The post carries its id, and its pending copy shows the file.
    engine.send(Command::SendPost {
        channel: dev.clone(),
        root: PostId::default(),
        message: String::new(),
        files: vec![info.as_ref().clone()],
    });
    until_store(&engine, |store| {
        store.pending.keys().any(|pending| {
            store.posts.get(pending.as_str()).is_some_and(|post| {
                post.metadata
                    .as_ref()
                    .is_some_and(|metadata| metadata.files.len() == 1)
            })
        }) || store
            .posts
            .contains_key(&PostId::new("realpost00000000000000000a"))
    })
    .await;
    until(&engine, |event| {
        matches!(event, Event::Changed(deltas) if deltas.iter().any(|d|
            matches!(d, mm_store::StoreDelta::PostsRemoved(_))))
    })
    .await;
    let sent = server
        .received_requests()
        .await
        .unwrap()
        .into_iter()
        .find(|request| request.url.path() == "/api/v4/posts")
        .unwrap();
    let body: Value = serde_json::from_slice(&sent.body).unwrap();
    assert_eq!(body["file_ids"], json!(["upload1"]));
    engine.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chats_file_list_is_completed_and_files_are_searched_on_the_server() {
    let server = server().await;
    let dev = dev_channel();
    let team: String = {
        let channels: Vec<Value> = serde_json::from_str(captured!("channels.json")).unwrap();
        channels
            .iter()
            .find(|channel| channel["id"] == dev.as_str())
            .unwrap()["team_id"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let file = |id: &str, name: &str| {
        json!({"id": id, "name": name, "channel_id": dev, "post_id": "oldpost", "size": 4,
               "user_id": ALICE, "create_at": 5})
    };
    Mock::given(method("POST"))
        .and(path(format!("/api/v4/teams/{team}/files/search")))
        .and(body_partial_json(
            json!({"terms": format!("channel:{dev}")}),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "order": ["old1"], "file_infos": {"old1": file("old1", "old.txt")},
            "has_next": false
        })))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(format!("/api/v4/teams/{team}/files/search")))
        .and(body_partial_json(
            json!({"terms": format!("budget channel:{dev}")}),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "order": ["found1"], "file_infos": {"found1": file("found1", "plan.pdf")}
        })))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let engine = start(&server, dir.path(), false);
    until(&engine, |event| matches!(event, Event::Ready { .. })).await;
    let dev = ChannelId::new(dev);

    engine.send(Command::ListChatFiles(dev.clone()));
    until(
        &engine,
        |event| matches!(event, Event::ChatFilesListed(channel) if *channel == dev),
    )
    .await;
    engine.send(Command::SearchFiles {
        query: "budget".into(),
        channel: Some(dev.clone()),
    });
    let events = until(&engine, |event| matches!(event, Event::FilesFound { .. })).await;
    let Some(Event::FilesFound { query, result }) = events.last() else {
        panic!("{events:#?}");
    };
    assert_eq!(query, "budget");
    assert_eq!(result.as_ref().unwrap()[0].name, "plan.pdf");

    // Both are in the cache, and the chat's list is complete.
    let mut reader =
        mm_cache::open_reader(&account_dir(&server, dir.path()).join("cache.sqlite")).unwrap();
    let deadline = std::time::Instant::now() + WAIT;
    loop {
        let names: Vec<String> = mm_cache::channel_files(&mut reader, &dev)
            .unwrap()
            .into_iter()
            .map(|file| file.info.name)
            .collect();
        if names.contains(&"old.txt".to_owned()) && names.contains(&"plan.pdf".to_owned()) {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "not cached: {names:?}"
        );
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert!(mm_cache::listed_chats(&mut reader).unwrap().contains(&dev));
    drop(reader);
    engine.shutdown();
}

/// History's 📎 server pass: the messages of the files the server finds join the chat's
/// server search, fetched by id when they aren't loaded.
#[tokio::test]
async fn a_chat_search_with_files_adds_the_messages_of_the_files_found() {
    let server = server().await;
    let dev = dev_channel();
    let team: String = {
        let channels: Vec<Value> = serde_json::from_str(captured!("channels.json")).unwrap();
        channels
            .iter()
            .find(|channel| channel["id"] == dev.as_str())
            .unwrap()["team_id"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    Mock::given(method("POST"))
        .and(path(format!("/api/v4/teams/{team}/posts/search")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"order": [], "posts": {}})))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(format!("/api/v4/teams/{team}/files/search")))
        .and(body_partial_json(
            json!({"terms": format!("budget channel:{dev}")}),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "order": ["found1"],
            "file_infos": {"found1": {"id": "found1", "name": "plan.pdf", "channel_id": dev,
                                      "post_id": "filepost1", "size": 4, "user_id": ALICE,
                                      "create_at": 5}}
        })))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/v4/posts/ids"))
        .and(body_partial_json(json!(["filepost1"])))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([{
            "id": "filepost1", "channel_id": dev, "user_id": ALICE, "message": "the plan",
            "create_at": 5, "update_at": 5, "file_ids": ["found1"]
        }])))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let engine = start(&server, dir.path(), false);
    until(&engine, |event| matches!(event, Event::Ready { .. })).await;
    let dev = ChannelId::new(dev);

    engine.send(Command::SearchChannel {
        channel: dev.clone(),
        query: "budget".into(),
        files: true,
    });
    let key = (dev.clone(), "budget".to_owned());
    until_store(&engine, |store| store.server_search.contains_key(&key)).await;
    let store = engine.store().read().unwrap();
    assert_eq!(
        store.server_search[&key],
        Ok(vec![PostId::new("filepost1")])
    );
    assert_eq!(store.posts[&PostId::new("filepost1")].message, "the plan");
    drop(store);
    engine.shutdown();
}

/// Channel bookmarks: loaded, added (a link and a file), moved and deleted through the API,
/// each answer applied to the store.
#[tokio::test]
async fn channel_bookmarks_are_loaded_and_changed() {
    let server = server().await;
    let dev = dev_channel();
    let bookmark = |id: &str, order: i64| {
        json!({"id": id, "channel_id": dev, "display_name": id.to_uppercase(), "type": "link",
               "link_url": format!("https://example.com/{id}"), "sort_order": order})
    };
    let base = format!("/api/v4/channels/{dev}/bookmarks");
    Mock::given(method("GET"))
        .and(path(base.clone()))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!([bookmark("b", 1), bookmark("a", 0)])),
        )
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(base.clone()))
        .and(body_partial_json(
            json!({"type": "link", "display_name": "Docs"}),
        ))
        .respond_with(ResponseTemplate::new(201).set_body_json(bookmark("c", 2)))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(base.clone()))
        .and(body_partial_json(
            json!({"type": "file", "file_id": "f1", "display_name": "notes.txt"}),
        ))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({
            "id": "d", "channel_id": dev, "display_name": "notes.txt", "type": "file",
            "file_id": "f1", "sort_order": 3,
            "file": {"id": "f1", "name": "notes.txt", "size": 5, "channel_id": dev}
        })))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/v4/files"))
        .and(wiremock::matchers::query_param("bookmark", "true"))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({
            "file_infos": [{"id": "f1", "name": "notes.txt", "size": 5}], "client_ids": []
        })))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(format!("{base}/c/sort_order")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([
            bookmark("c", 0),
            bookmark("a", 1),
            bookmark("b", 2)
        ])))
        .mount(&server)
        .await;
    Mock::given(method("DELETE"))
        .and(path(format!("{base}/a")))
        .respond_with(ResponseTemplate::new(200).set_body_json({
            let mut gone = bookmark("a", 1);
            gone["delete_at"] = json!(9);
            gone
        }))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let engine = start(&server, dir.path(), false);
    until(&engine, |event| matches!(event, Event::Ready { .. })).await;
    let dev = ChannelId::new(dev);
    let ids = |store: &mm_store::Store| -> Vec<String> {
        store
            .bookmarks
            .get(&ChannelId::new(dev_channel()))
            .map(|list| list.iter().map(|bookmark| bookmark.id.clone()).collect())
            .unwrap_or_default()
    };

    engine.send(Command::LoadBookmarks(dev.clone()));
    until_store(&engine, |store| ids(store) == ["a", "b"]).await;
    engine.send(Command::AddLinkBookmark {
        channel: dev.clone(),
        name: "Docs".into(),
        url: "https://example.com/c".into(),
        emoji: String::new(),
    });
    until_store(&engine, |store| ids(store) == ["a", "b", "c"]).await;
    engine.send(Command::MoveBookmark {
        channel: dev.clone(),
        id: "c".into(),
        order: 0,
    });
    until_store(&engine, |store| ids(store) == ["c", "a", "b"]).await;
    engine.send(Command::DeleteBookmark {
        channel: dev.clone(),
        id: "a".into(),
    });
    until_store(&engine, |store| ids(store) == ["c", "b"]).await;
    let file = dir.path().join("notes.txt");
    std::fs::write(&file, b"hello").unwrap();
    engine.send(Command::AddFileBookmark {
        channel: dev.clone(),
        path: file,
    });
    until_store(&engine, |store| ids(store) == ["c", "b", "d"]).await;
    let store = engine.store().read().unwrap();
    let made = store.bookmarks[&dev].last().unwrap();
    assert!(made.is_file());
    assert_eq!(made.file.as_ref().unwrap().name, "notes.txt");
    drop(store);
    engine.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn only_a_shown_account_counts_as_used() {
    let server = server().await;
    let dir = tempfile::tempdir().unwrap();
    let engine = start(&server, dir.path(), false);
    until(&engine, |event| matches!(event, Event::Ready { .. })).await;
    engine.shutdown();
    assert_eq!(
        mm_cache::stored_accounts(dir.path())[0].last_used,
        None,
        "opened in the background: not used"
    );

    let engine = start(&server, dir.path(), true);
    until(&engine, |event| matches!(event, Event::Ready { .. })).await;
    engine.send(Command::MarkShown);
    engine.shutdown();
    assert!(mm_cache::stored_accounts(dir.path())[0].last_used.is_some());
}

#[tokio::test(flavor = "multi_thread")]
async fn commands_before_the_first_contact_wait_and_a_shutdown_does_not() {
    // A server that hangs: the engine stops at once all the same, with commands queued.
    let hanging = mock_server().await;
    Mock::given(wiremock::matchers::any())
        .respond_with(ResponseTemplate::new(503).set_delay(Duration::from_secs(30)))
        .mount(&hanging)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let engine = start(&hanging, dir.path(), false);
    for n in 0..50 {
        engine.send(Command::SetUiState {
            key: format!("k{n}"),
            value: Some("v".into()),
        });
    }
    tokio::time::sleep(Duration::from_millis(200)).await;
    let started = std::time::Instant::now();
    engine.shutdown();
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "{:?}",
        started.elapsed()
    );

    // A server that answers on the second try: what was sent before is done after.
    let server = server().await;
    Mock::given(method("GET"))
        .and(path("/api/v4/users/me"))
        .respond_with(ResponseTemplate::new(503))
        .up_to_n_times(1)
        .with_priority(1)
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let engine = start(&server, dir.path(), false);
    until(&engine, |event| matches!(event, Event::Connection(_))).await;
    engine.send(Command::SetUiState {
        key: "sense_mode.c".into(),
        value: Some("words".into()),
    });
    until(&engine, |event| matches!(event, Event::Ready { .. })).await;
    engine.shutdown();
    let state = mm_cache::ui_state(&account_dir(&server, dir.path()));
    assert_eq!(state.get("sense_mode.c").map(String::as_str), Some("words"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failing_bootstrap_keeps_commands_and_a_shutdown_stops_it() {
    // The server knows me but fails the bootstrap. Found on macOS, where engines that ran out
    // of file descriptors retried for ever and couldn't be stopped.
    let failing = server().await;
    Mock::given(method("GET"))
        .and(path("/api/v4/users/me/teams"))
        .respond_with(ResponseTemplate::new(500))
        .with_priority(1)
        .mount(&failing)
        .await;
    let sync_failed = |event: &Event| matches!(event, Event::Error(message) if message.starts_with("sync failed"));
    let dir = tempfile::tempdir().unwrap();
    let engine = start(&failing, dir.path(), false);
    until(&engine, sync_failed).await;
    // `shutdown` waits for the engine's thread: on a thread of its own, so a stuck engine
    // fails the test instead of holding it
    let (done, stopped) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        engine.shutdown();
        let _ = done.send(());
    });
    assert!(
        stopped.recv_timeout(Duration::from_secs(3)).is_ok(),
        "the engine didn't stop while its bootstrap was failing"
    );

    // A bootstrap that fails once: what was sent meanwhile is done after it.
    let server = server().await;
    Mock::given(method("GET"))
        .and(path("/api/v4/users/me/teams"))
        .respond_with(ResponseTemplate::new(500))
        .up_to_n_times(1)
        .with_priority(1)
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let engine = start(&server, dir.path(), false);
    until(&engine, sync_failed).await;
    let dev: ChannelId = dev_channel().into();
    engine.send(Command::OpenChannel(dev.clone()));
    let events = until(
        &engine,
        |event| matches!(event, Event::ChannelOpened { channel, .. } if *channel == dev),
    )
    .await;
    assert!(
        events.contains(&Event::Ready { resumed: false }),
        "{events:#?}"
    );
    engine.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn ui_state_set_while_the_server_is_unreachable_is_kept_at_shutdown() {
    // A known account whose server stops answering: the tabs changed meanwhile are saved
    // when the app quits before it answers again (M9 step 9).
    let server = server().await;
    let dir = tempfile::tempdir().unwrap();
    bootstrap(&server, dir.path()).await;
    Mock::given(method("GET"))
        .and(path("/api/v4/users/me"))
        .respond_with(ResponseTemplate::new(503))
        .with_priority(1)
        .mount(&server)
        .await;
    let engine = start(&server, dir.path(), true);
    until(&engine, |event| {
        matches!(
            event,
            Event::Connection(mm_sync::ConnectionState::Offline { .. })
        )
    })
    .await;
    engine.send(Command::SetUiState {
        key: "tabs".into(),
        value: Some("split".into()),
    });
    engine.send(Command::SetUiState {
        key: "right_panel".into(),
        value: None,
    });
    tokio::time::sleep(Duration::from_millis(200)).await;
    engine.shutdown();
    let state = mm_cache::ui_state(&account_dir(&server, dir.path()));
    assert_eq!(state.get("tabs").map(String::as_str), Some("split"));
    assert!(!state.contains_key("right_panel"));
}

#[tokio::test(flavor = "multi_thread")]
async fn saved_preferences_show_at_once_and_go_back_if_refused() {
    let server = server().await;
    let dir = tempfile::tempdir().unwrap();
    let engine = start(&server, dir.path(), false);
    until(&engine, |event| matches!(event, Event::Ready { .. })).await;
    let clock = |value: &str| {
        vec![mm_model::Preference {
            user_id: Default::default(),
            category: "display_settings".into(),
            name: "use_military_time".into(),
            value: value.into(),
        }]
    };
    let military = |store: &mm_store::Store| {
        store
            .preference("display_settings", "use_military_time")
            .map(str::to_owned)
    };
    engine.send(Command::SavePreferences(clock("true")));
    until_store(&engine, |store| military(store).as_deref() == Some("true")).await;
    let put = loop {
        let requests = server.received_requests().await.unwrap();
        if let Some(put) = requests.into_iter().find(|r| {
            r.method.as_str() == "PUT" && String::from_utf8_lossy(&r.body).contains("military")
        }) {
            break put;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    let body: Value = serde_json::from_slice(&put.body).unwrap();
    assert_eq!(body[0]["user_id"], ALICE);
    assert_eq!(body[0]["value"], "true");

    // Refused: the old value comes back, and the user hears why.
    Mock::given(method("PUT"))
        .and(path_regex(r"^/api/v4/users/[a-z0-9]+/preferences$"))
        .respond_with(ResponseTemplate::new(500))
        .with_priority(1)
        .mount(&server)
        .await;
    engine.send(Command::SavePreferences(clock("false")));
    let events = until(&engine, |event| matches!(event, Event::Error(_))).await;
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::Error(text) if text.starts_with("Saving your settings"))),
        "{events:#?}"
    );
    assert_eq!(
        military(&engine.store().read().unwrap()).as_deref(),
        Some("true")
    );
    engine.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn turning_threads_on_or_off_loads_the_timelines_again() {
    let server = server().await;
    // Threads the user may turn on and off (the captured server has them always on).
    let mut config: Value = serde_json::from_str(captured!("config_client.json")).unwrap();
    config["CollapsedThreads"] = json!("default_off");
    Mock::given(method("GET"))
        .and(path("/api/v4/config/client"))
        .respond_with(ResponseTemplate::new(200).set_body_json(config))
        .with_priority(1)
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let engine = start(&server, dir.path(), false);
    until(&engine, |event| matches!(event, Event::Ready { .. })).await;
    let dev = ChannelId::new(dev_channel());
    engine.send(Command::OpenChannel(dev.clone()));
    until_store(&engine, |store| {
        store.timeline_posts(&dev).iter().flatten().count() == 16
    })
    .await;
    let pages = || async {
        server
            .received_requests()
            .await
            .unwrap()
            .iter()
            // A page of the chat's posts, however it is asked for (the unread window).
            .filter(|r| {
                let path = r.url.path();
                path.contains(&dev_channel()) && path.contains("/posts")
            })
            .count()
    };
    let before = pages().await;
    let crt = engine.store().read().unwrap().crt_enabled();
    engine.send(Command::SavePreferences(vec![mm_model::Preference {
        user_id: Default::default(),
        category: "display_settings".into(),
        name: "collapsed_reply_threads".into(),
        value: if crt { "off" } else { "on" }.into(),
    }]));
    // The timelines are forgotten, and the open chat's is loaded again.
    let deadline = std::time::Instant::now() + WAIT;
    while pages().await == before {
        assert!(std::time::Instant::now() < deadline, "not loaded again");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    until_store(&engine, |store| {
        store.crt_enabled() != crt && store.timeline_posts(&dev).iter().flatten().count() > 0
    })
    .await;
    assert!(pages().await > before);
    engine.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn notification_settings_are_saved_whole_and_per_channel() {
    let server = server().await;
    let me: Value = serde_json::from_str(captured!("user_me.json")).unwrap();
    Mock::given(method("PUT"))
        .and(path("/api/v4/users/me/patch"))
        .respond_with(ResponseTemplate::new(200).set_body_json(&me))
        .mount(&server)
        .await;
    Mock::given(method("PUT"))
        .and(path_regex(
            r"^/api/v4/channels/[a-z0-9]+/members/[a-z0-9]+/notify_props$",
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"status": "OK"})))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/v4/notifications/test"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"status": "OK"})))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let engine = start(&server, dir.path(), false);
    until(&engine, |event| matches!(event, Event::Ready { .. })).await;
    let before = engine.store().read().unwrap().users[ALICE]
        .notify_props
        .clone();

    engine.send(Command::SetNotifyProps(vec![(
        "mention_keys".into(),
        "release,outage".into(),
    )]));
    let dev = ChannelId::new(dev_channel());
    engine.send(Command::SetChannelNotifyProps {
        channel: dev.clone(),
        props: vec![("ignore_channel_mentions".into(), "on".into())],
    });
    engine.send(Command::SendTestNotification);
    let requests = loop {
        let requests = server.received_requests().await.unwrap();
        if requests
            .iter()
            .any(|r| r.url.path() == "/api/v4/notifications/test")
        {
            break requests;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    // The whole set goes, the change in it: the server replaces notify_props.
    let patch = requests
        .iter()
        .find(|r| r.url.path() == "/api/v4/users/me/patch")
        .unwrap();
    let body: Value = serde_json::from_slice(&patch.body).unwrap();
    assert_eq!(body["notify_props"]["mention_keys"], "release,outage");
    for key in before.keys() {
        assert!(body["notify_props"].get(key).is_some(), "{key} not sent");
    }
    let channel = requests
        .iter()
        .find(|r| r.url.path().ends_with("/notify_props"))
        .unwrap();
    let body: Value = serde_json::from_slice(&channel.body).unwrap();
    assert_eq!(body["ignore_channel_mentions"], "on");
    assert_eq!(body["channel_id"], dev_channel());
    // The channel's change shows at once (and stays: the server took it).
    assert_eq!(
        engine.store().read().unwrap().channel_members[&dev]
            .notify_props
            .get("ignore_channel_mentions")
            .map(String::as_str),
        Some("on")
    );
    engine.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn the_timezone_is_saved_with_a_patch_and_shown_at_once() {
    let server = server().await;
    let me: Value = serde_json::from_str(captured!("user_me.json")).unwrap();
    Mock::given(method("PUT"))
        .and(path("/api/v4/users/me/patch"))
        .respond_with(ResponseTemplate::new(200).set_body_json(&me))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let engine = start(&server, dir.path(), false);
    until(&engine, |event| matches!(event, Event::Ready { .. })).await;
    let timezone: std::collections::HashMap<String, String> = [
        ("useAutomaticTimezone", "false"),
        ("automaticTimezone", ""),
        ("manualTimezone", "Europe/Berlin"),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_owned(), v.to_owned()))
    .collect();
    engine.send(Command::SetTimezone(timezone.clone()));
    until_store(&engine, |store| store.users[ALICE].timezone == timezone).await;
    let patch = loop {
        let requests = server.received_requests().await.unwrap();
        if let Some(patch) = requests
            .into_iter()
            .find(|r| r.url.path() == "/api/v4/users/me/patch")
        {
            break patch;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    let body: Value = serde_json::from_slice(&patch.body).unwrap();
    assert_eq!(body["timezone"]["manualTimezone"], "Europe/Berlin");
    assert!(body.get("notify_props").is_none(), "only the timezone");
    engine.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_smaller_attachment_quota_evicts_files_at_once() {
    let server = server().await;
    Mock::given(method("GET"))
        .and(path_regex(r"^/api/v4/files/[a-z0-9]+$"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(vec![7u8; 66]))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let config = EngineConfig::new(
        ServerUrl::parse(&server.uri()).unwrap(),
        SessionToken::new("token"),
        dir.path().to_owned(),
    );
    let engine = mm_sync::start(config.clone());
    until(&engine, |event| matches!(event, Event::Ready { .. })).await;
    // #dev's posts bring their files into the cache; `main.rs` is opened.
    let dev: ChannelId = dev_channel().into();
    engine.send(Command::OpenChannel(dev.clone()));
    let main_rs: mm_model::FileId = "dmwcnu6uyb8xjrju5fa7spaz3a".into();
    let find = |store: &mm_store::Store| {
        store
            .posts
            .values()
            .filter_map(|post| post.metadata.as_ref())
            .flat_map(|metadata| metadata.files.iter())
            .find(|file| file.id == main_rs)
            .cloned()
    };
    until_store(&engine, |store| find(store).is_some()).await;
    let file = find(&engine.store().read().unwrap()).unwrap();
    let cache = account_dir(&server, dir.path()).join("cache.sqlite");
    let deadline = std::time::Instant::now() + WAIT;
    let state = |id: &mm_model::FileId| {
        let mut reader = mm_cache::open_reader(&cache).unwrap();
        mm_cache::files_in(&mut reader, &mm_cache::DlState::ALL, 100)
            .unwrap()
            .into_iter()
            .find(|stored| stored.info.id == *id)
            .map(|stored| stored.dl_state)
    };
    while state(&main_rs).is_none() {
        assert!(
            std::time::Instant::now() < deadline,
            "the file wasn't cached"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    engine.send(Command::OpenFile(Box::new(file)));
    let events = until(&engine, |event| matches!(event, Event::FileReady { .. })).await;
    let Some(Event::FileReady { path, .. }) = events.last() else {
        panic!("{events:#?}");
    };
    // Evictable once downloaded and its text extracted (on a worker: may take a moment).
    let evictable = |id: &mm_model::FileId| {
        let mut reader = mm_cache::open_reader(&cache).unwrap();
        mm_cache::files_by_access(&mut reader, 100, true)
            .unwrap()
            .iter()
            .any(|stored| stored.info.id == *id)
    };
    while !evictable(&main_rs) {
        assert!(
            std::time::Instant::now() < deadline,
            "the download wasn't recorded"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    let mut sync = config.sync.clone();
    sync.files.quota = Some(10);
    engine.send(Command::SetSync(sync));
    while path.exists() || state(&main_rs) != Some(mm_cache::DlState::Evicted) {
        assert!(
            std::time::Instant::now() < deadline,
            "the file wasn't evicted"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    engine.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_smaller_history_window_prunes_the_store_and_the_cache() {
    let server = server().await;
    let dev = dev_channel();
    // 100 posts in #dev, one every four days back from now: the whole history.
    let now = now_ms();
    let day = 24 * 60 * 60 * 1000;
    let mut order = Vec::new();
    let mut posts = serde_json::Map::new();
    for i in 0..100i64 {
        let id = format!("gen{i:023}");
        let at = now - i * 4 * day;
        posts.insert(
            id.clone(),
            json!({"id": id, "channel_id": dev, "user_id": ALICE, "message": format!("m{i}"),
                   "create_at": at, "update_at": at}),
        );
        order.push(id);
    }
    // Pages as the server makes them (`per_page`, `before`): a re-fetch of the newest page
    // after the window shrank gets those posts only, not the old ones again.
    let paged = PagedPosts { order, posts };
    for route in [
        format!("/api/v4/channels/{dev}/posts"),
        format!("/api/v4/users/{ALICE}/channels/{dev}/posts/unread"),
    ] {
        Mock::given(method("GET"))
            .and(path(route))
            .respond_with(paged.clone())
            .with_priority(1)
            .mount(&server)
            .await;
    }
    let dir = tempfile::tempdir().unwrap();
    let mut config = EngineConfig::new(
        ServerUrl::parse(&server.uri()).unwrap(),
        SessionToken::new("token"),
        dir.path().to_owned(),
    );
    config.sync.history = mm_sync::History::All;
    let engine = mm_sync::start(config.clone());
    until(&engine, |event| matches!(event, Event::Ready { .. })).await;
    let dev: ChannelId = dev.into();
    engine.send(Command::OpenChannel(dev.clone()));
    let in_dev = |store: &mm_store::Store| {
        store
            .posts
            .values()
            .filter(|post| post.channel_id == dev)
            .count()
    };
    until_store(&engine, |store| in_dev(store) == 100).await;
    assert_eq!(
        mm_sync::prune_count(
            &engine.store().read().unwrap(),
            mm_sync::History::Days(30),
            now
        ),
        40
    );

    // 30 days: the chat keeps its newest page (60 posts, 236 days), the rest goes.
    let mut sync = config.sync.clone();
    sync.history = mm_sync::History::Days(30);
    engine.send(Command::SetSync(sync));
    until_store(&engine, |store| in_dev(store) == 60).await;
    let cache = account_dir(&server, dir.path()).join("cache.sqlite");
    let deadline = std::time::Instant::now() + WAIT;
    loop {
        let mut reader = mm_cache::open_reader(&cache).unwrap();
        let oldest = mm_cache::search(&mut reader, "m99", None, 10).unwrap();
        let newest = mm_cache::search(&mut reader, "m59", None, 10).unwrap();
        if oldest.is_empty() && !newest.is_empty() {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the cache wasn't pruned"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    engine.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn attachments_and_history_can_be_cleared() {
    let server = server().await;
    Mock::given(method("GET"))
        .and(path_regex(r"^/api/v4/files/[a-z0-9]+$"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(vec![7u8; 66]))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let engine = start(&server, dir.path(), false);
    until(&engine, |event| matches!(event, Event::Ready { .. })).await;
    let dev: ChannelId = dev_channel().into();
    engine.send(Command::OpenChannel(dev.clone()));
    let main_rs: mm_model::FileId = "dmwcnu6uyb8xjrju5fa7spaz3a".into();
    let find = |store: &mm_store::Store| {
        store
            .posts
            .values()
            .filter_map(|post| post.metadata.as_ref())
            .flat_map(|metadata| metadata.files.iter())
            .find(|file| file.id == main_rs)
            .cloned()
    };
    until_store(&engine, |store| find(store).is_some()).await;
    let in_dev = engine
        .store()
        .read()
        .unwrap()
        .posts
        .values()
        .filter(|post| post.channel_id == dev)
        .count();
    let file = find(&engine.store().read().unwrap()).unwrap();
    let cache = account_dir(&server, dir.path()).join("cache.sqlite");
    let state = |id: &mm_model::FileId| {
        let mut reader = mm_cache::open_reader(&cache).unwrap();
        mm_cache::files_in(&mut reader, &mm_cache::DlState::ALL, 100)
            .unwrap()
            .into_iter()
            .find(|stored| stored.info.id == *id)
            .map(|stored| stored.dl_state)
    };
    let deadline = std::time::Instant::now() + WAIT;
    while state(&main_rs).is_none() {
        assert!(
            std::time::Instant::now() < deadline,
            "the file wasn't cached"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    engine.send(Command::OpenFile(Box::new(file)));
    let events = until(&engine, |event| matches!(event, Event::FileReady { .. })).await;
    let Some(Event::FileReady { path, .. }) = events.last() else {
        panic!("{events:#?}");
    };
    while state(&main_rs) != Some(mm_cache::DlState::Done) {
        assert!(
            std::time::Instant::now() < deadline,
            "the download wasn't recorded"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    // The chat's attachments: the file goes, its row stays.
    engine.send(Command::ClearAttachments(Some(dev.clone())));
    until(&engine, |event| matches!(event, Event::StorageChanged)).await;
    assert!(!path.exists());
    assert_eq!(state(&main_rs), Some(mm_cache::DlState::Evicted));

    // The history: everything goes, then #dev is fetched again.
    engine.send(Command::ClearHistory);
    until(&engine, |event| matches!(event, Event::StorageChanged)).await;
    let usage = mm_cache::storage_usage(&account_dir(&server, dir.path())).unwrap();
    let dev_messages = usage
        .chats
        .iter()
        .find(|chat| chat.channel == dev)
        .map_or(0, |chat| chat.messages);
    assert!(dev_messages < in_dev as i64, "{dev_messages} of {in_dev}");
    until_store(&engine, |store| {
        store
            .posts
            .values()
            .filter(|post| post.channel_id == dev)
            .count()
            == in_dev
    })
    .await;
    engine.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn profile_changes_and_the_picture_reach_the_store() {
    let server = server().await;
    let mut me: Value = serde_json::from_str(captured!("user_me.json")).unwrap();
    me["nickname"] = json!("Alice L.");
    Mock::given(method("PUT"))
        .and(path("/api/v4/users/me/patch"))
        .respond_with(ResponseTemplate::new(200).set_body_json(&me))
        .mount(&server)
        .await;
    let mut pictured = me.clone();
    pictured["last_picture_update"] = json!(1_766_000_000_000_i64);
    Mock::given(method("POST"))
        .and(path("/api/v4/users/me/image"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"status": "OK"})))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let engine = start(&server, dir.path(), false);
    until(&engine, |event| matches!(event, Event::Ready { .. })).await;

    engine.send(Command::PatchProfile(json!({"nickname": "Alice L."})));
    until_store(&engine, |store| store.users[ALICE].nickname == "Alice L.").await;
    let requests = server.received_requests().await.unwrap();
    let patch = requests
        .iter()
        .find(|r| r.url.path() == "/api/v4/users/me/patch")
        .unwrap();
    let body: Value = serde_json::from_slice(&patch.body).unwrap();
    assert_eq!(body, json!({"nickname": "Alice L."}));

    // The picture is uploaded as the `image` part, then my user is fetched again.
    Mock::given(method("GET"))
        .and(path("/api/v4/users/me"))
        .respond_with(ResponseTemplate::new(200).set_body_json(&pictured))
        .with_priority(1)
        .mount(&server)
        .await;
    let image = dir.path().join("me.png");
    std::fs::write(&image, b"\x89PNG fake").unwrap();
    engine.send(Command::SetProfileImage(image));
    until_store(&engine, |store| {
        store.users[ALICE].last_picture_update == 1_766_000_000_000
    })
    .await;
    let requests = server.received_requests().await.unwrap();
    let upload = requests
        .iter()
        .find(|r| r.url.path() == "/api/v4/users/me/image")
        .unwrap();
    let body = String::from_utf8_lossy(&upload.body);
    assert!(
        body.contains("name=\"image\"; filename=\"me.png\""),
        "{body}"
    );
    engine.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn security_lists_and_changes() {
    let server = server().await;
    Mock::given(method("GET"))
        .and(path("/api/v4/users/me/sessions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([
            {"id": "s1", "token": "", "last_activity_at": 5, "props": {"browser": "Chrome/120"}},
            {"id": "s2", "token": "", "props": {"type": "UserAccessToken"}}
        ])))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v4/users/me/tokens"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([
            {"id": "t1", "user_id": ALICE, "description": "CI", "is_active": true}
        ])))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/v4/users/me/tokens"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!(
            {"id": "t2", "token": "new-token-text", "user_id": ALICE, "description": "bot"}
        )))
        .mount(&server)
        .await;
    Mock::given(method("PUT"))
        .and(path("/api/v4/users/me/password"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"status": "OK"})))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let engine = start(&server, dir.path(), false);
    until(&engine, |event| matches!(event, Event::Ready { .. })).await;

    engine.send(Command::LoadSecurity);
    let events = until(&engine, |event| matches!(event, Event::AccessTokens(_))).await;
    // A token's own session is left out: the token list shows it.
    let sessions = events
        .iter()
        .find_map(|event| match event {
            Event::Sessions(sessions) => Some(sessions.clone()),
            _ => None,
        })
        .unwrap();
    assert_eq!(
        sessions.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(),
        ["s1"]
    );
    assert!(matches!(
        events.last(),
        Some(Event::AccessTokens(Some(tokens))) if tokens[0].description == "CI"
    ));

    engine.send(Command::CreateAccessToken(" bot ".into()));
    let events = until(&engine, |event| {
        matches!(event, Event::AccessTokenCreated(_))
    })
    .await;
    assert!(matches!(
        events.last(),
        Some(Event::AccessTokenCreated(token)) if token.token.expose() == "new-token-text"
    ));
    let requests = server.received_requests().await.unwrap();
    let create = requests
        .iter()
        .find(|r| r.method.as_str() == "POST" && r.url.path() == "/api/v4/users/me/tokens")
        .unwrap();
    let body: Value = serde_json::from_slice(&create.body).unwrap();
    assert_eq!(body, json!({"description": "bot"}));

    engine.send(Command::ChangePassword {
        current: "old".into(),
        new: "new-password".into(),
    });
    until(&engine, |event| matches!(event, Event::SecurityDone(_))).await;
    let requests = server.received_requests().await.unwrap();
    let change = requests
        .iter()
        .find(|r| r.url.path() == "/api/v4/users/me/password")
        .unwrap();
    let body: Value = serde_json::from_slice(&change.body).unwrap();
    assert_eq!(
        body,
        json!({"current_password": "old", "new_password": "new-password"})
    );
    engine.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn drafts_are_taken_from_the_server_and_sent_to_it() {
    let server = server().await;
    let dev = dev_channel();
    let town = town_square();
    // The server's drafts: another app's in #dev, and what is sent. Both teams list them, as
    // they list DMs.
    let saved = std::sync::Arc::new(std::sync::Mutex::new(vec![json!({
        "create_at": 1, "update_at": 5, "user_id": ALICE, "channel_id": dev,
        "root_id": "", "message": "from the webapp", "props": {}, "file_ids": []
    })]));
    let listed = saved.clone();
    Mock::given(method("GET"))
        .and(path_regex(
            r"^/api/v4/users/[a-z0-9]+/teams/[a-z0-9]+/drafts$",
        ))
        .respond_with(move |_: &Request| {
            ResponseTemplate::new(200).set_body_json(Value::Array(listed.lock().unwrap().clone()))
        })
        .mount(&server)
        .await;
    let stored = saved.clone();
    Mock::given(method("POST"))
        .and(path("/api/v4/drafts"))
        .respond_with(move |request: &Request| {
            let mut draft: Value = serde_json::from_slice(&request.body).unwrap();
            draft["update_at"] = json!(now_ms());
            let mut drafts = stored.lock().unwrap();
            drafts.retain(|d| d["channel_id"] != draft["channel_id"]);
            drafts.push(draft.clone());
            ResponseTemplate::new(201).set_body_json(draft)
        })
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let engine = start(&server, dir.path(), false);
    let events = until(&engine, |event| matches!(event, Event::DraftChanged { .. })).await;
    let Some(Event::DraftChanged {
        channel, message, ..
    }) = events.last()
    else {
        unreachable!()
    };
    assert_eq!(
        (channel.as_str(), message.as_str()),
        (dev.as_str(), "from the webapp")
    );
    // Typed here: kept, and sent now or at the next start.
    engine.send(Command::SaveDraft {
        channel: town.as_str().into(),
        root: PostId::default(),
        message: "written here".into(),
        files: Vec::new(),
    });
    tokio::time::sleep(Duration::from_millis(300)).await;
    engine.send(Command::Shutdown);
    until(&engine, |event| *event == Event::Stopped).await;

    let engine = start(&server, dir.path(), true);
    let upload = loop {
        let requests = server.received_requests().await.unwrap();
        if let Some(post) = requests
            .into_iter()
            .find(|r| r.method.as_str() == "POST" && r.url.path() == "/api/v4/drafts")
        {
            break post;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    let body: Value = serde_json::from_slice(&upload.body).unwrap();
    assert_eq!(body["channel_id"], town);
    assert_eq!(body["message"], "written here");
    tokio::time::sleep(Duration::from_millis(300)).await;
    engine.send(Command::Shutdown);
    until(&engine, |event| *event == Event::Stopped).await;
    let account = account_dir(&server, dir.path());
    let mut drafts = mm_cache::drafts(&account);
    drafts.sort_by(|a, b| a.message.cmp(&b.message));
    let found: Vec<_> = drafts
        .iter()
        .map(|draft| (draft.message.as_str(), draft.dirty))
        .collect();
    assert_eq!(
        found,
        [("from the webapp", false), ("written here", false)],
        "both on the server now"
    );
}
