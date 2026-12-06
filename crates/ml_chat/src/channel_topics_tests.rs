// SPDX-License-Identifier: AGPL-3.0-only

use mm_model::Post;
use mm_sense::{Corrections, Level, Message, Params, Rows, text};
use serde_json::json;

use super::*;

const MINUTE: i64 = 60_000;
const SUBJECTS: [&str; 3] = [
    "the pump valve leaks into the tank again",
    "pizza place menu tonight with extra cheese",
    "garden hedge trimming before winter frost",
];

/// Six conversations of 10 messages on the subjects in turn, hours apart.
fn analysed(corrections: &Corrections) -> ChatSense {
    let mut messages = Vec::new();
    let mut rows = Vec::new();
    let mut at = 0;
    for conversation in 0..6 {
        let topic = conversation % 3;
        at += 7 * 60 * MINUTE;
        for k in 0..10 {
            at += MINUTE;
            messages.push(Message {
                id: format!("p{}", messages.len()).into(),
                at,
                user: if k % 2 == 0 { "Ann Lee" } else { "Bob Ray" }.into(),
                text: SUBJECTS[topic].into(),
                root: None,
            });
            let mut row = vec![(k as f32 * 0.37).sin() * 0.1; 3];
            row[topic] = 1.0;
            rows.push(row);
        }
    }
    let terms: Vec<Vec<String>> = messages.iter().map(|m| text::terms(&m.text)).collect();
    mm_sense::analyse(
        &messages,
        &terms,
        &Rows::from_rows(&rows),
        Level::Embedding,
        corrections,
        &Params::default(),
        i64::MAX,
    )
}

fn post_row(id: &str, consecutive: bool) -> Row {
    let post: Post = serde_json::from_value(json!({"id": id, "message": id})).unwrap();
    Row::Post {
        post: Arc::new(post),
        consecutive,
        pending: None,
    }
}

#[test]
fn dividers_go_above_segment_starts_and_break_the_run_of_posts() {
    let sense = analysed(&Corrections::default());
    assert_eq!(sense.segments.len(), 6);
    // The first segment's divider only when the rows reach the chat's start.
    let starts = divider_posts(&sense, false);
    assert_eq!(starts.len(), 5);
    assert!(!starts.contains(&PostId::from("p0")));
    assert!(divider_posts(&sense, true).contains(&PostId::from("p0")));

    let rows = vec![
        post_row("p9", true),
        post_row("p10", true),
        post_row("p11", true),
    ];
    let rows = add_dividers(rows, &starts);
    let kinds: Vec<String> = rows
        .iter()
        .map(|row| match row {
            Row::Topic(post) => format!("topic {post}"),
            Row::Post {
                post, consecutive, ..
            } => format!("{}{}", post.id, if *consecutive { "" } else { " header" }),
            _ => "other".to_owned(),
        })
        .collect();
    assert_eq!(kinds, ["p9", "topic p10", "p10 header", "p11"]);
    // A hole above a divider is keyed by the post under it.
    assert_eq!(
        rows[1].key(rows.get(2)),
        crate::timeline::RowKey::Topic("p10".into())
    );
}

#[test]
fn a_chat_with_one_segment_has_no_dividers() {
    let sense = analysed(&Corrections {
        joins: ["p10", "p20", "p30", "p40", "p50"]
            .into_iter()
            .map(PostId::from)
            .collect(),
        ..Corrections::default()
    });
    assert_eq!(sense.segments.len(), 1);
    assert!(divider_posts(&sense, true).is_empty());
}

#[test]
fn a_divider_shows_title_topic_and_what_the_user_changed() {
    let sense = analysed(&Corrections {
        starts: ["p15".into()].into(),
        titles: [("p16".into(), "Cheese".into())].into(),
        ..Corrections::default()
    });
    let data = divider_data(&sense, &"p15".into()).unwrap();
    assert_eq!(data.title, "Cheese");
    assert_eq!(data.note.as_deref(), Some("split by you, renamed by you"));
    assert!(!data.topic.is_empty());
    let plain = divider_data(&sense, &"p10".into()).unwrap();
    assert_eq!(plain.note, None);
    // Only a segment's first post has a divider.
    assert!(divider_data(&sense, &"p11".into()).is_none());
}

#[test]
fn the_menu_offers_what_the_segment_allows() {
    let sense = analysed(&Corrections {
        titles: [("p12".into(), "Pizza".into())].into(),
        ..Corrections::default()
    });
    let labels = |k: usize, topics: bool| -> Vec<String> {
        menu_items(&sense, k, topics)
            .into_iter()
            .flatten()
            .map(|(_, label)| label)
            .collect()
    };
    assert_eq!(labels(0, false), ["Rename…", "Set topic…"]);
    assert_eq!(
        labels(1, false),
        [
            "Rename…",
            "Set topic…",
            "Merge with previous topic",
            "Remove my correction"
        ]
    );
    // Topics of the segment's lane other than its own, then a new one; no empty group.
    let topics = menu_items(&sense, 0, true);
    assert!(topics.iter().all(|group| !group.is_empty()));
    assert_eq!(topics.last().unwrap()[0].0, TopicItem::NewTopic);
    let s = &sense.segments[0];
    for (item, _) in topics.iter().flatten() {
        let TopicItem::Topic(t) = item else {
            continue;
        };
        assert_ne!(*t, s.specific);
        assert_eq!(sense.specific[*t].parent, Some(s.broad));
    }
}

#[test]
fn dragging_a_divider_moves_its_boundary() {
    let sense = analysed(&Corrections::default());
    // Down by three messages: the automatic start is joined, the new one set.
    assert_eq!(
        moved_boundary(&sense, 2, 23),
        Some(vec![
            SenseChange::Set(Correction::Join("p20".into())),
            SenseChange::Set(Correction::Start("p23".into())),
        ])
    );
    // Not past a neighbour, not in place, and not the first segment's.
    assert_eq!(moved_boundary(&sense, 2, 30), None);
    assert_eq!(moved_boundary(&sense, 2, 10), None);
    assert_eq!(moved_boundary(&sense, 2, 20), None);
    assert_eq!(moved_boundary(&sense, 0, 3), None);

    // The user's own start is removed rather than joined.
    let split = analysed(&Corrections {
        starts: ["p25".into()].into(),
        ..Corrections::default()
    });
    let k = split.segment_of(&"p25".into()).unwrap();
    assert_eq!(
        moved_boundary(&split, k, 27),
        Some(vec![
            SenseChange::Remove {
                post: "p25".into(),
                kind: CorrectionKind::Start,
            },
            SenseChange::Set(Correction::Start("p27".into())),
        ])
    );
}

/// [`analysed`]'s chat without vectors, with a label set.
fn labelled(corrections: &Corrections) -> ChatSense {
    let mut messages = Vec::new();
    let mut at = 0;
    for conversation in 0..6 {
        at += 7 * 60 * MINUTE;
        for k in 0..10 {
            at += MINUTE;
            messages.push(Message {
                id: format!("p{}", messages.len()).into(),
                at,
                user: if k % 2 == 0 { "Ann Lee" } else { "Bob Ray" }.into(),
                text: SUBJECTS[conversation % 3].into(),
                root: None,
            });
        }
    }
    let label = |name: &str, description: &str, catch_all: bool| mm_sense::Label {
        name: name.into(),
        description: description.into(),
        catch_all,
    };
    let set = mm_sense::LabelSet {
        labels: vec![
            label("Plumbing", "pump valve tank", false),
            label("Food", "pizza menu cheese", false),
            label("Other", "", true),
        ],
    };
    mm_sense::ChatModel::analyse_labelled(
        messages,
        corrections,
        Some(&set),
        &Params::default(),
        i64::MAX,
        None,
    )
    .1
}

#[test]
fn with_a_label_set_the_menu_sets_labels_and_the_chip_names_them() {
    let sense = labelled(&Corrections::default());
    let names = |groups: Vec<Vec<(TopicItem, String)>>| -> Vec<String> {
        groups
            .into_iter()
            .flatten()
            .map(|(_, label)| label)
            .collect()
    };
    assert_eq!(
        names(menu_items(&sense, 0, false)),
        ["Rename…", "Set label…", "Set topic…"]
    );
    // The other labels, then a new one.
    assert_eq!(
        names(label_items(&sense, 0)),
        ["Food", "Other", "New label…"]
    );
    assert_eq!(label_items(&sense, 0)[0][0].0, TopicItem::Label(1));
    let data = divider_data(&sense, &"p10".into()).unwrap();
    assert_eq!(data.topic, "Food");
    assert!(data.labelled);
    assert_eq!(data.colour, 1);

    // A label the user set.
    let sense = labelled(&Corrections {
        labels: [(
            "p20".into(),
            LabelChoice {
                label: "Food".into(),
                topic: None,
            },
        )]
        .into(),
        ..Corrections::default()
    });
    let data = divider_data(&sense, &"p20".into()).unwrap();
    assert_eq!(data.topic, "Food");
    assert_eq!(data.note.as_deref(), Some("label set by you"));
    assert!(!data.low);
}
