// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

#[test]
fn a_short_chat_fits_and_a_long_one_keeps_a_line_per_page() {
    // 100 messages in 600 px, 20 per page: it fits, 6 px a message.
    let fits = Geometry::new(600., 100, vec![], 20.);
    assert_eq!(fits.scale, 6.);
    assert_eq!(fits.length(), 600.);
    // 24,000 messages: a page of 20 keeps a line, 0.8 px a message; the map scrolls.
    let long = Geometry::new(600., 24_000, vec![], 20.);
    assert!((long.scale - 0.8).abs() < 1e-6);
    assert!((long.length() - 19_200.).abs() < 0.5);
    // Gaps take their blocks out of the height that fits.
    let gapped = Geometry::new(600., 100, vec![0, 50], 20.);
    assert!((gapped.scale - (600. - 56.) / 100.).abs() < 1e-6);
}

#[test]
fn ranks_and_gaps_round_trip_through_pixels() {
    // Gaps at the start, in the middle and at the end.
    let g = Geometry {
        n: 10,
        scale: 10.,
        gaps: vec![0, 5, 10],
    };
    assert_eq!(g.at(5.), Some(Hit::Gap(0)));
    assert_eq!(g.y_start(0), GAP_HEIGHT);
    assert_eq!(g.at(g.y_start(0) + 1.), Some(Hit::Rank(0)));
    assert_eq!(g.y_start(5), 50. + 2. * GAP_HEIGHT);
    assert_eq!(g.at(g.gap_top(1) + 1.), Some(Hit::Gap(1)));
    for rank in 0..10 {
        assert_eq!(
            g.at(g.y_start(rank) + 0.5),
            Some(Hit::Rank(rank)),
            "rank {rank}"
        );
        assert_eq!(g.y_end(rank) - g.y_start(rank), 10.);
    }
    assert_eq!(g.at(g.length() - 1.), Some(Hit::Gap(2)));
    assert_eq!(g.length(), 100. + 3. * GAP_HEIGHT);
    // Past the end: the last rank.
    let plain = Geometry {
        n: 10,
        scale: 10.,
        gaps: vec![],
    };
    assert_eq!(plain.at(500.), Some(Hit::Rank(9)));
}

#[test]
fn following_keeps_the_band_clear_of_the_arrows_and_centres_after_a_jump() {
    let room = ARROW_HEIGHT + ARROW_MARGIN;
    // In view: no change.
    assert_eq!(MapState::follow(100., (200., 210.), 500., 5000.), 100.);
    // Into the bottom arrow: just enough to clear it.
    assert_eq!(
        MapState::follow(100., (590., 600.), 500., 5000.),
        600. - 500. + room
    );
    // Into the top arrow.
    assert_eq!(
        MapState::follow(100., (105., 110.), 500., 5000.),
        105. - room
    );
    // Far away: centred.
    assert_eq!(
        MapState::follow(0., (3000., 3010.), 500., 5000.),
        3005. - 250.
    );
    // Within the ends, and nothing to scroll when the map fits.
    assert_eq!(MapState::follow(0., (4990., 5000.), 500., 5000.), 4500.);
    assert_eq!(MapState::follow(30., (10., 20.), 500., 400.), 0.);
}

#[test]
fn the_offset_stays_within_the_map() {
    let state = MapState::default();
    {
        let mut inner = state.0.borrow_mut();
        inner.height = 500.;
        inner.length = 2000.;
    }
    state.scroll_by(-50.);
    assert_eq!(state.0.borrow().offset, 0.);
    state.scroll_by(5000.);
    assert_eq!(state.0.borrow().offset, 1500.);
}

#[test]
fn segments_are_found_by_rank() {
    let segment = |first, last, lane| MapSegment {
        first,
        last,
        lane,
        colour: lane,
        third: 2,
        index: first,
        first_post: format!("p{first}").as_str().into(),
    };
    let model = MapModel {
        times: (0..30).map(|i| i * 1000).collect(),
        segments: vec![segment(0, 9, 0), segment(10, 19, 1), segment(20, 29, 0)],
        lanes: vec![
            Lane {
                topic: 0,
                colour: 0,
                messages: 20,
            },
            Lane {
                topic: 1,
                colour: 1,
                messages: 10,
            },
        ],
        ..MapModel::default()
    };
    assert_eq!(model.segment_at(15).map(|s| s.first), Some(10));
    assert_eq!(model.ranks_between(5_500, 12_000), Some((6, 12)));
    assert_eq!(model.ranks_between(-5, 0), Some((0, 0)));
    assert_eq!(month_name(1), "Jan");
    assert_eq!(month_name(12), "Dec");
}

mod build {
    use std::sync::Arc;

    use mm_model::{Channel, ChannelMember, PostList, User};
    use mm_store::{PageRequest, Store};
    use serde_json::{Value, json};

    use super::super::*;

    /// 2026-01-30 12:00 UTC.
    const NOON: i64 = 1_769_774_400_000;
    const DAY: i64 = 24 * 60 * 60_000;

    fn store(prev: &str) -> Store {
        let me: User = serde_json::from_value(json!({
            "id": "me", "username": "me",
            "timezone": {"useAutomaticTimezone": "true", "automaticTimezone": "UTC"},
        }))
        .unwrap();
        let mut store = Store::new(me);
        store.set_channels(
            vec![Channel {
                id: "c".into(),
                create_at: NOON - 400 * DAY,
                ..Channel::default()
            }],
            vec![ChannelMember {
                channel_id: "c".into(),
                user_id: "me".into(),
                ..ChannelMember::default()
            }],
        );
        // Ten posts a day apart, from January 30 into February.
        let posts: Vec<Value> = (0..10)
            .map(|n| {
                json!({"id": format!("p{n}"), "channel_id": "c", "user_id": "bob",
                       "create_at": NOON + n * DAY, "message": format!("post {n}")})
            })
            .collect();
        let order: Vec<Value> = posts.iter().rev().map(|p| p["id"].clone()).collect();
        let map: serde_json::Map<String, Value> = posts
            .into_iter()
            .map(|p| (p["id"].as_str().unwrap().to_owned(), p))
            .collect();
        let list: PostList = serde_json::from_value(
            json!({"order": order, "posts": map, "next_post_id": "", "prev_post_id": prev}),
        )
        .unwrap();
        store.add_posts(&"c".into(), &list, PageRequest::Newest);
        store
    }

    #[test]
    fn a_chat_without_analysis_has_one_lane_its_months_and_its_gaps() {
        let store = store("older");
        let model = MapModel::build(&store, &"c".into(), None, Some(NOON + 6 * DAY + 1));
        assert_eq!(model.len(), 10);
        assert_eq!(model.lanes.len(), 1);
        assert!(!model.ready());
        // January, then February from the third post.
        let months: Vec<(usize, u32)> = model.months.iter().map(|m| (m.rank, m.month)).collect();
        assert_eq!(months, [(0, 1), (2, 2)]);
        // History before the first post isn't loaded.
        assert_eq!(model.gaps.len(), 1);
        assert_eq!(model.gaps[0].kind, GapKind::Older);
        assert_eq!(model.gaps[0].rank, 0);
        assert_eq!(model.gaps[0].from, Some(NOON - 400 * DAY));
        assert_eq!(model.new_messages, Some(7));
        assert_eq!(model.month_label(NOON), "Jan 2026");
        // The whole history: no gap.
        assert!(
            MapModel::build(&store_from_start(), &"c".into(), None, None)
                .gaps
                .is_empty()
        );
    }

    fn store_from_start() -> Store {
        store("")
    }

    #[test]
    fn an_analysis_gives_lanes_by_size_and_segments() {
        let store = store("");
        let messages: Vec<mm_sense::Message> = (0..10)
            .map(|n| mm_sense::Message {
                id: format!("p{n}").into(),
                at: NOON + n * DAY,
                user: "bob".into(),
                text: format!("post {n}"),
                root: None,
            })
            .collect();
        let sense = mm_sense::analyse_words(
            &messages,
            &mm_sense::Corrections::default(),
            &mm_sense::Params::default(),
            i64::MAX,
        );
        let segments = sense.segments.len();
        let model = MapModel::build(&store, &"c".into(), Some(Arc::new(sense)), None);
        assert!(model.ready());
        assert_eq!(model.segments.len(), segments);
        assert_eq!(model.segments[0].first, 0);
        assert_eq!(model.segments.last().unwrap().last, 9);
        assert!(
            model
                .lanes
                .windows(2)
                .all(|l| l[0].messages >= l[1].messages)
        );
    }
}

#[test]
fn the_search_strip_takes_the_nearest_match() {
    // 100 messages in 600 px with a gap before message 50: 6 px a message after the gap's
    // block.
    let g = Geometry::new(600. + GAP_HEIGHT, 100, vec![50], 20.);
    assert_eq!(g.scale, 6.);
    let ticks: Vec<(usize, PostId)> = vec![(10, "a".into()), (50, "b".into()), (90, "c".into())];
    // Ticks sit at their messages' heights, past the gap.
    assert_eq!(g.y_start(50), 300. + GAP_HEIGHT);
    assert_eq!(nearest_match(&g, &ticks, 61.), Some("a".into()));
    assert_eq!(
        nearest_match(&g, &ticks, 300. + GAP_HEIGHT + 5.),
        Some("b".into())
    );
    // Far from every tick: still the nearest.
    assert_eq!(nearest_match(&g, &ticks, 590.), Some("c".into()));
    assert_eq!(nearest_match(&g, &[], 10.), None);
}
