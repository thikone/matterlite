// SPDX-License-Identifier: AGPL-3.0-only

use std::time::Duration;

use serde_json::json;
use wiremock::matchers::{body_json, header, header_exists, method, path, query_param};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

use super::*;

async fn server() -> (MockServer, Client) {
    let mock = MockServer::start().await;
    let client = Client::new(
        ServerUrl::parse(&mock.uri()).unwrap(),
        ClientOptions::default(),
    )
    .unwrap();
    (mock, client)
}

fn logged_in(client: Client) -> Client {
    client.with_token(SessionToken::new("tok123"))
}

#[tokio::test]
async fn login_takes_the_token_from_the_header() {
    let (mock, client) = server().await;
    Mock::given(method("POST"))
        .and(path("/api/v4/users/login"))
        .and(header("X-Requested-With", "XMLHttpRequest"))
        .and(body_json(json!({
            "login_id": "alice", "password": "pw", "token": "", "device_id": ""
        })))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("Token", "newtoken")
                .insert_header("X-Version-Id", "10.11.0.1.abc.false")
                .set_body_json(json!({"id": "u1", "username": "alice"})),
        )
        .expect(1)
        .mount(&mock)
        .await;

    let response = client
        .login(&LoginRequest {
            login_id: "alice".into(),
            password: "pw".into(),
            ..LoginRequest::default()
        })
        .await
        .unwrap();
    assert_eq!(response.token.expose(), "newtoken");
    assert_eq!(response.user.username, "alice");
    assert_eq!(
        client.server_version().as_deref(),
        Some("10.11.0.1.abc.false")
    );
    let requests = mock.received_requests().await.unwrap();
    assert!(requests[0].headers.get("Authorization").is_none());
}

#[tokio::test]
async fn login_without_mfa_code_asks_for_one() {
    let (mock, client) = server().await;
    Mock::given(method("POST"))
        .and(path("/api/v4/users/login"))
        .respond_with(ResponseTemplate::new(401).set_body_json(json!({
            "id": "mfa.validate_token.authenticate.app_error",
            "message": "Invalid MFA token.",
            "status_code": 401
        })))
        .mount(&mock)
        .await;
    let error = client.login(&LoginRequest::default()).await.unwrap_err();
    assert!(error.needs_mfa_code(), "{error:?}");
}

#[tokio::test]
async fn login_without_token_header_is_an_error() {
    let (mock, client) = server().await;
    Mock::given(method("POST"))
        .and(path("/api/v4/users/login"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id": "u1"})))
        .mount(&mock)
        .await;
    assert!(matches!(
        client.login(&LoginRequest::default()).await,
        Err(ApiError::MissingToken)
    ));
}

#[tokio::test]
async fn authenticated_requests_send_the_bearer_token() {
    let (mock, client) = server().await;
    Mock::given(method("GET"))
        .and(path("/api/v4/users/me"))
        .and(header("Authorization", "Bearer tok123"))
        .and(header("X-Requested-With", "XMLHttpRequest"))
        .and(header_exists("User-Agent"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"id": "u1", "roles": "system_user"})),
        )
        .expect(1)
        .mount(&mock)
        .await;
    let me = logged_in(client).me().await.unwrap();
    assert_eq!(me.role_names().collect::<Vec<_>>(), ["system_user"]);
}

#[tokio::test]
async fn errors() {
    let (mock, client) = server().await;
    let client = logged_in(client);
    Mock::given(path("/api/v4/users/me"))
        .respond_with(ResponseTemplate::new(401).set_body_json(json!({
            "id": "api.context.session_expired.app_error",
            "message": "Invalid or expired session, please login again."
        })))
        .mount(&mock)
        .await;
    Mock::given(path("/api/v4/users/me/teams"))
        .respond_with(
            ResponseTemplate::new(429)
                .insert_header("Retry-After", "3")
                .set_body_string("limit exceeded"),
        )
        .mount(&mock)
        .await;
    Mock::given(path("/api/v4/users/me/preferences"))
        .respond_with(ResponseTemplate::new(502).set_body_string("<html>Bad gateway</html>"))
        .mount(&mock)
        .await;
    Mock::given(path("/api/v4/users/me/teams/members"))
        .respond_with(ResponseTemplate::new(200).set_body_string("not json"))
        .mount(&mock)
        .await;

    let expired = client.me().await.unwrap_err();
    assert!(expired.is_session_expired());
    assert_eq!(expired.app_error().unwrap().status_code, 401);

    assert!(matches!(
        client.my_teams().await,
        Err(ApiError::RateLimited { retry_after: Some(retry) }) if retry == Duration::from_secs(3)
    ));
    assert!(matches!(
        client.my_preferences().await,
        Err(ApiError::Status { status: 502, .. })
    ));
    assert!(matches!(
        client.my_team_members().await,
        Err(ApiError::Decode { .. })
    ));
}

#[tokio::test]
async fn channel_members_as_ndjson_or_array() {
    let (mock, client) = server().await;
    let client = logged_in(client);
    let ndjson = "{\"channel_id\":\"c1\",\"user_id\":\"u1\",\"msg_count\":3}\n\
                  {\"channel_id\":\"c2\",\"user_id\":\"u1\",\"notify_props\":null}\n";
    Mock::given(path("/api/v4/users/u1/channel_members"))
        .and(query_param("page", "-1"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(ndjson, "application/x-ndjson"))
        .mount(&mock)
        .await;
    Mock::given(path("/api/v4/users/u2/channel_members"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([{"channel_id": "c9"}])))
        .mount(&mock)
        .await;

    let members = client.my_channel_members(&"u1".into()).await.unwrap();
    assert_eq!(members.len(), 2);
    assert_eq!(members[0].msg_count, 3);
    assert_eq!(members[1].channel_id.as_str(), "c2");

    let members = client.my_channel_members(&"u2".into()).await.unwrap();
    assert_eq!(members[0].channel_id.as_str(), "c9");
}

#[tokio::test]
async fn a_user_in_no_channel_gets_empty_lists() {
    // Bodies as a live 12.2 server sends them: the channel list is streamed, so the error
    // follows the opening `[`.
    let (mock, client) = server().await;
    let client = logged_in(client);
    Mock::given(path("/api/v4/users/me/channels"))
        .respond_with(ResponseTemplate::new(404).set_body_raw(
            "[{\"id\":\"app.channel.get_channels.not_found.app_error\",\"message\":\"No channels were found.\",\"status_code\":404}
",
            "application/json",
        ))
        .mount(&mock)
        .await;
    Mock::given(path("/api/v4/users/u1/channel_members"))
        .respond_with(ResponseTemplate::new(404).set_body_json(json!({
            "id": "app.channel.get_member.missing.app_error",
            "message": "No channel member found for that user ID and channel ID.",
            "status_code": 404
        })))
        .mount(&mock)
        .await;
    Mock::given(path("/api/v4/users/u2/channel_members"))
        .respond_with(ResponseTemplate::new(404).set_body_json(json!({
            "id": "api.user.get.app_error", "status_code": 404
        })))
        .mount(&mock)
        .await;

    assert!(client.my_channels().await.unwrap().is_empty());
    assert!(
        client
            .my_channel_members(&"u1".into())
            .await
            .unwrap()
            .is_empty()
    );
    // Other 404s stay errors.
    match client.my_channel_members(&"u2".into()).await {
        Err(ApiError::App(error)) => assert_eq!(error.id, "api.user.get.app_error"),
        other => panic!("expected an AppError, got {other:?}"),
    }
}

#[tokio::test]
async fn post_queries_and_view() {
    let (mock, client) = server().await;
    let client = logged_in(client);
    Mock::given(method("GET"))
        .and(path("/api/v4/channels/c1/posts"))
        .and(query_param("before", "p9"))
        .and(query_param("per_page", "30"))
        .and(query_param("collapsedThreads", "true"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "order": ["p8"], "posts": {"p8": {"id": "p8", "message": "older"}},
            "next_post_id": "p9", "prev_post_id": ""
        })))
        .expect(1)
        .mount(&mock)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/v4/channels/members/me/view"))
        .and(body_json(json!({
            "channel_id": "c1", "prev_channel_id": "", "collapsed_threads_supported": true
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"status": "OK"})))
        .expect(1)
        .mount(&mock)
        .await;

    let page = client
        .channel_posts(
            &"c1".into(),
            &PostsQuery {
                before: Some("p9".into()),
                per_page: Some(30),
                collapsed_threads: true,
                ..PostsQuery::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(page.ordered().next().unwrap().message, "older");
    assert!(page.prev_post_id.is_empty());
    client.view_channel(&"c1".into(), None).await.unwrap();
}

#[tokio::test]
async fn id_lists_are_json_arrays() {
    let (mock, client) = server().await;
    let client = logged_in(client);
    Mock::given(method("POST"))
        .and(path("/api/v4/users/status/ids"))
        .and(body_json(json!(["u1", "u2"])))
        .respond_with(|request: &Request| {
            let ids: Vec<String> = serde_json::from_slice(&request.body).unwrap();
            let statuses: Vec<_> = ids
                .iter()
                .map(|id| json!({"user_id": id, "status": "online"}))
                .collect();
            ResponseTemplate::new(200).set_body_json(statuses)
        })
        .mount(&mock)
        .await;
    let statuses = client
        .statuses_by_ids(&["u1".into(), "u2".into()])
        .await
        .unwrap();
    assert_eq!(statuses[1].user_id.as_str(), "u2");
}

#[tokio::test]
async fn post_actions_use_the_webapp_routes() {
    let (mock, client) = server().await;
    let client = logged_in(client);
    for (verb, route) in [
        ("POST", "/api/v4/posts/p1/pin"),
        ("POST", "/api/v4/posts/p1/unpin"),
        ("DELETE", "/api/v4/posts/p1"),
        ("PUT", "/api/v4/users/u1/teams/t1/threads/p1/following"),
        ("DELETE", "/api/v4/users/u1/teams/t1/threads/p1/following"),
        ("POST", "/api/v4/users/u1/teams/t1/threads/p1/set_unread/p2"),
        ("POST", "/api/v4/users/u1/preferences/delete"),
        ("PUT", "/api/v4/users/u1/teams/t1/threads/p1/read/1234"),
    ] {
        Mock::given(method(verb))
            .and(path(route))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"status": "OK"})))
            .expect(1)
            .mount(&mock)
            .await;
    }
    Mock::given(method("POST"))
        .and(path("/api/v4/users/u1/posts/p1/set_unread"))
        .and(body_json(json!({"collapsed_threads_supported": true})))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
        .expect(1)
        .mount(&mock)
        .await;
    Mock::given(method("PUT"))
        .and(path("/api/v4/posts/p1/patch"))
        .and(body_json(json!({"message": "fixed"})))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"id": "p1", "message": "fixed"})),
        )
        .expect(1)
        .mount(&mock)
        .await;

    let (user, team, post) = (UserId::from("u1"), TeamId::from("t1"), PostId::from("p1"));
    client.pin_post(&post, true).await.unwrap();
    client.pin_post(&post, false).await.unwrap();
    client.delete_post(&post).await.unwrap();
    client
        .follow_thread(&user, &team, &post, true)
        .await
        .unwrap();
    client
        .follow_thread(&user, &team, &post, false)
        .await
        .unwrap();
    client
        .set_thread_unread(&user, &team, &post, &"p2".into())
        .await
        .unwrap();
    client.delete_preferences(&user, &[]).await.unwrap();
    client
        .mark_thread_read(&user, &team, &post, 1234)
        .await
        .unwrap();
    client.set_post_unread(&user, &post, true).await.unwrap();
    assert_eq!(
        client.patch_post(&post, "fixed").await.unwrap().message,
        "fixed"
    );
}

#[tokio::test]
async fn a_followed_thread_is_fetched_extended() {
    let (mock, client) = server().await;
    let client = logged_in(client);
    Mock::given(method("GET"))
        .and(path("/api/v4/users/u1/teams/t1/threads/p1"))
        .and(wiremock::matchers::query_param("extended", "true"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"id": "p1", "reply_count": 1})),
        )
        .expect(1)
        .mount(&mock)
        .await;
    let thread = client
        .user_thread(&"u1".into(), &"t1".into(), &"p1".into())
        .await
        .unwrap();
    assert_eq!((thread.id.as_str(), thread.reply_count), ("p1", 1));
}

#[tokio::test]
async fn reactions_use_the_webapp_routes() {
    let (mock, client) = server().await;
    let client = logged_in(client);
    Mock::given(method("POST"))
        .and(path("/api/v4/reactions"))
        .and(body_json(
            json!({"user_id": "u1", "post_id": "p1", "emoji_name": "+1"}),
        ))
        .respond_with(ResponseTemplate::new(201).set_body_json(
            json!({"user_id": "u1", "post_id": "p1", "emoji_name": "+1", "create_at": 5}),
        ))
        .expect(1)
        .mount(&mock)
        .await;
    Mock::given(method("DELETE"))
        .and(path("/api/v4/users/u1/posts/p1/reactions/+1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"status": "OK"})))
        .expect(1)
        .mount(&mock)
        .await;
    let (user, post) = (UserId::from("u1"), PostId::from("p1"));
    let reaction = client.add_reaction(&user, &post, "+1").await.unwrap();
    assert_eq!(
        (reaction.emoji_name.as_str(), reaction.create_at),
        ("+1", 5)
    );
    client.remove_reaction(&user, &post, "+1").await.unwrap();
}

#[tokio::test]
async fn edit_history_and_restore_use_the_webapp_routes() {
    let (mock, client) = server().await;
    let client = logged_in(client);
    Mock::given(method("GET"))
        .and(path("/api/v4/posts/p1/edit_history"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([
            {"id": "v2", "original_id": "p1", "message": "second", "edit_at": 20},
            {"id": "v1", "original_id": "p1", "message": "first", "edit_at": 10},
        ])))
        .expect(1)
        .mount(&mock)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/v4/posts/p1/restore/v1"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"id": "p1", "message": "first"})),
        )
        .expect(1)
        .mount(&mock)
        .await;
    let post = PostId::from("p1");
    let history = client.edit_history(&post).await.unwrap();
    assert_eq!(history.len(), 2);
    assert_eq!(history[1].original_id, post);
    let restored = client
        .restore_post_version(&post, &"v1".into())
        .await
        .unwrap();
    assert_eq!(restored.message, "first");
}

#[tokio::test]
async fn activity_lists_use_the_webapp_routes() {
    let (mock, client) = server().await;
    let client = logged_in(client);
    let empty = json!({"order": [], "posts": {}, "next_post_id": "", "prev_post_id": ""});
    Mock::given(method("POST"))
        .and(path("/api/v4/posts/search"))
        .and(body_json(
            json!({"terms": "\"@alice\"", "is_or_search": true,
            "include_deleted_channels": true, "time_zone_offset": 3600, "page": 0,
            "per_page": 20}),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(empty.clone()))
        .expect(1)
        .mount(&mock)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v4/users/u1/posts/flagged"))
        .and(query_param("per_page", "60"))
        .respond_with(ResponseTemplate::new(200).set_body_json(empty))
        .expect(1)
        .mount(&mock)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v4/posts/scheduled/team/t1"))
        .and(query_param("includeDirectChannels", "true"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "t1": [{"id": "s1", "channel_id": "c1", "message": "later", "scheduled_at": 9}],
            "directChannels": [{"id": "s2", "channel_id": "d1", "message": "dm"}],
        })))
        .expect(1)
        .mount(&mock)
        .await;
    for (verb, route) in [
        ("DELETE", "/api/v4/posts/schedule/s1"),
        ("PUT", "/api/v4/users/u1/teams/t1/threads/read"),
    ] {
        Mock::given(method(verb))
            .and(path(route))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"status": "OK"})))
            .expect(1)
            .mount(&mock)
            .await;
    }
    Mock::given(method("POST"))
        .and(path("/api/v4/posts/schedule"))
        .and(header("Connection-Id", "conn1"))
        .and(wiremock::matchers::body_partial_json(json!({
            "channel_id": "c1",
            "message": "later",
            "scheduled_at": 9,
            "repeat_type": "weekly",
            "repeat_timezone": "Europe/Berlin",
        })))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({
            "id": "s3", "channel_id": "c1", "message": "later", "scheduled_at": 9,
        })))
        .expect(1)
        .mount(&mock)
        .await;
    let (user, team) = (UserId::from("u1"), TeamId::from("t1"));
    client
        .search_posts(None, "\"@alice\"", true, 3600, 0, 20)
        .await
        .unwrap();
    client.flagged_posts(&user, 0, 60).await.unwrap();
    let mut scheduled = client.scheduled_posts(&team).await.unwrap();
    scheduled.sort_by(|a, b| a.id.cmp(&b.id));
    assert_eq!(scheduled.len(), 2);
    assert_eq!(scheduled[0].message, "later");
    let new = mm_model::ScheduledPost {
        channel_id: "c1".into(),
        message: "later".into(),
        scheduled_at: 9,
        repeat_type: mm_model::ScheduledPost::WEEKLY.to_owned(),
        repeat_timezone: "Europe/Berlin".to_owned(),
        ..Default::default()
    };
    let saved = client.create_scheduled_post(&new, "conn1").await.unwrap();
    assert_eq!(saved.id, "s3");
    client.delete_scheduled_post("s1").await.unwrap();
    client.mark_all_threads_read(&user, &team).await.unwrap();
}

#[tokio::test]
async fn channel_search_and_single_posts_use_the_webapp_routes() {
    let (mock, client) = server().await;
    let client = logged_in(client);
    Mock::given(method("POST"))
        .and(path("/api/v4/teams/t1/posts/search"))
        .and(body_json(
            json!({"terms": "deploy in:dev", "is_or_search": false,
            "include_deleted_channels": true, "time_zone_offset": 0, "page": 0,
            "per_page": 100}),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({"order": [], "posts": {}, "next_post_id": "", "prev_post_id": ""}),
        ))
        .expect(1)
        .mount(&mock)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v4/posts/p1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"id": "p1"})))
        .expect(1)
        .mount(&mock)
        .await;
    client
        .search_posts(Some(&TeamId::from("t1")), "deploy in:dev", false, 0, 0, 100)
        .await
        .unwrap();
    assert_eq!(
        client.get_post(&"p1".into()).await.unwrap().id,
        PostId::from("p1")
    );
}

#[tokio::test]
async fn a_download_resumes_with_a_range() {
    let (mock, client) = server().await;
    let client = logged_in(client);
    Mock::given(method("GET"))
        .and(path("/api/v4/files/f1"))
        .and(header("Range", "bytes=4-"))
        .respond_with(
            ResponseTemplate::new(206)
                .insert_header("Content-Range", "bytes 4-9/10")
                .set_body_bytes(b"456789".to_vec()),
        )
        .expect(1)
        .mount(&mock)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v4/files/f2"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(b"whole".to_vec()))
        .expect(1)
        .mount(&mock)
        .await;
    let dir = std::env::temp_dir().join(format!("mm_api_download_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let part = dir.join("f1.part");
    std::fs::write(&part, b"0123").unwrap();
    let mut seen = Vec::new();
    let size = client
        .download_file(&"f1".into(), &part, |done, total| seen.push((done, total)))
        .await
        .unwrap();
    assert_eq!(size, 10);
    assert_eq!(std::fs::read(&part).unwrap(), b"0123456789");
    assert_eq!(seen.first(), Some(&(4, Some(10))));
    assert_eq!(seen.last(), Some(&(10, Some(10))));

    // No part yet: no Range, the whole file.
    let part = dir.join("f2.part");
    let size = client
        .download_file(&"f2".into(), &part, |_, _| {})
        .await
        .unwrap();
    assert_eq!(size, 5);
    assert_eq!(std::fs::read(&part).unwrap(), b"whole");
    let requests = mock.received_requests().await.unwrap();
    assert!(requests[1].headers.get("Range").is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn an_upload_sends_the_channel_and_client_ids_before_the_files() {
    let (mock, client) = server().await;
    let client = logged_in(client);
    Mock::given(method("POST"))
        .and(path("/api/v4/files"))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({
            "file_infos": [{"id": "f1", "name": "a.txt"}, {"id": "f2", "name": "b.txt"}],
            "client_ids": ["c1", "c2"]
        })))
        .expect(1)
        .mount(&mock)
        .await;
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let sink = seen.clone();
    let response = client
        .upload_files(
            &"ch1".into(),
            vec![
                UploadFile {
                    client_id: "c1".into(),
                    name: "a.txt".into(),
                    bytes: b"alpha".to_vec(),
                },
                UploadFile {
                    client_id: "c2".into(),
                    name: "b.txt".into(),
                    bytes: b"beta".to_vec(),
                },
            ],
            move |done, total| sink.lock().unwrap().push((done, total)),
        )
        .await
        .unwrap();
    assert_eq!(seen.lock().unwrap().last(), Some(&(9, 9)));
    assert_eq!(response.client_ids, ["c1", "c2"]);
    assert_eq!(response.file_infos[1].name, "b.txt");
    let requests = mock.received_requests().await.unwrap();
    let body = String::from_utf8_lossy(&requests[0].body);
    let at = |needle: &str| {
        body.find(needle)
            .unwrap_or_else(|| panic!("{needle} missing"))
    };
    assert!(at("name=\"channel_id\"") < at("name=\"client_ids\""));
    assert!(body.rfind("name=\"client_ids\"").unwrap() < at("name=\"files\""));
    assert!(at("filename=\"a.txt\"") < at("filename=\"b.txt\""));
    assert!(body.contains("alpha") && body.contains("beta"));
}

#[tokio::test]
async fn file_info_previews_and_search_use_the_webapp_routes() {
    let (mock, client) = server().await;
    let client = logged_in(client);
    Mock::given(method("GET"))
        .and(path("/api/v4/files/f1/info"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"id": "f1", "name": "a.png", "mime_type": "image/png"})),
        )
        .mount(&mock)
        .await;
    for (route, body) in [("thumbnail", "small"), ("preview", "large")] {
        Mock::given(method("GET"))
            .and(path(format!("/api/v4/files/f1/{route}")))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(body.as_bytes().to_vec()))
            .mount(&mock)
            .await;
    }
    Mock::given(method("POST"))
        .and(path("/api/v4/teams/t1/files/search"))
        .and(body_json(
            json!({"terms": "channel:ch1", "is_or_search": false,
            "include_deleted_channels": true, "time_zone_offset": 0, "page": 1,
            "per_page": 100}),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "order": ["f2", "gone"], "file_infos": {"f2": {"id": "f2", "name": "b.txt"}},
            "next_file_info_id": "", "prev_file_info_id": ""
        })))
        .expect(1)
        .mount(&mock)
        .await;
    let info = client.file_info(&"f1".into()).await.unwrap();
    assert!(info.is_image());
    assert_eq!(client.file_thumbnail(&"f1".into()).await.unwrap(), b"small");
    assert_eq!(client.file_preview(&"f1".into()).await.unwrap(), b"large");
    let found = client
        .search_files(Some(&TeamId::from("t1")), "channel:ch1", 0, 1, 100)
        .await
        .unwrap();
    let names: Vec<_> = found.ordered().map(|file| file.name.as_str()).collect();
    assert_eq!(names, ["b.txt"]);
}

#[tokio::test]
async fn a_denied_file_has_its_status() {
    let (mock, client) = server().await;
    let client = logged_in(client);
    Mock::given(method("GET"))
        .and(path("/api/v4/files/f1/thumbnail"))
        .respond_with(ResponseTemplate::new(403).set_body_json(json!({
            "id": "api.context.permissions.app_error", "message": "no", "status_code": 403
        })))
        .mount(&mock)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v4/files/f2/thumbnail"))
        .respond_with(ResponseTemplate::new(404))
        .mount(&mock)
        .await;
    let denied = client.file_thumbnail(&"f1".into()).await.unwrap_err();
    assert_eq!(denied.status(), Some(403));
    let gone = client.file_thumbnail(&"f2".into()).await.unwrap_err();
    assert_eq!(gone.status(), Some(404));
}

#[tokio::test]
async fn commands_run_and_suggest_through_the_webapp_routes() {
    let (mock, client) = server().await;
    let client = logged_in(client);
    Mock::given(method("POST"))
        .and(path("/api/v4/commands/execute"))
        .and(body_json(json!({
            "channel_id": "c1", "team_id": "t1", "root_id": "", "command": "/echo hi"
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "response_type": "ephemeral", "text": "hi", "goto_location": "", "trigger_id": "tr1",
            "props": {}
        })))
        .expect(1)
        .mount(&mock)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v4/teams/t1/commands/autocomplete_suggestions"))
        .and(query_param("user_input", "/ec"))
        .and(query_param("channel_id", "c1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([
            {"Complete": "echo", "Suggestion": "echo", "Hint": "[text]",
             "Description": "Echo back text", "IconData": ""}
        ])))
        .expect(1)
        .mount(&mock)
        .await;
    let response = client
        .execute_command(&"c1".into(), &"t1".into(), &PostId::default(), "/echo hi")
        .await
        .unwrap();
    assert_eq!(response.trigger_id, "tr1");
    let found = client
        .command_suggestions(&"t1".into(), &"c1".into(), &PostId::default(), "/ec")
        .await
        .unwrap();
    assert_eq!(found[0].complete, "echo");
    assert_eq!(found[0].hint, "[text]");
}

#[tokio::test]
async fn drafts_use_the_webapp_routes_with_the_connection_id() {
    let (mock, client) = server().await;
    let client = logged_in(client);
    Mock::given(method("GET"))
        .and(path("/api/v4/users/u1/teams/t1/drafts"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([
            {"channel_id": "c1", "root_id": "", "message": "hi", "update_at": 5,
             "file_ids": null, "props": null}
        ])))
        .expect(1)
        .mount(&mock)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/v4/drafts"))
        .and(header("Connection-Id", "conn1"))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({"channel_id": "c1"})))
        .expect(1)
        .mount(&mock)
        .await;
    Mock::given(method("DELETE"))
        .and(path("/api/v4/users/u1/channels/c1/drafts/r1"))
        .and(header("Connection-Id", "conn1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"status": "OK"})))
        .expect(1)
        .mount(&mock)
        .await;
    Mock::given(method("DELETE"))
        .and(path("/api/v4/users/u1/channels/c1/drafts"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"status": "OK"})))
        .expect(1)
        .mount(&mock)
        .await;
    let user = UserId::from("u1");
    let channel = ChannelId::from("c1");
    let drafts = client.drafts(&user, &TeamId::from("t1")).await.unwrap();
    assert_eq!(drafts.len(), 1);
    assert_eq!(drafts[0].message, "hi");
    assert!(drafts[0].file_ids.is_empty());
    client.upsert_draft(&drafts[0], "conn1").await.unwrap();
    client
        .delete_draft(&user, &channel, &PostId::from("r1"), "conn1")
        .await
        .unwrap();
    client
        .delete_draft(&user, &channel, &PostId::default(), "")
        .await
        .unwrap();
}
