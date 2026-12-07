// SPDX-License-Identifier: AGPL-3.0-only

//! Sense results and corrections in the cache (MatterLite-Sense.md §12).

use mm_cache::{Cache, Op};
use mm_model::ChannelId;
use mm_sense::{
    Correction, CorrectionKind, LabelChoice, Level, StoredChat, StoredSegment, StoredTopic,
    TitleSource,
};

fn chat() -> StoredChat {
    let segment = |first: &str, last: &str, at: i64, broad: usize| StoredSegment {
        first_post: first.into(),
        last_post: last.into(),
        first_at: at,
        messages: 12,
        title: format!("title {first}"),
        title_source: TitleSource::Keyphrases,
        broad,
        specific: broad + 2,
        label: None,
        confidence: 0.25,
        provisional: at > 5,
    };
    StoredChat {
        level: Level::Words,
        params_version: 1,
        analysed_to: Some("p2b".into()),
        since_full: 7,
        segments_at_full: 2,
        updated_at: 1000,
        segments: vec![segment("p1", "p1b", 1, 0), segment("p2", "p2b", 9, 1)],
        broad: vec![
            StoredTopic {
                idx: 0,
                parent: None,
                name: "pumps".into(),
                colour: 0,
            },
            StoredTopic {
                idx: 1,
                parent: None,
                name: "pizza".into(),
                colour: 1,
            },
        ],
        specific: vec![StoredTopic {
            idx: 2,
            parent: Some(0),
            name: "valves".into(),
            colour: 2,
        }],
    }
}

#[test]
fn results_and_corrections_are_read_back() {
    let dir = tempfile::tempdir().unwrap();
    let (mut cache, _) = Cache::open(&dir.path().join("cache.sqlite")).unwrap();
    let channel: ChannelId = "c".into();
    cache
        .apply(&[
            Op::PutSense {
                channel: channel.clone(),
                chat: Box::new(chat()),
            },
            Op::PutSenseCorrection {
                channel: channel.clone(),
                correction: Correction::Start("p5".into()),
                created_at: 1,
            },
            Op::PutSenseCorrection {
                channel: channel.clone(),
                correction: Correction::Label(
                    "p6".into(),
                    LabelChoice {
                        label: "Work".into(),
                        topic: Some("CI".into()),
                    },
                ),
                created_at: 2,
            },
            Op::PutSenseCorrection {
                channel: channel.clone(),
                correction: Correction::Title("p7".into(), "Lunch".into()),
                created_at: 3,
            },
        ])
        .unwrap();
    assert_eq!(cache.sense_chats().unwrap()[&channel], chat());
    let corrections = &cache.sense_corrections().unwrap()[&channel];
    assert!(corrections.starts.contains("p5"));
    assert_eq!(corrections.labels["p6"].topic.as_deref(), Some("CI"));
    assert_eq!(corrections.titles["p7"], "Lunch");

    // A new result replaces the old; removing the result keeps the corrections.
    let mut newer = chat();
    newer.segments.truncate(1);
    cache
        .apply(&[
            Op::PutSense {
                channel: channel.clone(),
                chat: Box::new(newer.clone()),
            },
            Op::DeleteSenseCorrection {
                channel: channel.clone(),
                post: "p7".into(),
                kind: CorrectionKind::Title,
            },
        ])
        .unwrap();
    assert_eq!(cache.sense_chats().unwrap()[&channel], newer);
    cache.apply(&[Op::DeleteSense(channel.clone())]).unwrap();
    assert!(cache.sense_chats().unwrap().is_empty());
    assert_eq!(cache.sense_corrections().unwrap()[&channel].list().len(), 2);
    // Purging the chat takes the corrections too.
    cache.apply(&[Op::PurgeChannel(channel.clone())]).unwrap();
    assert!(cache.sense_corrections().unwrap().is_empty());
}

#[test]
fn label_sets_are_read_back_in_order_and_removed() {
    use mm_sense::{Label, LabelSet};
    let dir = tempfile::tempdir().unwrap();
    let (mut cache, _) = Cache::open(&dir.path().join("cache.sqlite")).unwrap();
    let channel = ChannelId::from("c1");
    let label = |name: &str, catch_all: bool| Label {
        name: name.into(),
        description: format!("about {name}"),
        catch_all,
    };
    let set = LabelSet {
        labels: vec![
            label("Work", false),
            label("Bikes", false),
            label("Other", true),
        ],
    };
    cache
        .apply(&[Op::PutSenseLabels {
            channel: channel.clone(),
            labels: Some(set.clone()),
        }])
        .unwrap();
    assert_eq!(cache.sense_labels().unwrap()[&channel], set);
    // A new set replaces the old one, in its order.
    let mut reordered = set.clone();
    reordered.labels.swap(0, 1);
    reordered.labels[2].description = "the rest".into();
    cache
        .apply(&[Op::PutSenseLabels {
            channel: channel.clone(),
            labels: Some(reordered.clone()),
        }])
        .unwrap();
    assert_eq!(cache.sense_labels().unwrap()[&channel], reordered);
    cache
        .apply(&[Op::PutSenseLabels {
            channel: channel.clone(),
            labels: None,
        }])
        .unwrap();
    assert!(cache.sense_labels().unwrap().is_empty());
}

#[test]
fn message_vectors_are_read_back_by_model_and_go_with_their_post() {
    let dir = tempfile::tempdir().unwrap();
    let (mut cache, _) = Cache::open(&dir.path().join("cache.sqlite")).unwrap();
    let vector = |x: u8| vec![x; 8];
    cache
        .apply(&[
            Op::PutSenseVectors {
                model: "m1".into(),
                vectors: vec![("p1".into(), 11, vector(1)), ("p2".into(), 22, vector(2))],
            },
            Op::PutSenseVectors {
                model: "m2".into(),
                vectors: vec![("p1".into(), 33, vector(3))],
            },
        ])
        .unwrap();
    let m1 = cache.sense_vectors("m1").unwrap();
    assert_eq!(m1.len(), 2);
    assert_eq!(m1[&mm_model::PostId::from("p2")], (22, vector(2)));
    // An edit replaces the vector; a deleted post takes its vectors along.
    cache
        .apply(&[
            Op::PutSenseVectors {
                model: "m1".into(),
                vectors: vec![("p1".into(), 44, vector(4))],
            },
            Op::DeletePost("p2".into()),
        ])
        .unwrap();
    let m1 = cache.sense_vectors("m1").unwrap();
    assert_eq!(m1.len(), 1);
    assert_eq!(m1[&mm_model::PostId::from("p1")], (44, vector(4)));
    assert_eq!(cache.sense_vectors("m2").unwrap().len(), 1);
}

#[test]
fn language_model_answers_are_read_back_by_key() {
    let dir = tempfile::tempdir().unwrap();
    let (mut cache, _) = Cache::open(&dir.path().join("cache.sqlite")).unwrap();
    let put = |key: &str, json: &str| Op::PutSenseLlm {
        key: key.into(),
        model: "openai:qwen3".into(),
        created_at: 1,
        tokens_in: 120,
        tokens_out: 8,
        json: json.into(),
    };
    cache
        .apply(&[
            put("k1", r#"{"title":"Pumps"}"#),
            put("k2", r#"{"name":"Garden"}"#),
        ])
        .unwrap();
    cache.apply(&[put("k1", r#"{"title":"Valves"}"#)]).unwrap();
    let answers = cache.sense_llm_answers().unwrap();
    assert_eq!(answers.len(), 2);
    assert_eq!(answers["k1"], r#"{"title":"Valves"}"#);
}
