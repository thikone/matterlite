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
        let open = apply_names(
            &mut named,
            &messages,
            &endpoint,
            &|key| answers.get(key).cloned(),
            true,
        );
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
    // An answer without a name is an answer: the analysis's title stays, nothing is asked.
    let mut blank = answers.clone();
    let first = title_prompt(
        &messages,
        sense.segments[0].span,
        &sense.segments[0]
            .analysed
            .title
            .split(" · ")
            .map(str::to_owned)
            .collect::<Vec<_>>(),
    );
    blank.insert(first.key(&endpoint), json!({"title": ""}));
    let (kept, open) = run(&blank);
    assert!(open.iter().all(|p| p.task != Task::Title));
    assert_eq!(kept.segments[0].title, sense.segments[0].title);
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

fn label_set() -> crate::LabelSet {
    let label = |name: &str, description: &str, catch_all: bool| crate::Label {
        name: name.into(),
        description: description.into(),
        catch_all,
    };
    crate::LabelSet {
        labels: vec![
            label("Plumbing", "pump valve tank", false),
            label("Food", "pizza cheese", false),
            label("Other", "", true),
        ],
    }
}

#[test]
fn dates_are_utc_days() {
    assert_eq!(date(0), "1970-01-01");
    assert_eq!(date(1_762_646_400_000), "2025-11-09");
    assert_eq!(date(951_782_400_000), "2000-02-29");
    assert_eq!(date(-86_400_000), "1969-12-31");
}

#[test]
fn labelling_asks_in_batches_with_descriptions_and_excerpts() {
    let messages = chat();
    let sense = crate::analyse_words(
        &messages,
        &crate::Corrections::default(),
        &crate::Params::default(),
        i64::MAX,
    );
    let set = label_set();
    let small = Endpoint {
        protocol: Protocol::OpenAi,
        ..openai()
    };
    let prompts = label_prompts(&sense, &messages, &set, &small);
    // 9 segments fit one batch of 100.
    assert_eq!(prompts.len(), 1);
    let p = &prompts[0];
    assert!(
        p.user
            .starts_with("Labels:\n- Plumbing: pump valve tank\n- Food: pizza cheese\n- Other\n")
    );
    assert!(p.user.contains("other messages"));
    assert!(p.user.contains("\n0 | 1970-01-01 | 12 msgs | "));
    assert_eq!(
        p.schema["properties"]["assignments"]["items"]["properties"]["label"]["enum"],
        json!(["Plumbing", "Food", "Other"])
    );
    // Answers outside the segments or the labels are left out.
    let answer = json!({"assignments": [
        {"segment": 0, "label": "Plumbing"},
        {"segment": 1, "label": "Food"},
        {"segment": 99, "label": "Food"},
        {"segment": 2, "label": "Gardens"},
    ]});
    assert_eq!(
        read_labels(&answer, &set, sense.segments.len()),
        [(0, 0), (1, 1)]
    );
}

#[test]
fn suggestions_are_asked_for_the_catch_alls_segments() {
    let messages = chat();
    let set = label_set();
    let mut sense = crate::analyse_words(
        &messages,
        &crate::Corrections::default(),
        &crate::Params::default(),
        i64::MAX,
    );
    // The gardening conversations in the catch-all.
    for (k, s) in sense.segments.iter_mut().enumerate() {
        s.broad = if k % 3 == 2 { 2 } else { k % 3 };
    }
    let other: Vec<usize> = (0..sense.segments.len()).filter(|k| k % 3 == 2).collect();
    let p = suggest_prompt(&sense, &messages, &set).unwrap();
    assert!(p.user.starts_with("Existing labels:\n- Plumbing"));
    let rows = p.user.lines().filter(|l| l.contains(" msgs | ")).count();
    assert_eq!(rows, other.len());
    let answer = json!({"labels": [
        {"name": "Gardening", "description": "hedge frost compost", "segments": [2, 5]},
        {"name": "food", "description": "taken", "segments": []},
        {"name": "", "description": "unnamed", "segments": []},
    ]});
    assert_eq!(
        read_suggestions(&answer, &set),
        [Suggestion {
            name: "Gardening".into(),
            description: "hedge frost compost".into(),
            segments: vec![2, 5],
        }]
    );
    // Nothing in the catch-all: nothing to ask.
    let everything = crate::LabelSet {
        labels: vec![label_set().labels[2].clone()],
    };
    let mut none = sense.clone();
    none.segments.iter_mut().for_each(|s| s.broad = 9);
    assert!(suggest_prompt(&none, &messages, &everything).is_none());
}

/// `n` messages a minute apart, with an hour's pause before each index in `pauses`.
fn timed(n: usize, pauses: &[usize]) -> Vec<Message> {
    let mut at = 0;
    (0..n)
        .map(|i| {
            at += if pauses.contains(&i) {
                3_600_000
            } else {
                60_000
            };
            Message {
                id: format!("m{i}").into(),
                at,
                user: "Ann Lee".into(),
                text: format!("message {i}"),
                root: None,
            }
        })
        .collect()
}

#[test]
fn windows_are_cut_at_the_longest_pause_near_their_size() {
    // 600 messages: a pause before 230 (inside 200..300) cuts the first window there.
    let messages = timed(600, &[230, 470]);
    assert_eq!(windows(&messages, 250), [(0, 230), (230, 470), (470, 600)]);
    // A short chat is one window; up to 1.2 × size too.
    assert_eq!(windows(&timed(280, &[]), 250), [(0, 280)]);
    assert!(windows(&[], 250).is_empty());
}

#[test]
fn segment_answers_start_at_the_window_and_stay_inside_it() {
    let answer = json!({"segments": [
        {"start": 120, "title": "Second"},
        {"start": 104, "title": "**First**"},
        {"start": 300, "title": "Outside"},
        {"start": 120, "title": "Twice"},
    ]});
    assert_eq!(
        read_segments(&answer, 100, 200),
        [
            (100, "First".into()),
            (104, "First".into()),
            (120, "Second".into())
        ]
    );
    let p = segment_prompt(&timed(3, &[]), 0, 3);
    assert!(p.user.starts_with(
        "Messages (index | time | sender | text):\n0 | 1970-01-01 00:01 | Ann | message 0"
    ));
}

#[test]
fn groupings_give_every_segment_a_topic() {
    let titles: Vec<String> = ["Pump", "Valve", "Pizza", "Forgotten"]
        .map(String::from)
        .to_vec();
    let answer = json!({"groups": [
        {"name": "Home", "topics": [
            {"name": "Plumbing", "segments": [0, 1]},
        ]},
        {"name": "Food", "topics": [
            {"name": "Dinner", "segments": [2, 0, 9]},
        ]},
    ]});
    let g = read_grouping(&answer, &titles);
    assert_eq!(g.broad, [0, 0, 1, 2]);
    assert_eq!(g.specific, [0, 0, 1, 2]);
    assert_eq!(g.broad_names, ["Home", "Food", "Other"]);
    assert_eq!(g.specific_names, ["Plumbing", "Dinner", "Forgotten"]);
}

#[test]
fn segmentation_asks_window_by_window_then_groups() {
    use std::collections::HashMap;
    let messages = timed(600, &[230, 470]);
    let endpoint = openai();
    let now = messages.last().unwrap().at + 1000;
    let mut answers: HashMap<String, Value> = HashMap::new();
    let run = |answers: &HashMap<String, Value>, now: i64| {
        segmentation(&messages, &endpoint, &|key| answers.get(key).cloned(), now)
    };
    // The last window (130 messages) waits while the chat is in progress.
    let (seg, open) = run(&answers, now);
    assert_eq!(seg, Segmentation::default());
    assert_eq!(open.len(), 2);
    assert!(open.iter().all(|p| p.task == Task::Segments));
    // Only the second answered: nothing covered yet (they count from the start).
    answers.insert(
        open[1].key(&endpoint),
        json!({"segments": [{"start": 300, "title": "B"}]}),
    );
    let (seg, _) = run(&answers, now);
    assert_eq!(seg.covered, 0);
    answers.insert(
        open[0].key(&endpoint),
        json!({"segments": [{"start": 0, "title": "A"}]}),
    );
    let (seg, open) = run(&answers, now);
    assert_eq!(seg.covered, 470);
    assert_eq!(seg.starts, [0, 230, 300]);
    assert_eq!(seg.titles, ["A", "B", "B"]);
    // Then the grouping of those segments.
    assert_eq!(open.len(), 1);
    assert_eq!(open[0].task, Task::Grouping);
    assert!(
        open[0]
            .user
            .contains("\n2 | 1970-01-01 | 170 msgs | B | message 300")
    );
    // A day later the last window is asked too.
    let (_, open) = run(&answers, now + SETTLED);
    assert_eq!(open.len(), 1);
    assert_eq!(open[0].task, Task::Segments);
}
