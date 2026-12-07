// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

fn openai() -> Endpoint {
    Endpoint {
        protocol: Protocol::OpenAi,
        url: "http://localhost:1234/v1/".into(),
        model: "qwen3".into(),
        api_key: None,
    }
}

fn anthropic() -> Endpoint {
    Endpoint {
        protocol: Protocol::Anthropic,
        url: String::new(),
        model: String::new(),
        api_key: Some("sk-secret".into()),
    }
}

fn prompt() -> Prompt {
    topic_prompt(&["Pump repair".into(), "Valve leak".into()])
}

fn message(user: &str, text: &str) -> Message {
    Message {
        id: format!("p{}", text.len()).into(),
        at: 0,
        user: user.into(),
        text: text.into(),
        root: None,
    }
}

#[test]
fn openai_requests_ask_for_json_by_schema() {
    let r = request(&openai(), &prompt());
    assert_eq!(r.url, "http://localhost:1234/v1/chat/completions");
    assert!(!r.headers.iter().any(|(k, _)| k == "authorization"));
    assert_eq!(r.body["model"], "qwen3");
    assert_eq!(r.body["messages"][0]["role"], "system");
    assert_eq!(r.body["response_format"]["type"], "json_schema");
    assert_eq!(
        r.body["response_format"]["json_schema"]["schema"],
        prompt().schema
    );
    assert_eq!(r.body["max_tokens"], 256);
    let with_key = Endpoint {
        api_key: Some("k".into()),
        ..openai()
    };
    assert!(
        request(&with_key, &prompt())
            .headers
            .contains(&("authorization".into(), "Bearer k".into()))
    );
}

#[test]
fn anthropic_requests_use_the_messages_api_with_json_output() {
    let r = request(&anthropic(), &prompt());
    assert_eq!(r.url, "https://api.anthropic.com/v1/messages");
    assert!(
        r.headers
            .contains(&("x-api-key".into(), "sk-secret".into()))
    );
    assert!(
        r.headers
            .contains(&("anthropic-version".into(), ANTHROPIC_VERSION.into()))
    );
    assert_eq!(r.body["model"], ANTHROPIC_MODEL);
    assert_eq!(r.body["system"], prompt().system);
    assert_eq!(r.body["messages"][0]["content"], prompt().user);
    assert_eq!(r.body["output_config"]["format"]["type"], "json_schema");
    // The API version rejects sampling parameters.
    assert!(r.body.get("temperature").is_none());
    // Neither the key nor the chat text in debug output.
    let shown = format!("{:?} {r:?}", anthropic());
    assert!(!shown.contains("sk-secret") && !shown.contains("Pump"));
}

#[test]
fn openai_answers_are_read_from_content_or_reasoning() {
    let body = json!({
        "choices": [{"message": {"content": "{\"name\": \"Pumps\"}"}}],
        "usage": {"prompt_tokens": 12, "completion_tokens": 3},
    });
    let answer = parse_response(Protocol::OpenAi, &body).unwrap();
    assert_eq!(answer.data["name"], "Pumps");
    assert_eq!((answer.tokens_in, answer.tokens_out), (12, 3));
    // In reasoning_content, with text around it.
    let body = json!({"choices": [{"message": {
        "content": "",
        "reasoning_content": "Thinking… {\"name\": \"Valves\"} done",
    }}]});
    assert_eq!(
        parse_response(Protocol::OpenAi, &body).unwrap().data["name"],
        "Valves"
    );
    let cut = json!({"choices": [{"message": {"content": ""}, "finish_reason": "length"}]});
    assert_eq!(
        parse_response(Protocol::OpenAi, &cut),
        Err(LlmError::Stopped("length".into()))
    );
    let empty = json!({"choices": [{"message": {"content": "no idea"}}]});
    assert_eq!(
        parse_response(Protocol::OpenAi, &empty),
        Err(LlmError::NoJson)
    );
}

#[test]
fn anthropic_answers_are_read_from_text_blocks() {
    let body = json!({
        "content": [{"type": "text", "text": "{\"title\": \"Garden hedge\"}"}],
        "stop_reason": "end_turn",
        "usage": {"input_tokens": 40, "output_tokens": 9},
    });
    let answer = parse_response(Protocol::Anthropic, &body).unwrap();
    assert_eq!(answer.data["title"], "Garden hedge");
    assert_eq!((answer.tokens_in, answer.tokens_out), (40, 9));
    for stop in ["refusal", "max_tokens"] {
        let body = json!({"content": [], "stop_reason": stop});
        assert_eq!(
            parse_response(Protocol::Anthropic, &body),
            Err(LlmError::Stopped(stop.into()))
        );
    }
}

#[test]
fn cache_keys_follow_the_model_and_every_input() {
    let key = prompt().key(&openai());
    assert_eq!(key.len(), 32);
    assert_eq!(key, prompt().key(&openai()));
    assert_ne!(key, prompt().key(&anthropic()));
    let other = topic_prompt(&["Pump repair".into()]);
    assert_ne!(key, other.key(&openai()));
    // The key and URL don't change it: the model does.
    let elsewhere = Endpoint {
        url: "http://lan:1234/v1".into(),
        api_key: Some("x".into()),
        ..openai()
    };
    assert_eq!(key, prompt().key(&elsewhere));
}

#[test]
fn excerpts_name_senders_and_stop_at_the_limit() {
    let messages = vec![
        message("Ann Lee", "the pump leaks"),
        message("Bob Ray", &"x".repeat(400)),
        message("Ann Lee", "fixed"),
    ];
    let all = Span { start: 0, end: 3 };
    let text = excerpt(&messages, &[all], 1500);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines[0], "Ann: the pump leaks");
    // Long messages are cut at 300 characters.
    assert_eq!(lines[1].len(), "Bob: ".len() + 300);
    assert_eq!(lines[2], "Ann: fixed");
    assert_eq!(excerpt(&messages, &[all], 30), "Ann: the pump leaks");
    let p = title_prompt(&messages, all, &["pump".into(), "leak".into()]);
    assert!(p.user.contains("Keywords: pump, leak"));
    assert_eq!(p.task, Task::Title);
}

#[test]
fn names_are_tidied() {
    for (raw, clean) in [
        ("Pump repair", "Pump repair"),
        ("**Title:** \"Pump repair\"", "Pump repair"),
        ("pump_repair", "pump repair"),
        ("Valve-leak", "Valve leak"),
        (
            "One two three four five six seven",
            "One two three four five six",
        ),
        ("Garden\nsecond line", "Garden"),
        ("«Ремонт насоса»", "Ремонт насоса"),
        ("Names of the pumps", "Names of the pumps"),
        ("Title - Pump", "Pump"),
    ] {
        assert_eq!(clean_name(&json!({"title": raw})), clean, "{raw}");
    }
    assert_eq!(clean_name(&json!({"name": "Bikes"})), "Bikes");
    assert_eq!(clean_name(&json!({})), "");
}

/// Nine conversations of 12 messages on three subjects in turn, 7 hours apart.
fn chat() -> Vec<Message> {
    const SUBJECTS: [&str; 3] = [
        "the pump valve leaks into the tank again and the pressure gauge drops",
        "pizza place menu tonight with extra cheese and fresh basil from the oven",
        "garden hedge trimming before winter frost and compost for the tulip beds",
    ];
    (0..108)
        .map(|i| Message {
            id: format!("p{i:03}").into(),
            at: ((i / 12) as i64 * 7 * 60 + (i % 12) as i64) * 60_000,
            user: if i % 2 == 0 { "Ann Lee" } else { "Bob Ray" }.into(),
            text: format!("{} round {}", SUBJECTS[(i / 12) % 3], i / 12),
            root: None,
        })
        .collect()
}

#[test]
fn names_come_in_titles_then_topics_then_broad_topics() {
    use std::collections::HashMap;
    let messages = chat();
    let corrections = crate::Corrections {
        titles: [("p012".into(), "Mine".into())].into(),
        ..Default::default()
    };
    let sense = crate::analyse_words(&messages, &corrections, &crate::Params::default(), i64::MAX);
    let endpoint = openai();
    let mut answers: HashMap<String, Value> = HashMap::new();
    let run = |answers: &HashMap<String, Value>| {
        let mut named = sense.clone();
        let open = apply_names(&mut named, &messages, &endpoint, &|key| {
            answers.get(key).cloned()
        });
        (named, open)
    };
    // Every title but the user's is asked first.
    let (_, open) = run(&answers);
    assert_eq!(open.len(), sense.segments.len() - 1);
    assert!(open.iter().all(|p| p.task == Task::Title));
    for (k, p) in open.iter().enumerate() {
        answers.insert(
            p.key(&endpoint),
            json!({"title": format!("**Title:** Part {k}")}),
        );
    }
    // Then the topics, named from those titles.
    let (named, open) = run(&answers);
    assert_eq!(named.segments[0].title, "Part 0");
    assert_eq!(named.segments[0].title_source, TitleSource::Llm);
    assert_eq!(named.segments[1].title, "Mine");
    assert_eq!(named.segments[1].title_source, TitleSource::User);
    let used = |topics: &[crate::Topic]| topics.iter().filter(|t| !t.segments.is_empty()).count();
    assert_eq!(open.len(), used(&sense.specific));
    assert!(
        open.iter()
            .all(|p| p.task == Task::TopicName && p.user.contains("- Part"))
    );
    for (k, p) in open.iter().enumerate() {
        answers.insert(p.key(&endpoint), json!({"name": format!("Topic {k}")}));
    }
    // Then the broad topics, from the topics' names.
    let (_, open) = run(&answers);
    assert_eq!(open.len(), used(&sense.broad));
    assert!(open.iter().all(|p| p.user.contains("- Topic")));
    for (k, p) in open.iter().enumerate() {
        answers.insert(p.key(&endpoint), json!({"name": format!("Group {k}")}));
    }
    let (named, open) = run(&answers);
    assert!(open.is_empty());
    assert!(
        named
            .specific
            .iter()
            .filter(|t| !t.segments.is_empty())
            .all(|t| t.name.starts_with("Topic"))
    );
    assert!(
        named
            .broad
            .iter()
            .filter(|t| !t.segments.is_empty())
            .all(|t| t.name.starts_with("Group"))
    );
}
