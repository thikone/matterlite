// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

fn key(at: i64) -> Key {
    (at, PostId::new(format!("p{at:03}")))
}

fn keys(range: std::ops::RangeInclusive<i64>) -> Vec<Key> {
    range.map(key).collect()
}

fn shown(timeline: &Timeline) -> Vec<Option<i64>> {
    timeline
        .items()
        .into_iter()
        .map(|id| id.map(|id| timeline.key_of(id).unwrap().0))
        .collect()
}

/// [`Timeline::entries`] as `Some(time)` for posts and `None` for holes, oldest first, with the
/// holes' indices.
fn entries(timeline: &Timeline, span: &Span) -> (Vec<Option<i64>>, Vec<usize>) {
    let mut shown = Vec::new();
    let mut holes = Vec::new();
    for entry in timeline.entries(span) {
        match entry {
            Entry::Post(id) => shown.push(Some(timeline.key_of(id).unwrap().0)),
            Entry::Hole(index) => {
                shown.push(None);
                holes.push(index);
            }
        }
    }
    (shown, holes)
}

#[test]
fn entries_match_the_items_and_number_the_holes() {
    let mut timeline = Timeline::new();
    // Three stretches, the newest not recent and the oldest not at the start: four holes.
    for range in [2..=3, 6..=7, 10..=11] {
        timeline.insert_page(Page {
            keys: keys(range),
            ..Page::default()
        });
    }
    assert_eq!(timeline.hole_count(), 4);
    let (all, holes) = entries(&timeline, &Span::all());
    let mut items = shown(&timeline);
    items.reverse();
    assert_eq!(all, items);
    assert_eq!(holes, [0, 1, 2, 3]);

    // From inside the middle stretch to inside the newest: only the hole between them.
    let span = Span {
        from: Some(key(7)),
        to: Some(key(10)),
    };
    assert_eq!(
        entries(&timeline, &span),
        (vec![Some(7), None, Some(10)], vec![2])
    );
    assert!(span.contains(&key(8)) && !span.contains(&key(11)));
    // A span starting at a stretch's first post leaves the hole above it out.
    let span = Span {
        from: Some(key(6)),
        to: None,
    };
    assert_eq!(
        entries(&timeline, &span),
        (
            vec![Some(6), Some(7), None, Some(10), Some(11), None],
            vec![2, 3]
        )
    );
}

#[test]
fn keys_around_a_key() {
    let mut timeline = Timeline::new();
    timeline.insert_page(Page {
        keys: keys(1..=5),
        reaches_newest: true,
        ..Page::default()
    });
    let before: Vec<i64> = timeline.keys_before(&key(3)).map(|key| key.0).collect();
    let after: Vec<i64> = timeline.keys_after(&key(3)).map(|key| key.0).collect();
    assert_eq!((before, after), (vec![2, 1], vec![4, 5]));
}

#[test]
fn newest_page_then_older_pages_merge() {
    let mut timeline = Timeline::new();
    timeline.insert_page(Page {
        keys: keys(7..=9),
        reaches_newest: true,
        ..Page::default()
    });
    assert!(timeline.has_recent());
    assert_eq!(shown(&timeline), [Some(9), Some(8), Some(7), None]);
    assert_eq!(timeline.oldest_of_recent(), Some(&key(7)));

    // `before=p007`: the anchor joins the page to the range.
    timeline.insert_page(Page {
        keys: keys(4..=6),
        adjacent: vec![key(7)],
        ..Page::default()
    });
    assert_eq!(timeline.ranges().len(), 1);
    timeline.insert_page(Page {
        keys: keys(1..=3),
        adjacent: vec![key(4)],
        reaches_start: true,
        ..Page::default()
    });
    assert!(timeline.is_complete());
    assert_eq!(
        shown(&timeline),
        (1..=9).rev().map(Some).collect::<Vec<_>>()
    );
}

#[test]
fn a_newer_page_without_overlap_leaves_a_hole() {
    let mut timeline = Timeline::new();
    timeline.insert_page(Page {
        keys: keys(1..=3),
        reaches_newest: true,
        reaches_start: true,
        ..Page::default()
    });
    // After a long offline time the `since` sync hit the cap: the newest page is loaded on
    // its own and doesn't reach the old posts.
    timeline.insert_page(Page {
        keys: keys(20..=22),
        reaches_newest: true,
        ..Page::default()
    });
    assert_eq!(timeline.ranges().len(), 2);
    assert!(!timeline.ranges()[0].recent && timeline.ranges()[1].recent);
    assert_eq!(timeline.holes(), [(key(20), key(3))]);
    assert_eq!(
        shown(&timeline),
        [
            Some(22),
            Some(21),
            Some(20),
            None,
            Some(3),
            Some(2),
            Some(1)
        ]
    );

    // Backfill from the newer side closes it.
    timeline.insert_page(Page {
        keys: keys(4..=19),
        // `before=p020`; the server names p003 as `prev_post_id`.
        adjacent: vec![key(20), key(3)],
        ..Page::default()
    });
    assert!(timeline.is_complete());
    assert!(timeline.holes().is_empty());
}

#[test]
fn live_posts_join_only_a_recent_range() {
    let mut timeline = Timeline::new();
    assert!(!timeline.insert_live(key(5)), "never loaded");
    assert_eq!(timeline.post_ids().count(), 0);

    timeline.insert_page(Page {
        keys: keys(1..=3),
        reaches_newest: true,
        ..Page::default()
    });
    assert!(timeline.insert_live(key(6)));
    assert_eq!(timeline.newest(), Some(&key(6)));
    // p005 arrived before the page was loaded and is inside the range now.
    assert_eq!(shown(&timeline)[..4], [Some(6), Some(5), Some(3), Some(2)]);
}

#[test]
fn empty_channel_accepts_live_posts() {
    let mut timeline = Timeline::new();
    timeline.insert_page(Page {
        reaches_newest: true,
        reaches_start: true,
        ..Page::default()
    });
    assert!(timeline.is_complete() && timeline.has_recent());
    assert!(timeline.insert_live(key(1)));
    assert!(timeline.is_complete());
    assert_eq!(shown(&timeline), [Some(1)]);
}

#[test]
fn remove_and_rekey() {
    let mut timeline = Timeline::new();
    timeline.insert_page(Page {
        keys: keys(1..=3),
        reaches_newest: true,
        reaches_start: true,
        ..Page::default()
    });
    let pending = (10, PostId::new("me:10"));
    timeline.insert_live(pending.clone());
    timeline.rekey(&pending.1, 12);
    assert_eq!(timeline.key_of(&pending.1), Some((12, pending.1.clone())));
    assert_eq!(timeline.len(), 4);

    assert!(timeline.remove(&PostId::new("p002")));
    assert!(!timeline.remove(&PostId::new("p002")));
    assert_eq!(shown(&timeline), [Some(12), Some(3), Some(1)]);
}

#[test]
fn reinserting_a_post_with_a_new_time_moves_it() {
    let mut timeline = Timeline::new();
    timeline.insert_page(Page {
        keys: vec![key(1), key(2)],
        reaches_newest: true,
        reaches_start: true,
        ..Page::default()
    });
    timeline.insert_page(Page {
        keys: vec![(5, PostId::new("p001"))],
        reaches_newest: true,
        adjacent: vec![key(2)],
        ..Page::default()
    });
    assert_eq!(timeline.len(), 2);
    assert_eq!(timeline.newest(), Some(&(5, PostId::new("p001"))));
}
