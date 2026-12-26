// SPDX-License-Identifier: AGPL-3.0-only

use mm_model::PostId;
use mm_store::Page;

use super::*;

const DAY: i64 = 86_400_000;

fn key(id: &str, day: i64) -> Key {
    (day * DAY, PostId::from(id))
}

/// A stretch of posts, one a day from `from` to `to`.
fn stretch(timeline: &mut Timeline, name: &str, from: i64, to: i64, newest: bool) {
    timeline.insert_page(Page {
        keys: (from..=to)
            .map(|day| key(&format!("{name}{day}"), day))
            .collect(),
        reaches_newest: newest,
        reaches_start: false,
        adjacent: Vec::new(),
    });
}

fn job(timeline: &Timeline, from_day: i64, to_day: i64) -> Option<Job> {
    span_job(
        &ChannelId::from("c"),
        timeline,
        from_day * DAY,
        to_day * DAY,
    )
}

fn newer(anchor: &str) -> Option<Job> {
    Some(Job::Newer {
        channel: "c".into(),
        anchor: anchor.into(),
        count: SPAN_PAGE,
    })
}

fn older(anchor: &str) -> Option<Job> {
    Some(Job::Older {
        channel: "c".into(),
        anchor: anchor.into(),
        count: SPAN_PAGE,
    })
}

#[test]
fn a_span_not_loaded_pages_from_the_nearer_stretch() {
    // ReportedIssues.md CAL-001: a click on a day not loaded loads it
    let mut timeline = Timeline::new();
    // days 10–20 and 100–110 (the newest) loaded: older history, and a gap 21–99
    stretch(&mut timeline, "a", 10, 20, false);
    stretch(&mut timeline, "b", 100, 110, true);
    // a day near the older stretch: after its newest
    assert_eq!(job(&timeline, 30, 31), newer("a20"));
    // a day near the newer one: before its oldest
    assert_eq!(job(&timeline, 90, 91), older("b100"));
    // before the oldest loaded post: before it
    assert_eq!(job(&timeline, 2, 3), older("a10"));
    // a month across the older stretch's end: after it, from inside the month
    assert_eq!(job(&timeline, 15, 45), newer("a20"));
    // loaded days need nothing
    assert_eq!(job(&timeline, 12, 14), None);
    assert_eq!(job(&timeline, 100, 111), None);
}

#[test]
fn the_newest_posts_not_loaded_page_after_the_newest_loaded() {
    let mut timeline = Timeline::new();
    stretch(&mut timeline, "a", 10, 20, false);
    assert_eq!(job(&timeline, 40, 41), newer("a20"));
    // nothing loaded: no side to page from
    assert_eq!(job(&Timeline::new(), 40, 41), None);
}
