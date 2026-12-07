// SPDX-License-Identifier: AGPL-3.0-only

use mm_sense::llm::{Protocol, topic_prompt};
use serde_json::json;
use wiremock::matchers::{body_partial_json, header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use super::*;

fn endpoint(protocol: Protocol, url: String) -> Endpoint {
    Endpoint {
        protocol,
        url,
        model: "m".into(),
        api_key: Some("secret".into()),
    }
}

/// `ask` blocks: off the test's runtime.
async fn ask_blocking(endpoint: Endpoint) -> Result<Answer, String> {
    tokio::task::spawn_blocking(move || {
        let client = reqwest::blocking::Client::new();
        ask(&client, &endpoint, &topic_prompt(&["Pumps".into()]))
    })
    .await
    .unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn an_openai_compatible_server_is_asked_and_answers() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .and(header("authorization", "Bearer secret"))
        .and(body_partial_json(json!({"model": "m", "temperature": 0})))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "choices": [{"message": {"content": "{\"name\": \"Pumps\"}"}}],
            "usage": {"prompt_tokens": 30, "completion_tokens": 4},
        })))
        .expect(1)
        .mount(&server)
        .await;
    let answer = ask_blocking(endpoint(Protocol::OpenAi, format!("{}/v1", server.uri())))
        .await
        .unwrap();
    assert_eq!(answer.data["name"], "Pumps");
    assert_eq!(answer.tokens_in, 30);
}

#[tokio::test(flavor = "multi_thread")]
async fn anthropic_is_asked_with_its_headers() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/messages"))
        .and(header("x-api-key", "secret"))
        .and(header("anthropic-version", llm::ANTHROPIC_VERSION))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "content": [{"type": "text", "text": "{\"name\": \"Valves\"}"}],
            "stop_reason": "end_turn",
            "usage": {"input_tokens": 50, "output_tokens": 5},
        })))
        .expect(1)
        .mount(&server)
        .await;
    let answer = ask_blocking(endpoint(Protocol::Anthropic, server.uri()))
        .await
        .unwrap();
    assert_eq!(answer.data["name"], "Valves");
    assert_eq!(answer.tokens_out, 5);
}

#[tokio::test(flavor = "multi_thread")]
async fn errors_name_the_status_and_kind_but_not_the_text() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(404).set_body_json(json!({
            "type": "error",
            "error": {"type": "not_found_error", "message": "model m: Pumps"},
        })))
        .mount(&server)
        .await;
    let error = ask_blocking(endpoint(Protocol::Anthropic, server.uri()))
        .await
        .unwrap_err();
    assert_eq!(error, "HTTP 404 not_found_error");
    // Nothing listens there.
    let error = ask_blocking(endpoint(Protocol::OpenAi, "http://127.0.0.1:9".into()))
        .await
        .unwrap_err();
    assert_eq!(error, "can't connect");
}
