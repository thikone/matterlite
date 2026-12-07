// SPDX-License-Identifier: AGPL-3.0-only

use super::*;
use crate::corrections::LabelChoice;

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
        None,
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

fn labels() -> LabelSet {
    let label = |name: &str, description: &str, catch_all: bool| crate::Label {
        name: name.into(),
        description: description.into(),
        catch_all,
    };
    LabelSet {
        labels: vec![
            label("Plumbing", "pump valve tank leak", false),
            label("Food", "pizza cheese menu oven", false),
            label("Other", "", true),
        ],
    }
}

fn run_labelled(messages: Vec<Message>, labels: Option<&LabelSet>) -> (ChatModel, ChatSense) {
    ChatModel::analyse_labelled(
        messages,
        &Corrections::default(),
        labels,
        &Params::default(),
        i64::MAX,
        None,
    )
}

/// Each segment's label: conversations on the first two subjects take their labels, the
/// others the catch-all.
fn expected_labels(conversations: usize) -> Vec<usize> {
    (0..conversations).map(|c| (c % 4).min(2)).collect()
}

#[test]
fn a_label_set_files_every_segment_under_one_label() {
    let set = labels();
    let (_, sense) = run_labelled(chat(12), Some(&set));
    assert_eq!(sense.labels.as_ref(), Some(&set));
    let broad: Vec<usize> = sense.segments.iter().map(|s| s.broad).collect();
    assert_eq!(broad, expected_labels(12));
    let names: Vec<&str> = sense.broad.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(names, ["Plumbing", "Food", "Other"]);
    // Specific topics lie inside their label; the catch-all holds two subjects.
    for s in &sense.segments {
        assert_eq!(sense.specific[s.specific].parent, Some(s.broad));
    }
    assert_ne!(sense.segments[2].specific, sense.segments[3].specific);
    // The catch-all ranks lowest: its six segments fill the low third and half the middle.
    for s in &sense.segments {
        if s.broad == 2 {
            assert_eq!(s.confidence, crate::labels::CATCH_ALL_SCORE);
            assert!(s.third < 2);
        } else {
            assert!(s.confidence > crate::labels::CATCH_ALL_SCORE);
            assert!(s.third >= 1);
        }
    }
}

#[test]
fn relabelling_keeps_the_segments() {
    let (mut model, before) = run(chat(12));
    let set = labels();
    let after = model.relabel(Some(set.clone()), &Corrections::default(), i64::MAX);
    assert_eq!(starts(&after), starts(&before));
    let titles = |s: &ChatSense| {
        s.segments
            .iter()
            .map(|s| s.title.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(titles(&after), titles(&before));
    let broad: Vec<usize> = after.segments.iter().map(|s| s.broad).collect();
    assert_eq!(broad, expected_labels(12));
    assert_eq!(model.labels(), Some(&set));
    // Without the set again: the discovered topics, numbered as before the labels.
    let back = model.relabel(None, &Corrections::default(), i64::MAX);
    assert_eq!(back.labels, None);
    assert_eq!(starts(&back), starts(&before));
    let broad = |s: &ChatSense| s.segments.iter().map(|s| s.broad).collect::<Vec<_>>();
    assert_eq!(broad(&back), broad(&before));
    assert_ne!(back.broad[0].name, "Plumbing");
}

#[test]
fn new_segments_are_labelled_without_a_full_analysis() {
    let set = labels();
    let (mut model, before) = run_labelled(chat(12), Some(&set));
    let after = model.update(chat(14), &Corrections::default(), i64::MAX);
    assert_eq!(model.since_full(), 24);
    let broad: Vec<usize> = after.segments.iter().map(|s| s.broad).collect();
    assert_eq!(broad, expected_labels(14));
    // Conversation 12 is on the subject of conversation 0: its topic too.
    assert_eq!(after.segments[12].specific, before.segments[0].specific);
    assert_eq!(after.segments[13].specific, before.segments[1].specific);
}

#[test]
fn a_users_label_moves_the_segment_into_that_label() {
    let set = labels();
    let corrections = Corrections {
        labels: [(
            "p0030".into(),
            LabelChoice {
                label: "Food".into(),
                topic: None,
            },
        )]
        .into(),
        ..Corrections::default()
    };
    let (_, sense) = ChatModel::analyse_labelled(
        chat(12),
        &corrections,
        Some(&set),
        &Params::default(),
        i64::MAX,
        None,
    );
    let s = &sense.segments[2];
    assert_eq!(s.broad, 1);
    assert!(s.topic_by_user);
    assert_eq!(sense.specific[s.specific].parent, Some(1));
    assert_eq!(s.third, 2);
}

#[test]
fn a_result_stored_with_other_labels_is_analysed_again() {
    let set = labels();
    let (model, before) = run_labelled(chat(12), Some(&set));
    let stored = model.stored(&before, 0);
    assert!(stored.labelled_by(Some(&set)));
    assert!(!stored.labelled_by(None));
    assert_eq!(stored.segments[0].label.as_deref(), Some("Plumbing"));
    let none = Corrections::default();
    let p = Params::default();
    // The same labels: it continues, and labels new segments.
    let (_, restored) =
        ChatModel::restore_labelled(&stored, chat(13), &none, Some(&set), &p, i64::MAX);
    assert_eq!(restored.segments[12].broad, 0);
    assert_eq!(restored.labels.as_ref(), Some(&set));
    // Without them: discovered topics.
    let (_, plain) = ChatModel::restore_labelled(&stored, chat(12), &none, None, &p, i64::MAX);
    assert_eq!(plain.labels, None);
    assert_ne!(plain.broad[0].name, "Plumbing");
}

/// Given vectors for [`chat`]: one direction per subject, with a wobble.
fn rows(conversations: usize) -> Rows {
    let rows: Vec<Vec<f32>> = (0..conversations * 12)
        .map(|i| {
            let mut row = vec![((i as f32) * 0.37).sin() * 0.1; 8];
            row[(i / 12) % 4] = 1.0;
            row
        })
        .collect();
    Rows::from_rows(&rows)
}

fn run_embedded(conversations: usize) -> (ChatModel, ChatSense) {
    ChatModel::analyse_with(
        chat(conversations),
        Source::Embedded(rows(conversations)),
        &Corrections::default(),
        None,
        &Params::default(),
        i64::MAX,
        None,
    )
}

#[test]
fn embedded_vectors_give_an_embedding_result_kept_up_to_date() {
    let (mut model, before) = run_embedded(10);
    assert_eq!(before.level, Level::Embedding);
    assert_eq!(model.level(), Level::Embedding);
    assert_eq!(starts(&before), (0..10).map(|c| c * 12).collect::<Vec<_>>());
    assert!(before.has_lanes());
    let after = model.update_with(
        chat(11),
        Source::Embedded(rows(11)),
        &Corrections::default(),
        i64::MAX,
    );
    assert_eq!(after.level, Level::Embedding);
    assert_eq!(model.since_full(), 12);
    for k in 0..10 {
        assert_eq!(kept(&after.segments[k]), kept(&before.segments[k]), "{k}");
    }
    // Conversation 10 is on the subject of conversation 2.
    assert_eq!(after.segments[10].specific, after.segments[2].specific);
    // Without a model again: analysed from scratch at that level.
    let words = model.update(chat(11), &Corrections::default(), i64::MAX);
    assert_eq!(words.level, Level::Words);
    assert_eq!(model.level(), Level::Words);
    assert_eq!(model.since_full(), 0);
}

#[test]
fn a_result_stored_at_another_level_is_analysed_again() {
    let none = Corrections::default();
    let p = Params::default();
    let (model, words) = run(chat(10));
    let stored = model.stored(&words, 0);
    let (model, sense) = ChatModel::restore_with(
        &stored,
        chat(10),
        Source::Embedded(rows(10)),
        &none,
        None,
        &p,
        i64::MAX,
    );
    assert_eq!((sense.level, model.since_full()), (Level::Embedding, 0));
    // Stored at the embedding level: it continues from there.
    let stored = model.stored(&sense, 0);
    let (model, again) = ChatModel::restore_with(
        &stored,
        chat(11),
        Source::Embedded(rows(11)),
        &none,
        None,
        &p,
        i64::MAX,
    );
    assert_eq!((again.level, model.since_full()), (Level::Embedding, 12));
    assert_eq!(again.segments.len(), 11);
}

#[test]
fn a_language_models_labels_take_the_labellers_place() {
    let set = labels();
    let (mut model, before) = run_labelled(chat(12), Some(&set));
    assert_eq!(before.segments[2].broad, 2);
    let none = Corrections::default();
    // Conversation 2 (gardens: the catch-all) filed under Food by the model.
    let labels: HashMap<PostId, usize> = [(before.segments[2].first_post.clone(), 1)].into();
    let after = model
        .set_llm_labels(labels.clone(), &none, i64::MAX)
        .unwrap();
    assert_eq!(after.segments[2].broad, 1);
    assert_eq!(after.specific[after.segments[2].specific].parent, Some(1));
    assert_eq!(starts(&after), starts(&before));
    // The same labels again change nothing.
    assert!(model.set_llm_labels(labels, &none, i64::MAX).is_none());
    // They survive updates and full analyses alike.
    let updated = model.update(chat(13), &none, i64::MAX);
    assert_eq!(updated.segments[2].broad, 1);
    // The user's label still wins.
    let corrections = Corrections {
        labels: [(
            before.segments[2].first_post.clone(),
            LabelChoice {
                label: "Plumbing".into(),
                topic: None,
            },
        )]
        .into(),
        ..Corrections::default()
    };
    let mine = model.update(chat(13), &corrections, i64::MAX);
    assert_eq!(mine.segments[2].broad, 0);
    // Without them: the labeller's label again.
    let back = model
        .set_llm_labels(HashMap::new(), &none, i64::MAX)
        .unwrap();
    assert_eq!(back.segments[2].broad, 2);
}

#[test]
fn a_language_models_segmentation_replaces_the_boundaries_it_covers() {
    let none = Corrections::default();
    let (mut model, before) = run(chat(12));
    assert_eq!(before.segments.len(), 12);
    let id = |i: usize| -> PostId { format!("p{i:04}").into() };
    // The model covers conversations 0..6, merges 2 and 3, and splits 4 in two.
    let starts = [0, 12, 24, 48, 54, 60];
    let segments = LlmSegments {
        covered_to: Some(id(71)),
        starts: starts.iter().map(|&i| id(i)).collect(),
        titles: starts
            .iter()
            .enumerate()
            .map(|(k, &i)| (id(i), format!("Part {k}")))
            .collect(),
        topics: Some(LlmTopics {
            of: [
                (id(0), (0, 0)),
                (id(12), (1, 1)),
                (id(24), (0, 2)),
                (id(48), (0, 0)),
                (id(54), (0, 0)),
                (id(60), (1, 1)),
            ]
            .into(),
            broad_names: vec!["Home".into(), "Food".into()],
            specific_names: vec!["Pumps".into(), "Pizza".into(), "Garden".into()],
        }),
    };
    let after = model
        .set_llm_segments(Some(segments.clone()), &none, i64::MAX)
        .unwrap();
    let first: Vec<usize> = after.segments.iter().map(|s| s.span.start).collect();
    // Its starts up to message 71, then the automatic ones.
    assert_eq!(first, [0, 12, 24, 48, 54, 60, 72, 84, 96, 108, 120, 132]);
    assert_eq!(after.segments[1].title, "Part 1");
    assert_eq!(after.segments[1].title_source, chat::TitleSource::Llm);
    assert_ne!(after.segments[6].title_source, chat::TitleSource::Llm);
    // Its topics with their names; later segments join the nearest of them.
    assert_eq!(after.specific[after.segments[1].specific].name, "Pizza");
    assert_eq!(after.broad[after.segments[1].broad].name, "Food");
    assert_eq!(after.segments[3].specific, after.segments[0].specific);
    assert_eq!(after.segments[8].specific, after.segments[0].specific);
    assert_eq!(after.segments[9].specific, after.segments[1].specific);
    assert!(
        model
            .set_llm_segments(Some(segments), &none, i64::MAX)
            .is_none()
    );
    // New messages: the covered part stays.
    let updated = model.update(chat(13), &none, i64::MAX);
    assert_eq!(updated.segments[2].span, after.segments[2].span);
    assert_eq!(updated.segments[2].title, "Part 2");
    // Without it: the automatic boundaries again.
    let back = model.set_llm_segments(None, &none, i64::MAX).unwrap();
    assert_eq!(back.segments.len(), 13);
    // Discovered topics numbered afresh (from the first segment), not after the model's
    // groups.
    assert_eq!(back.segments[0].broad, 0);
    assert_eq!(back.segments[0].specific, 0);
}
