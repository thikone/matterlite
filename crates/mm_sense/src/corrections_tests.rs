// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

fn messages(n: usize) -> Vec<Message> {
    (0..n)
        .map(|i| Message {
            id: format!("p{i}").into(),
            at: i as i64 * 1000,
            user: "Ann".into(),
            text: "text".into(),
            root: None,
        })
        .collect()
}

fn starts(b: &[bool]) -> Vec<usize> {
    (0..b.len()).filter(|&i| b[i]).collect()
}

#[test]
fn a_start_drops_automatic_boundaries_next_to_it_and_a_join_wins() {
    let mut msgs = messages(20);
    msgs[15].root = Some("p14".into());
    let mut bounds = vec![false; 20];
    for i in [0, 6, 10, 14] {
        bounds[i] = true;
    }
    let corrections = Corrections {
        starts: ["p8".into(), "p15".into()].into(),
        joins: ["p14".into(), "p0".into()].into(),
        ..Corrections::default()
    };
    let (b, pinned) = apply_boundaries(&bounds, &msgs, &corrections, 4);
    // 6 and 10 are within 4 of the start at 8; 15 is a reply; 14 is joined; 0 stays.
    assert_eq!(starts(&b), [0, 8]);
    assert_eq!(starts(&pinned), [8]);
}

#[test]
fn without_a_gap_a_start_keeps_its_neighbours() {
    // A stored result read back applies the starts with `min_gap` 0.
    let msgs = messages(10);
    let mut bounds = vec![false; 10];
    bounds[0] = true;
    bounds[5] = true;
    let corrections = Corrections {
        starts: ["p4".into(), "p9".into()].into(),
        ..Corrections::default()
    };
    let (b, pinned) = apply_boundaries(&bounds, &msgs, &corrections, 0);
    assert_eq!(starts(&b), [0, 4, 5, 9]);
    assert_eq!(starts(&pinned), [4, 9]);
}

#[test]
fn labels_and_titles_follow_their_post() {
    let msgs = messages(10);
    let corrections = Corrections {
        labels: [(
            "p7".into(),
            LabelChoice {
                label: "Work".into(),
                topic: None,
            },
        )]
        .into(),
        titles: [("p2".into(), "Lunch".into())].into(),
        ..Corrections::default()
    };
    let labels = segment_labels(&[0, 5], &msgs, &corrections);
    assert_eq!(labels[&1].label, "Work");
    assert_eq!(segment_titles(&[0, 5], &msgs, &corrections)[&0], "Lunch");
    // After a re-segmentation the title moves with its post.
    assert_eq!(segment_titles(&[0, 1, 3], &msgs, &corrections)[&1], "Lunch");
    assert_eq!(segment_at(&[0, 5], 4), 0);
}

#[test]
fn a_start_and_a_join_of_one_post_exclude_each_other() {
    let mut c = Corrections::default();
    assert_eq!(c.set(Correction::Start("p1".into())), None);
    assert_eq!(
        c.set(Correction::Join("p1".into())),
        Some(CorrectionKind::Start)
    );
    assert!(c.starts.is_empty() && c.joins.contains("p1"));
    c.set(Correction::Title("p2".into(), "Lunch".into()));
    assert_eq!(c.list().len(), 2);
    assert!(c.remove(&"p2".into(), CorrectionKind::Title));
    assert_eq!(c.list(), [Correction::Join("p1".into())]);
    assert_eq!(
        CorrectionKind::parse(CorrectionKind::Label.as_str()),
        Some(CorrectionKind::Label)
    );
}
