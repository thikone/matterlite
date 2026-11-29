// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

const MINUTE: i64 = 60_000;

const SUBJECTS: [[&str; 7]; 4] = [
    ["pump", "valve", "tank", "leak", "pressure", "gauge", "seal"],
    [
        "pizza", "cheese", "menu", "oven", "dough", "tomato", "basil",
    ],
    [
        "garden", "hedge", "frost", "soil", "compost", "rake", "tulip",
    ],
    [
        "train", "ticket", "station", "platform", "delay", "carriage", "luggage",
    ],
];

fn text(subject: usize, k: usize) -> String {
    (0..5)
        .map(|j| SUBJECTS[subject][(k * 3 + j * 5) % 7])
        .collect::<Vec<_>>()
        .join(" ")
}

/// `conversations` of 12 messages, on the four subjects in turn, 7 hours apart.
fn chat(conversations: usize) -> Vec<Message> {
    let mut messages = Vec::new();
    for c in 0..conversations {
        for k in 0..12 {
            let n = messages.len();
            messages.push(Message {
                id: format!("p{n:04}").into(),
                at: (c as i64 * 7 * 60 + k as i64) * MINUTE,
                user: if k % 2 == 0 { "Ann" } else { "Bob" }.into(),
                text: text(c % 4, k),
                root: None,
            });
        }
    }
    messages
}

fn starts(sense: &ChatSense) -> Vec<usize> {
    sense.segments.iter().map(|s| s.span.start).collect()
}

/// What stays of a segment when others change: title and topics.
fn kept(s: &chat::Segment) -> (String, usize, usize) {
    (s.title.clone(), s.broad, s.specific)
}

fn run(messages: Vec<Message>) -> (ChatModel, ChatSense) {
    ChatModel::analyse(
        messages,
        &Corrections::default(),
        &Params::default(),
        i64::MAX,
        None,
    )
}

#[test]
fn new_messages_leave_the_older_segments_alone() {
    let (mut model, before) = run(chat(10));
    assert_eq!(starts(&before), (0..10).map(|c| c * 12).collect::<Vec<_>>());
    assert!(before.has_lanes());
    let after = model.update(chat(11), &Corrections::default(), i64::MAX);
    assert_eq!(starts(&after), (0..11).map(|c| c * 12).collect::<Vec<_>>());
    for k in 0..10 {
        assert_eq!(
            kept(&after.segments[k]),
            kept(&before.segments[k]),
            "segment {k}"
        );
    }
    // The new conversation is on the subject of conversations 2 and 6.
    assert_eq!(after.segments[10].specific, after.segments[2].specific);
    assert_eq!(model.since_full(), 12);
}

#[test]
fn an_edit_or_a_delete_changes_only_its_segment() {
    let (mut model, before) = run(chat(10));
    let mut messages = chat(10);
    messages[30].text = text(3, 99);
    let after = model.update(messages.clone(), &Corrections::default(), i64::MAX);
    assert_eq!(starts(&after), starts(&before));
    for k in (0..10).filter(|&k| k != 2) {
        assert_eq!(
            kept(&after.segments[k]),
            kept(&before.segments[k]),
            "segment {k}"
        );
    }
    // A deleted message: its segment is one shorter, the others shift but keep their data.
    messages.remove(50);
    let after = model.update(messages, &Corrections::default(), i64::MAX);
    assert_eq!(after.segments[4].span.len(), 11);
    assert_eq!(
        after.segments[6].span.start,
        before.segments[6].span.start - 1
    );
    assert_eq!(kept(&after.segments[6]), kept(&before.segments[6]));
}

#[test]
fn a_correction_splits_without_a_full_analysis() {
    let (mut model, before) = run(chat(10));
    let corrections = Corrections {
        starts: ["p0030".into()].into(),
        ..Corrections::default()
    };
    let after = model.update(chat(10), &corrections, i64::MAX);
    assert_eq!(after.segments.len(), before.segments.len() + 1);
    assert_eq!(after.segments[3].span.start, 30);
    assert!(after.segments[3].split_by_user);
    for k in 4..10 {
        assert_eq!(
            kept(&after.segments[k + 1]),
            kept(&before.segments[k]),
            "segment {k}"
        );
    }
    assert_eq!(model.since_full(), 0);
}

#[test]
fn a_restored_model_continues_from_the_stored_result() {
    let (model, before) = run(chat(10));
    let stored = model.stored(&before, 0);
    // Unchanged: the stored result as it was.
    let snapshot = stored.snapshot(
        &chat(10),
        &Corrections::default(),
        &Params::default(),
        i64::MAX,
    );
    assert_eq!(snapshot.segments, before.segments);
    // Two more conversations while the app was closed.
    let (mut restored, after) = ChatModel::restore(
        &stored,
        chat(12),
        &Corrections::default(),
        &Params::default(),
        i64::MAX,
    );
    assert_eq!(starts(&after), (0..12).map(|c| c * 12).collect::<Vec<_>>());
    for k in 0..10 {
        assert_eq!(
            kept(&after.segments[k]),
            kept(&before.segments[k]),
            "segment {k}"
        );
    }
    assert_eq!(after.segments[11].specific, after.segments[3].specific);
    assert_eq!(restored.since_full(), 24);
    // And it updates like any model.
    let more = restored.update(chat(13), &Corrections::default(), i64::MAX);
    assert_eq!(more.segments.len(), 13);
}

#[test]
fn a_full_analysis_again_keeps_the_topic_numbers() {
    let (mut model, before) = run(chat(12));
    // A new participant changes the names left out of titles: a full analysis.
    let mut messages = chat(12);
    messages.push(Message {
        id: "p9999".into(),
        at: messages.last().unwrap().at + MINUTE,
        user: "Cyd".into(),
        text: text(0, 1),
        root: None,
    });
    let after = model.update(messages, &Corrections::default(), i64::MAX);
    assert_eq!(model.since_full(), 0);
    // Specific topics are the four subjects again, under their old numbers. (Broad topics
    // pair the subjects up again, which may come out differently.)
    for k in 0..12 {
        assert_eq!(
            after.segments[k].specific, before.segments[k].specific,
            "segment {k}"
        );
    }
}

#[test]
fn messages_are_compared_by_id_and_text() {
    let old = chat(2);
    let mut new = old.clone();
    new.remove(3);
    new[7].text = "changed".into();
    new.push(Message {
        id: "p9999".into(),
        at: i64::MAX,
        user: "Ann".into(),
        text: "new".into(),
        root: None,
    });
    let changes = diff(&old, &new);
    assert_eq!(changes.gone, [3, 8]);
    assert_eq!(changes.dirty, [3, 7, 23]);
    assert_eq!(changes.added, 2);
    assert_eq!(changes.kept[2], Some(2));
    assert_eq!(changes.kept[3], Some(4));
}

#[test]
fn a_chat_of_few_words_is_analysed_by_its_pauses() {
    let messages: Vec<Message> = (0..12)
        .map(|i| Message {
            id: format!("p{i:02}").into(),
            at: i as i64 * 60 * MINUTE,
            user: "Ann".into(),
            text: if i < 6 { "ok" } else { "fine" }.into(),
            root: None,
        })
        .collect();
    let (mut model, sense) = run(messages[..10].to_vec());
    assert_eq!(sense.posts.len(), 10);
    let after = model.update(messages, &Corrections::default(), i64::MAX);
    assert_eq!(after.posts.len(), 12);
}
