// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

const MINUTE: i64 = 60_000;

const TOPICS: [&str; 3] = [
    "the pump valve leaks into the tank again",
    "pizza place menu tonight with extra cheese",
    "garden hedge trimming before winter frost",
];

/// Nine conversations of 12 messages, three on each subject in turn, with long pauses
/// between; a reply to the first at the end.
fn chat() -> (Vec<Message>, Rows) {
    let mut messages = Vec::new();
    let mut rows = Vec::new();
    let mut at = 0;
    for conversation in 0..9 {
        let topic = conversation % 3;
        at += 7 * 60 * MINUTE;
        for k in 0..12 {
            at += MINUTE;
            messages.push(Message {
                id: format!("p{}", messages.len()).into(),
                at,
                user: if k % 2 == 0 { "Ann Lee" } else { "Bob Ray" }.into(),
                text: TOPICS[topic].into(),
                root: None,
            });
            let wobble = (k as f32 * 0.37).sin() * 0.1;
            let mut row = vec![wobble; 3];
            row[topic] = 1.0;
            rows.push(row);
        }
    }
    at += MINUTE;
    messages.push(Message {
        id: "reply".into(),
        at,
        user: "Bob Ray".into(),
        text: "about that pump".into(),
        root: Some("p3".into()),
    });
    rows.push(vec![1.0, 0.0, 0.0]);
    (messages, Rows::from_rows(&rows))
}

fn run(corrections: &Corrections, now: i64) -> ChatSense {
    let (messages, vectors) = chat();
    let terms: Vec<Vec<String>> = messages.iter().map(|m| text::terms(&m.text)).collect();
    analyse(
        &messages,
        &terms,
        &vectors,
        Level::Embedding,
        corrections,
        &Params::default(),
        now,
    )
}

#[test]
fn conversations_become_segments_with_topics_and_titles() {
    let sense = run(&Corrections::default(), i64::MAX);
    let starts: Vec<usize> = sense.segments.iter().map(|s| s.span.start).collect();
    assert_eq!(starts, (0..9).map(|k| k * 12).collect::<Vec<_>>());
    let s = &sense.segments;
    assert_eq!(s[0].specific, s[3].specific);
    assert_ne!(s[0].specific, s[1].specific);
    assert_ne!(s[0].broad, s[1].broad);
    assert!(sense.has_lanes());
    assert_eq!(s[0].title_source, TitleSource::Keyphrases);
    assert!(s[0].title.contains("pump valve"), "{}", s[0].title);
    assert!(s[1].title.contains("pizza place"), "{}", s[1].title);
    assert!(!s.iter().any(|s| s.provisional));
    // The reply sits in the last conversation but belongs to its root's segment.
    assert_eq!(sense.segment_of(&"reply".into()), Some(0));
    assert_eq!(sense.segment_of(&"p100".into()), Some(8));
    assert_eq!(sense.episodes.len(), 9);
}

#[test]
fn corrections_split_and_rename() {
    let corrections = Corrections {
        starts: ["p18".into()].into(),
        titles: [("p20".into(), "Cheese".into())].into(),
        ..Corrections::default()
    };
    let sense = run(&corrections, i64::MAX);
    let starts: Vec<usize> = sense.segments.iter().map(|s| s.span.start).collect();
    assert_eq!(starts[..4], [0, 12, 18, 24]);
    assert!(sense.segments[2].split_by_user);
    assert_eq!(sense.segments[2].title, "Cheese");
    assert_eq!(sense.segments[2].title_source, TitleSource::User);
}

#[test]
fn segments_list_their_corrections_and_keep_what_was_analysed() {
    let corrections = Corrections {
        starts: ["p18".into()].into(),
        joins: ["p24".into()].into(),
        titles: [("p20".into(), "Cheese".into())].into(),
        ..Corrections::default()
    };
    let sense = run(&corrections, i64::MAX);
    let s = &sense.segments;
    assert_eq!(s[2].span.start, 18);
    // The join merged the next conversation into the split-off part.
    assert_eq!(s[3].span.start, 36);
    assert!(!s[1].corrected());
    assert_eq!(
        s[2].corrections,
        vec![
            Correction::Start("p18".into()),
            Correction::Join("p24".into()),
            Correction::Title("p20".into(), "Cheese".into()),
        ]
    );
    assert_eq!(s[2].title, "Cheese");
    assert_ne!(s[2].analysed.title, "Cheese");
    assert_eq!(s[2].analysed.title_source, TitleSource::Keyphrases);
}

#[test]
fn a_user_topic_moves_the_segment_or_makes_a_topic() {
    let plain = run(&Corrections::default(), i64::MAX);
    let pump = plain.segments[0].specific;
    let pump_name = plain.specific[pump].name.clone();
    let corrections = Corrections {
        labels: [
            (
                "p13".into(),
                LabelChoice {
                    label: String::new(),
                    topic: Some(pump_name),
                },
            ),
            (
                "p26".into(),
                LabelChoice {
                    label: plain.broad[plain.segments[0].broad].name.clone(),
                    topic: Some("Hedges".into()),
                },
            ),
        ]
        .into(),
        ..Corrections::default()
    };
    let sense = run(&corrections, i64::MAX);
    let s = &sense.segments;
    // Into an existing topic, with its lane.
    assert_eq!(s[1].specific, pump);
    assert_eq!(s[1].broad, s[0].broad);
    assert!(s[1].topic_by_user);
    assert_eq!(s[1].third, 2);
    assert_eq!(s[1].analysed.specific, plain.segments[1].specific);
    // A new topic in the named lane.
    let hedges = s[2].specific;
    assert_eq!(sense.specific[hedges].name, "Hedges");
    assert!(sense.specific[hedges].by_user);
    assert_eq!(sense.specific[hedges].parent, Some(s[0].broad));
    assert_eq!(s[2].broad, s[0].broad);
    assert_eq!(sense.specific[hedges].segments, vec![2]);
    // The cache keeps the analysis, not the user's topic.
    let stored = crate::StoredChat::of(&sense, 0, 0, 0);
    assert_eq!(stored.segments[2].specific, plain.segments[2].specific);
    assert!(stored.specific.iter().all(|t| t.name != "Hedges"));
}

#[test]
fn the_newest_messages_of_a_live_chat_are_provisional() {
    let (messages, _) = chat();
    let last = messages.last().unwrap().at;
    let corrections = Corrections {
        starts: ["p106".into()].into(),
        ..Corrections::default()
    };
    assert!(
        run(&corrections, last + MINUTE)
            .segments
            .last()
            .unwrap()
            .provisional
    );
    // Six hours later the conversation is over.
    assert!(
        !run(&corrections, last + 7 * 60 * MINUTE)
            .segments
            .last()
            .unwrap()
            .provisional
    );
}

#[test]
fn short_text_is_its_own_title() {
    let (title, source) = generated_title(
        &[Message {
            id: "a".into(),
            at: 0,
            user: "Ann".into(),
            text: "see you at five".into(),
            root: None,
        }],
        &["five".into()],
        &Params::default(),
    );
    assert_eq!(
        (title.as_str(), source),
        ("see you at five", TitleSource::Text)
    );
    assert_eq!(shorten("abcdef", 4), "abc…");
}
