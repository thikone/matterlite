// SPDX-License-Identifier: AGPL-3.0-only

use std::cell::RefCell;
use std::collections::HashMap;
use std::time::{Duration, Instant};

use mm_model::{SessionToken, UserId};
use serde_json::json;
use warpui::App;
use warpui_extras::secure_storage::{self, SecureStorage};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use super::*;

#[test]
fn token_keys_are_valid_file_names() {
    let key = token_key("0123456789abcdef");
    assert_eq!(key, "token-0123456789abcdef");
    assert!(!key.contains([':', '/', '\\']));
}

#[test]
fn account_ids_come_from_directory_names() {
    assert_eq!(
        account_id_of(Path::new("state/servers/0123456789abcdef")),
        "0123456789abcdef"
    );
}

#[derive(Default)]
struct MemoryStorage(RefCell<HashMap<String, String>>);

impl SecureStorage for MemoryStorage {
    fn write_value(&self, key: &str, value: &str) -> Result<(), secure_storage::Error> {
        self.0.borrow_mut().insert(key.to_owned(), value.to_owned());
        Ok(())
    }

    fn read_value(&self, key: &str) -> Result<String, secure_storage::Error> {
        self.0
            .borrow()
            .get(key)
            .cloned()
            .ok_or(secure_storage::Error::NotFound)
    }

    fn remove_value(&self, key: &str) -> Result<(), secure_storage::Error> {
        self.0.borrow_mut().remove(key);
        Ok(())
    }
}

fn stored_token(app: &App, key: &str) -> Option<String> {
    app.read(|ctx| {
        use warpui_extras::secure_storage::AppContextExt as _;
        ctx.secure_storage().read_value(key).ok()
    })
}

fn alice() -> User {
    serde_json::from_value(json!({
        "id": "u".repeat(26),
        "username": "alice",
        "first_name": "Alice",
    }))
    .unwrap()
}

/// Waits (letting the app's tasks run) until `done` holds, for at most 10 s.
async fn until(app: &App, done: impl Fn(&Session) -> bool) {
    let start = Instant::now();
    while !app.read(|ctx| done(Session::as_ref(ctx))) {
        assert!(start.elapsed() < Duration::from_secs(10), "timed out");
        warpui::r#async::Timer::after(Duration::from_millis(20)).await;
    }
}

#[test]
fn an_expired_session_returns_to_the_login_with_the_account_filled_in() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let server = runtime.block_on(async {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/api/v4/users/me"))
            .respond_with(ResponseTemplate::new(401).set_body_json(json!({
                "id": "api.context.session_expired.app_error",
                "message": "Invalid or expired session, please login again.",
                "status_code": 401,
            })))
            .mount(&server)
            .await;
        server
    });
    let servers_dir = tempfile::tempdir().unwrap();
    let url = ServerUrl::parse(&server.uri()).unwrap();
    let key = token_key(&mm_cache::account_id(
        url.as_str(),
        &UserId::new("u".repeat(26)),
    ));

    App::test((), |mut app| async move {
        app.add_singleton_model(|_| -> secure_storage::Model {
            Box::new(MemoryStorage::default())
        });
        let dir = servers_dir.path().to_owned();
        let session = app.add_singleton_model(move |_| Session::new(dir));
        session.update(&mut app, |session, ctx| {
            session.sign_in(
                url.clone(),
                LoginResponse {
                    user: alice(),
                    token: SessionToken::new("secret-token"),
                },
                false,
                ctx,
            )
        });
        assert!(app.read(|ctx| Session::as_ref(ctx).active().is_some()));
        assert_eq!(stored_token(&app, &key).as_deref(), Some("secret-token"));

        until(&app, |session| session.active().is_none()).await;
        app.read(|ctx| match Session::as_ref(ctx).state() {
            SessionState::SignedOut(signed_out) => {
                assert!(
                    signed_out
                        .notice
                        .as_deref()
                        .unwrap()
                        .contains("session ended")
                );
                assert_eq!(signed_out.server.as_deref(), Some(url.as_str()));
                assert_eq!(signed_out.login_id.as_deref(), Some("alice"));
            }
            SessionState::Active(_) => unreachable!(),
        });
        assert_eq!(stored_token(&app, &key), None);
    });
    drop(server);
}

fn user(id: char, username: &str) -> User {
    serde_json::from_value(json!({
        "id": id.to_string().repeat(26),
        "username": username,
    }))
    .unwrap()
}

/// A server that is down (503: its accounts keep retrying) and one that refuses every session
/// after `refuse_after`.
fn two_servers(refuse_after: Duration) -> (tokio::runtime::Runtime, MockServer, MockServer) {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let (down, refusing) = runtime.block_on(async {
        let down = MockServer::start().await;
        Mock::given(wiremock::matchers::any())
            .respond_with(ResponseTemplate::new(503))
            .mount(&down)
            .await;
        let refusing = MockServer::start().await;
        Mock::given(wiremock::matchers::any())
            .respond_with(
                ResponseTemplate::new(401)
                    .set_delay(refuse_after)
                    .set_body_json(json!({
                        "id": "api.context.session_expired.app_error",
                        "message": "Invalid or expired session, please login again.",
                        "status_code": 401,
                    })),
            )
            .mount(&refusing)
            .await;
        (down, refusing)
    });
    (runtime, down, refusing)
}

fn sign_in(
    session: &warpui::ModelHandle<Session>,
    app: &mut App,
    server: &MockServer,
    user: User,
) -> String {
    let url = ServerUrl::parse(&server.uri()).unwrap();
    let id = mm_cache::account_id(url.as_str(), &user.id);
    session.update(app, |session, ctx| {
        session.sign_in(
            url,
            LoginResponse {
                user,
                token: SessionToken::new("token"),
            },
            false,
            ctx,
        )
    });
    id
}

fn shown(session: &Session) -> Vec<String> {
    session
        .running()
        .map(|active| active.user.username.clone())
        .collect()
}

#[test]
fn accounts_run_side_by_side_and_one_is_shown() {
    let (_runtime, down, other) = two_servers(Duration::from_secs(5));
    let servers_dir = tempfile::tempdir().unwrap();
    App::test((), |mut app| async move {
        app.add_singleton_model(|_| -> secure_storage::Model {
            Box::new(MemoryStorage::default())
        });
        let dir = servers_dir.path().to_owned();
        let session = app.add_singleton_model(move |_| Session::new(dir));
        let alice = sign_in(&session, &mut app, &down, user('a', "alice"));
        let bob = sign_in(&session, &mut app, &other, user('b', "bob"));
        app.read(|ctx| {
            let session = Session::as_ref(ctx);
            assert_eq!(
                shown(session),
                ["bob", "alice"],
                "the newest shown, alice still runs"
            );
            assert_eq!(session.active().unwrap().account_id, bob);
        });

        let shown_alice = session.update(&mut app, |session, ctx| session.show(&alice, ctx));
        assert!(shown_alice);
        app.read(|ctx| assert_eq!(shown(Session::as_ref(ctx)), ["alice", "bob"]));
        assert!(!session.update(&mut app, |session, ctx| session.show("unknown", ctx)));

        // Signing in again to a running account replaces it instead of adding one.
        sign_in(&session, &mut app, &other, user('b', "bob"));
        app.read(|ctx| assert_eq!(shown(Session::as_ref(ctx)), ["bob", "alice"]));
    });
}

#[test]
fn an_ended_session_shows_the_next_account_with_a_notice() {
    let (_runtime, down, refusing) = two_servers(Duration::from_millis(200));
    let servers_dir = tempfile::tempdir().unwrap();
    App::test((), |mut app| async move {
        app.add_singleton_model(|_| -> secure_storage::Model {
            Box::new(MemoryStorage::default())
        });
        let dir = servers_dir.path().to_owned();
        let session = app.add_singleton_model(move |_| Session::new(dir));
        sign_in(&session, &mut app, &down, user('a', "alice"));
        let bob = sign_in(&session, &mut app, &refusing, user('b', "bob"));

        // Bob's (shown) session is refused: alice is shown, with the reason.
        until(&app, |session| shown(session) == ["alice"]).await;
        app.read(|ctx| {
            let active = Session::as_ref(ctx).active().unwrap();
            assert_eq!(active.notices.len(), 1);
            assert!(
                active.notices[0].starts_with("@bob on "),
                "{}",
                active.notices[0]
            );
            assert!(active.notices[0].contains("session ended"));
        });
        assert_eq!(stored_token(&app, &token_key(&bob)), None);
    });
}

#[test]
fn an_ended_background_session_leaves_the_shown_account_alone() {
    let (_runtime, down, refusing) = two_servers(Duration::from_millis(200));
    let servers_dir = tempfile::tempdir().unwrap();
    App::test((), |mut app| async move {
        app.add_singleton_model(|_| -> secure_storage::Model {
            Box::new(MemoryStorage::default())
        });
        let dir = servers_dir.path().to_owned();
        let session = app.add_singleton_model(move |_| Session::new(dir));
        // Bob signs in, then carol: bob is in the background when his session is refused.
        let bob = sign_in(&session, &mut app, &refusing, user('b', "bob"));
        sign_in(&session, &mut app, &down, user('c', "carol"));

        until(&app, |session| shown(session) == ["carol"]).await;
        app.read(|ctx| {
            let active = Session::as_ref(ctx).active().unwrap();
            assert_eq!(active.user.username, "carol");
            assert!(active.notices[0].starts_with("@bob on "));
        });
        assert_eq!(stored_token(&app, &token_key(&bob)), None);
    });
}

#[test]
fn adding_an_account_hides_the_shown_one_until_cancelled() {
    let (_runtime, down, _) = two_servers(Duration::from_secs(5));
    let servers_dir = tempfile::tempdir().unwrap();
    App::test((), |mut app| async move {
        app.add_singleton_model(|_| -> secure_storage::Model {
            Box::new(MemoryStorage::default())
        });
        let dir = servers_dir.path().to_owned();
        let session = app.add_singleton_model(move |_| Session::new(dir));
        sign_in(&session, &mut app, &down, user('b', "bob"));
        sign_in(&session, &mut app, &down, user('a', "alice"));
        app.read(|ctx| {
            let session = Session::as_ref(ctx);
            let ordered: Vec<_> = session
                .ordered()
                .iter()
                .map(|active| active.user.username.clone())
                .collect();
            assert_eq!(
                ordered,
                ["alice", "bob"],
                "by server, then user: not by use"
            );
        });

        session.update(&mut app, |session, ctx| session.add_account(ctx));
        app.read(|ctx| {
            let session = Session::as_ref(ctx);
            assert!(session.adding());
            assert!(session.active().is_none(), "the login screen is up");
            assert!(matches!(session.state(), SessionState::SignedOut(_)));
            assert_eq!(session.running().count(), 2, "both keep running");
        });

        session.update(&mut app, |session, ctx| session.cancel_adding(ctx));
        app.read(|ctx| {
            let session = Session::as_ref(ctx);
            assert!(!session.adding());
            assert_eq!(session.active().unwrap().user.username, "alice");
        });
    });
}

#[test]
fn chats_get_the_mode_for_new_chats_when_first_seen_and_keep_it() {
    let ui_state: HashMap<String, String> = [
        ("sense_mode.a".to_owned(), "words".to_owned()),
        ("sense_mode.b".to_owned(), "embedding_llm".to_owned()),
        ("sense_mode.c".to_owned(), "something else".to_owned()),
        ("sense_llm_excluded.x".to_owned(), "1".to_owned()),
        ("last_team".to_owned(), "t".to_owned()),
    ]
    .into();
    let modes = saved_modes(&ui_state);
    assert_eq!(
        modes,
        [
            (ChannelId::from("a"), ChatMode::Words),
            (ChannelId::from("b"), ChatMode::Llm),
        ]
        .into()
    );
    let channels = || ["a", "b", "x", "y", "y"].map(ChannelId::from);
    // Seen chats keep theirs; new ones take the default, once.
    assert_eq!(
        first_modes(&modes, &ui_state, channels(), ChatMode::Off),
        [
            (ChannelId::from("x"), ChatMode::Off),
            (ChannelId::from("y"), ChatMode::Off),
        ]
    );
    // A chat kept from the model ("Not here") doesn't go to it with a default that would.
    assert_eq!(
        first_modes(&modes, &ui_state, channels(), ChatMode::Llm),
        [
            (ChannelId::from("x"), ChatMode::Embedding),
            (ChannelId::from("y"), ChatMode::Llm),
        ]
    );
    for mode in ChatMode::ALL {
        assert_eq!(ChatMode::parse(mode.as_str()), Some(mode));
    }
}

#[test]
fn signed_out_accounts_unused_for_the_set_days_are_deleted_at_start() {
    use crate::settings::OfflineSettings;
    use mm_cache::{Op, kv};
    use settings::Setting as _;
    App::test((), |mut app| async move {
        let settings_dir = tempfile::tempdir().unwrap();
        crate::settings_pages::tests::initialize_app(
            &mut app,
            &settings_dir.path().join("settings.toml"),
        );
        app.add_singleton_model(|_| -> secure_storage::Model {
            Box::new(MemoryStorage::default())
        });
        let servers = tempfile::tempdir().unwrap();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as i64;
        let day = 24 * 60 * 60 * 1000;
        for (name, last_used) in [
            ("old", now - 40 * day),
            ("signedin", now - 40 * day),
            ("recent", now - 10 * day),
        ] {
            let dir = servers.path().join(name);
            std::fs::create_dir_all(&dir).unwrap();
            let (mut cache, _) = mm_cache::Cache::open(&dir.join("cache.sqlite")).unwrap();
            cache
                .apply(&[
                    Op::Kv(
                        kv::ME.into(),
                        Some(serde_json::to_string(&alice()).unwrap()),
                    ),
                    Op::Kv(kv::LAST_USED.into(), Some(last_used.to_string())),
                ])
                .unwrap();
        }
        app.update(|ctx| {
            use warpui_extras::secure_storage::AppContextExt as _;
            ctx.secure_storage()
                .write_value(&token_key("signedin"), "token")
                .unwrap();
            let handle = OfflineSettings::handle(ctx);
            handle
                .update(ctx, |group, ctx| {
                    group.delete_unused_days.set_value(30, ctx)
                })
                .unwrap();
        });
        let dir = servers.path().to_owned();
        let session = app.add_singleton_model(move |_| Session::new(dir));
        session.update(&mut app, |session, ctx| session.restore(ctx));
        assert!(!servers.path().join("old").exists());
        // Signed in: kept however long it wasn't opened. Opened 10 days ago: kept.
        assert!(servers.path().join("signedin").exists());
        assert!(servers.path().join("recent").exists());
    })
}
