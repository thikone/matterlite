// SPDX-License-Identifier: AGPL-3.0-only

use mm_sense::{Corrections, Level, Message, Params, Rows, text};
use serde_json::json;

use super::*;

const MINUTE: i64 = 60_000;
/// 2026-09-01 12:00 UTC.
const SEP_1: i64 = 1_788_264_000_000;
const DAY: i64 = 24 * 60 * MINUTE;
const SUBJECTS: [&str; 3] = [
    "the pump valve leaks into the tank again",
    "pizza place menu tonight with extra cheese",
    "garden hedge trimming before winter frost",
];
/// Conversations of 10 messages 20 days apart: pump, pizza, pump, garden.
const PLAN: [usize; 4] = [0, 1, 0, 2];

fn clock() -> Clock {
    let utc: mm_model::User = serde_json::from_value(json!({
        "id": "me", "timezone": {"useAutomaticTimezone": "true", "automaticTimezone": "UTC"},
    }))
    .unwrap();
    Clock {
        zone: mm_store::Zone::of(&utc),
        military: true,
    }
}

fn chat() -> (Vec<Message>, Vec<Vec<f32>>) {
    let mut messages = Vec::new();
    let mut rows = Vec::new();
    for (c, &topic) in PLAN.iter().enumerate() {
        for k in 0..10 {
            messages.push(Message {
                id: format!("p{}", messages.len()).into(),
                at: SEP_1 + c as i64 * 20 * DAY + k * MINUTE,
                user: if k % 2 == 0 { "Ann Lee" } else { "Bob Ray" }.into(),
                text: SUBJECTS[topic].into(),
                root: None,
            });
            let mut row = vec![(k as f32 * 0.37).sin() * 0.1; 3];
            row[topic] = 1.0;
            rows.push(row);
        }
    }
    (messages, rows)
}

/// The analysis, with conversation 2 split at p25 (two segments of one episode).
fn sense() -> ChatSense {
    sense_with(Corrections {
        starts: ["p25".into()].into(),
        ..Corrections::default()
    })
}

fn sense_with(corrections: Corrections) -> ChatSense {
    let (messages, rows) = chat();
    let terms: Vec<Vec<String>> = messages.iter().map(|m| text::terms(&m.text)).collect();
    mm_sense::analyse(
        &messages,
        &terms,
        &Rows::from_rows(&rows),
        Level::Embedding,
        &corrections,
        &Params::default(),
        i64::MAX,
    )
}

fn posts() -> Vec<Arc<Post>> {
    chat()
        .0
        .iter()
        .map(|m| {
            Arc::new(
                serde_json::from_value(json!({"id": m.id, "create_at": m.at, "message": m.text}))
                    .unwrap(),
            )
        })
        .collect()
}

fn describe(entries: &[Entry]) -> Vec<String> {
    entries
        .iter()
        .map(|entry| match entry {
            Entry::Month {
                month,
                count,
                matches,
                open,
            } => format!(
                "{} {}{}{}",
                month.label(),
                count,
                matches.map(|m| format!(" ({m})")).unwrap_or_default(),
                if *open { " open" } else { "" }
            ),
            Entry::Topic {
                post,
                segments,
                child,
                ..
            } => format!(
                "{}topic {post} {}-{}",
                if *child { "  " } else { "" },
                segments.0,
                segments.1
            ),
            Entry::Day { label, count, .. } => format!("day {label} {count}"),
            Entry::Message { post, depth } => format!("{}msg {post}", "  ".repeat(*depth as usize)),
        })
        .collect()
}

fn build(
    sense: Option<&ChatSense>,
    matches: Option<&HashSet<PostId>>,
    topic_match: Option<&dyn Fn(&str) -> bool>,
    open: &OpenMonths,
) -> Vec<Entry> {
    build_only(sense, matches, topic_match, open, None)
}

fn build_only(
    sense: Option<&ChatSense>,
    matches: Option<&HashSet<PostId>>,
    topic_match: Option<&dyn Fn(&str) -> bool>,
    open: &OpenMonths,
    only: Option<&HashSet<PostId>>,
) -> Vec<Entry> {
    let posts = posts();
    let clock = clock();
    outline(&Input {
        posts: &posts,
        sense,
        clock: &clock,
        matches,
        topic_match,
        open,
        only,
    })
}

#[test]
fn episodes_by_month_oldest_first_with_the_newest_month_open() {
    let sense = sense();
    assert_eq!(sense.segments.len(), 5);
    let lines = build(Some(&sense), None, None, &OpenMonths::default());
    assert_eq!(
        describe(&lines),
        [
            "September 2026 2",
            "October 2026 3 open",
            // The split conversation: its topic, then its two segments.
            "topic p20 2-3",
            "  topic p20 2-2",
            "  topic p25 3-3",
            "topic p30 4-4",
        ]
    );
    let Entry::Topic { title, .. } = &lines[2] else {
        panic!()
    };
    assert_eq!(*title, sense.specific[sense.segments[2].specific].name);

    // September opened by the user; the choice survives JSON.
    let mut open = OpenMonths::default();
    let newest = newest_month(&lines);
    let september = Month {
        year: 2026,
        month: 9,
    };
    open.toggle(september, newest);
    let open = OpenMonths::from_json(&open.to_json());
    assert!(open.is_open(september, newest));
    let lines = build(Some(&sense), None, None, &open);
    assert_eq!(
        describe(&lines)[..3],
        ["September 2026 2 open", "topic p0 0-0", "topic p10 1-1"]
    );
}

#[test]
fn searching_messages_shows_them_under_their_topics() {
    let sense = sense();
    let matches: HashSet<PostId> = ["p12", "p27", "p31"]
        .into_iter()
        .map(PostId::from)
        .collect();
    let lines = build(Some(&sense), Some(&matches), None, &OpenMonths::default());
    assert_eq!(
        describe(&lines),
        [
            "September 2026 2 (1) open",
            "topic p10 1-1",
            "  msg p12",
            "October 2026 3 (2) open",
            "topic p20 2-3",
            "  topic p25 3-3",
            "    msg p27",
            "topic p30 4-4",
            "  msg p31",
        ]
    );
}

#[test]
fn searching_topics_and_dates_matches_titles_names_and_days() {
    let sense = sense();
    let garden = |text: &str| text.contains("garden");
    let lines = build(Some(&sense), None, Some(&garden), &OpenMonths::default());
    assert_eq!(
        describe(&lines),
        ["October 2026 3 (1) open", "topic p30 4-4"]
    );
    let date = |text: &str| text.contains("2026-09-21");
    let lines = build(Some(&sense), None, Some(&date), &OpenMonths::default());
    assert_eq!(
        describe(&lines),
        ["September 2026 2 (1) open", "topic p10 1-1"]
    );
}

#[test]
fn a_filter_or_range_keeps_the_entries_with_its_messages() {
    let sense = sense();
    // The Calendar's range over the last conversation, plus one message of the split one.
    let only: HashSet<PostId> = ["p27", "p30", "p31"]
        .into_iter()
        .map(PostId::from)
        .collect();
    let lines = build_only(
        Some(&sense),
        None,
        None,
        &OpenMonths::default(),
        Some(&only),
    );
    assert_eq!(
        describe(&lines),
        [
            "October 2026 3 open",
            "topic p20 2-3",
            "  topic p25 3-3",
            "topic p30 4-4",
        ]
    );
    // Matches outside it don't count.
    let matches: HashSet<PostId> = ["p12", "p31"].into_iter().map(PostId::from).collect();
    let lines = build_only(
        Some(&sense),
        Some(&matches),
        None,
        &OpenMonths::default(),
        Some(&only),
    );
    assert_eq!(
        describe(&lines),
        ["October 2026 3 (1) open", "topic p30 4-4", "  msg p31"]
    );
    // Days without an analysis.
    let lines = build_only(None, None, None, &OpenMonths::default(), Some(&only));
    assert_eq!(
        describe(&lines),
        [
            "October 2026 2 open",
            "day Sun 11 Oct 1",
            "day Sat 31 Oct 2"
        ]
    );
}

#[test]
fn without_an_analysis_days_are_the_entries() {
    let lines = build(None, None, None, &OpenMonths::default());
    assert_eq!(
        describe(&lines),
        [
            "September 2026 2",
            "October 2026 2 open",
            "day Sun 11 Oct 10",
            "day Sat 31 Oct 10",
        ]
    );
    let matches: HashSet<PostId> = ["p3"].into_iter().map(PostId::from).collect();
    let lines = build(None, Some(&matches), None, &OpenMonths::default());
    assert_eq!(
        describe(&lines),
        ["September 2026 2 (1) open", "day Tue 1 Sep 10", "  msg p3"]
    );
}

#[test]
fn the_current_line_is_the_top_message_s_segment() {
    let sense = sense();
    let clock = clock();
    let lines = build(Some(&sense), None, None, &OpenMonths::default());
    let at = |n: usize| SEP_1 + (n / 10) as i64 * 20 * DAY + (n % 10) as i64 * MINUTE;
    // A segment row rather than its episode's heading.
    assert_eq!(
        current_line(&lines, Some(&sense), &"p26".into(), at(26), &clock),
        Some(4)
    );
    assert_eq!(
        current_line(&lines, Some(&sense), &"p33".into(), at(33), &clock),
        Some(5)
    );
    // In a closed month: the month of its episode.
    assert_eq!(
        current_line(&lines, Some(&sense), &"p5".into(), at(5), &clock),
        Some(0)
    );
    // Searching: a matching message is its own current line; its neighbours, their segment's.
    let matches: HashSet<PostId> = ["p12", "p27", "p31"]
        .into_iter()
        .map(PostId::from)
        .collect();
    let found = build(Some(&sense), Some(&matches), None, &OpenMonths::default());
    assert_eq!(
        current_line(&found, Some(&sense), &"p27".into(), at(27), &clock),
        Some(6)
    );
    assert_eq!(
        current_line(&found, Some(&sense), &"p28".into(), at(28), &clock),
        Some(5)
    );
    let days = build(None, None, None, &OpenMonths::default());
    assert_eq!(
        current_line(&days, None, &"p35".into(), at(35), &clock),
        Some(3)
    );
}

#[test]
fn focus_picks_segments_and_steps_through_them() {
    // The pizza conversation in a topic of its own, so the others form a focus with a gap.
    let sense = sense_with(Corrections {
        starts: ["p25".into()].into(),
        labels: [(
            "p10".into(),
            mm_sense::LabelChoice {
                label: String::new(),
                topic: Some("Pizza".into()),
            },
        )]
        .into(),
        ..Corrections::default()
    });
    let rest = TopicFocus::Specific(sense.segments[0].specific);
    let focused: Vec<usize> = (0..5).filter(|&k| rest.contains(&sense, k)).collect();
    assert_eq!(focused, [0, 2, 3, 4]);
    assert_eq!(summary(&sense, Some(rest)), "4 segments, 30 messages");
    assert_eq!(summary(&sense, None), "5 segments, 40 messages");
    let pizza = TopicFocus::Specific(sense.segments[1].specific);
    assert_eq!(pizza.name(&sense), "Pizza");
    assert_eq!(step(&sense, Some(rest), Some(0), true), Some(2));
    assert_eq!(step(&sense, Some(rest), Some(4), true), None);
    assert_eq!(step(&sense, Some(rest), Some(2), false), Some(0));
    assert_eq!(step(&sense, Some(pizza), None, false), Some(1));
    assert_eq!(step(&sense, None, Some(0), true), Some(1));
    let broad = TopicFocus::Broad(sense.segments[4].broad);
    assert!(broad.contains(&sense, 4));
    // The user's topic gone (its correction removed): the focus on it means nothing.
    assert!(pizza.exists(&sense));
    assert!(!pizza.exists(&self::sense()));
    assert_eq!(
        TopicFocus::LowConfidence.name(&sense),
        "Low confidence (to check)"
    );
}
