// SPDX-License-Identifier: AGPL-3.0-only

use mm_sense::{Corrections, Level as SenseLevel, Message, Params, Rows, text};
use serde_json::json;

use super::*;

const MINUTE: i64 = 60_000;
const HOUR: i64 = 60 * MINUTE;
const DAY: i64 = 24 * HOUR;
/// 2026-09-01 12:00 UTC, a Tuesday.
const SEP_1: i64 = 1_788_264_000_000;

fn date(y: i32, m: u32, d: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, d).unwrap()
}

fn clock(zone: &str) -> Clock {
    let user: mm_model::User = serde_json::from_value(json!({
        "id": "me", "timezone": {"useAutomaticTimezone": "true", "automaticTimezone": zone},
    }))
    .unwrap();
    Clock {
        zone: mm_store::Zone::of(&user),
        military: true,
    }
}

fn post(id: &str, at: i64, user: &str, marks: Marks) -> CalPost {
    CalPost {
        id: id.into(),
        at,
        user: user.into(),
        marks,
    }
}

fn build(posts: &[CalPost], sense: Option<&ChatSense>, show: &Show) -> CalendarModel {
    let clock = clock("UTC");
    CalendarModel::build(&Source {
        posts,
        sense,
        clock: &clock,
        last_viewed_at: None,
        gaps: &[],
        created_at: None,
        today: date(2026, 10, 31),
        show,
    })
}

#[test]
fn weeks_start_on_the_chosen_day_and_keep_iso_numbers() {
    // Wed 2026-09-02.
    let wed = date(2026, 9, 2);
    assert_eq!(week_start_of(wed, WeekStart::Monday), date(2026, 8, 31));
    assert_eq!(week_start_of(wed, WeekStart::Sunday), date(2026, 8, 30));
    assert_eq!(week_start_of(wed, WeekStart::Saturday), date(2026, 8, 29));
    assert_eq!(
        week_start_of(date(2026, 8, 31), WeekStart::Monday),
        date(2026, 8, 31)
    );
    // A row's number is its Thursday's, whatever the week start.
    assert_eq!(week_number(date(2026, 8, 31)), 36);
    assert_eq!(week_number(date(2026, 8, 30)), 36);
    // A Saturday row from 29 August holds Thursday 3 September.
    assert_eq!(week_number(date(2026, 8, 29)), 36);
    assert_eq!(week_number(date(2026, 8, 22)), 35);
    // Year ends: 2020 has a week 53; 1 Jan 2021 (a Friday) is in it; 1 Jan 2022 in week 52.
    assert_eq!(
        week_number(week_start_of(date(2021, 1, 1), WeekStart::Monday)),
        53
    );
    assert_eq!(
        week_number(week_start_of(date(2022, 1, 1), WeekStart::Monday)),
        52
    );
    assert_eq!(
        week_number(week_start_of(date(2026, 12, 31), WeekStart::Monday)),
        53
    );
    assert_eq!(WeekStart::Sunday.column_day(0), Weekday::Sun);
    assert_eq!(WeekStart::Sunday.column_day(6), Weekday::Sat);
    assert_eq!(WeekStart::Saturday.column_day(1), Weekday::Sun);
    assert_eq!(
        month_last(Month {
            year: 2028,
            month: 2
        }),
        date(2028, 2, 29)
    );
    assert_eq!(
        month_last(Month {
            year: 2026,
            month: 12
        }),
        date(2026, 12, 31)
    );
    assert_eq!(Level::Week.zoom(true), Some(Level::Month));
    assert_eq!(Level::All.zoom(true), None);
    assert_eq!(Level::Week.zoom(false), None);
    assert_eq!(Level::parse("year"), Some(Level::Year));
}

#[test]
fn days_are_in_the_users_timezone() {
    // 23:30 UTC on 1 September is 1:30 on the 2nd in Vienna (summer time) and 19:30 on the
    // 1st in New York.
    let at = SEP_1 + 11 * HOUR + 30 * MINUTE;
    let posts = [post("a", at, "u", Marks::default())];
    for (zone, day) in [
        ("UTC", date(2026, 9, 1)),
        ("Europe/Vienna", date(2026, 9, 2)),
        ("America/New_York", date(2026, 9, 1)),
    ] {
        let clock = clock(zone);
        let model = CalendarModel::build(&Source {
            posts: &posts,
            sense: None,
            clock: &clock,
            last_viewed_at: None,
            gaps: &[],
            created_at: None,
            today: date(2026, 10, 31),
            show: &Show::All,
        });
        assert_eq!(model.count(day), 1, "{zone}");
        assert_eq!(model.start, day, "{zone}");
    }
    // The day summer time ends in Vienna (25 Oct 2026) is 25 hours long: 23:30 local is
    // 22:30 UTC.
    let clock = clock("Europe/Vienna");
    let late = 1_792_967_400_000; // 2026-10-25 22:30 UTC
    assert_eq!(clock.zone.date(late), date(2026, 10, 25));
    assert_eq!(clock.zone.date(late + HOUR), date(2026, 10, 26));
}

#[test]
fn heat_comes_from_the_chats_quantiles() {
    assert_eq!(quantiles(vec![]), [0; 4]);
    assert_eq!(quantiles(vec![7]), [7; 4]);
    assert_eq!(
        quantiles(vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11]),
        [3, 5, 7, 9]
    );
    let few = quantiles(vec![3, 1]);
    assert_eq!(few, [1, 1, 1, 1]);
    assert_eq!(heat(0, &few), 0);
    assert_eq!(heat(1, &few), 1);
    assert_eq!(heat(3, &few), 5);
    // Ties fall into the lower level.
    let ties = quantiles(vec![2, 2, 2, 2, 2, 9]);
    assert_eq!(heat(2, &ties), 1);
    assert_eq!(heat(9, &ties), 5);
}

#[test]
fn counts_markers_filters_and_unread() {
    let posts = [
        post("a", SEP_1, "me", Marks::MINE),
        post("b", SEP_1 + MINUTE, "bob", Marks::MENTION),
        post("c", SEP_1 + DAY, "bob", Marks::FILES),
        post("d", SEP_1 + DAY + MINUTE, "ann", Marks::PINNED),
        post("e", SEP_1 + 2 * DAY, "ann", Marks::default()),
        post("f", SEP_1 + 2 * DAY + 1, "me", Marks::MINE),
    ];
    let clock = clock("UTC");
    let source = |show| Source {
        posts: &posts,
        sense: None,
        clock: &clock,
        last_viewed_at: Some(SEP_1 + 2 * DAY - 1),
        gaps: &[],
        created_at: None,
        today: date(2026, 9, 5),
        show,
    };
    let all = CalendarModel::build(&source(&Show::All));
    let (d1, d2, d3) = (date(2026, 9, 1), date(2026, 9, 2), date(2026, 9, 3));
    assert_eq!((all.count(d1), all.count(d2), all.count(d3)), (2, 2, 2));
    assert!(all.marks(d1).contains(Marks::MENTION));
    assert!(all.marks(d2).contains(Marks::FILES) && all.marks(d2).contains(Marks::PINNED));
    // After the last view and not mine: unread.
    assert!(all.marks(d3).contains(Marks::UNREAD));
    assert!(!all.marks(d2).contains(Marks::UNREAD));
    assert_eq!(all.marks(d2).symbols(4), "📎📌");
    assert_eq!(all.marks(d2).symbols(1), "📎");
    assert_eq!(all.marks(d1).describe(), "mentions of you");
    assert_eq!(all.first_post(d2), Some(&"c".into()));
    assert_eq!((all.start, all.end), (d1, date(2026, 9, 5)));
    assert_eq!(
        all.month_count(Month {
            year: 2026,
            month: 9
        }),
        6
    );

    // A filter recounts, moves the first message and makes days inactive.
    let mine = CalendarModel::build(&source(&Show::Mine));
    assert_eq!((mine.count(d1), mine.count(d2), mine.count(d3)), (1, 0, 1));
    assert!(!mine.is_active(d2));
    assert_eq!(mine.first_post(d3), Some(&"f".into()));
    assert_eq!(mine.day(d2).map(|day| day.total), Some(2));
    let ann = Show::From("ann".into());
    let from = CalendarModel::build(&source(&ann));
    assert_eq!(from.first_post(d2), Some(&"d".into()));
    assert_eq!(
        from.first_day_of(Month {
            year: 2026,
            month: 9
        }),
        Some(d2)
    );
    // The heat is recomputed over the filtered counts.
    assert_eq!(mine.day_thresholds, [1; 4]);
    assert_eq!(mine.heat(d1), 1);
    let files = CalendarModel::build(&source(&Show::Files));
    assert_eq!(files.count(d2), 1);
    let pinned = CalendarModel::build(&source(&Show::Pinned));
    assert_eq!(pinned.first_post(d2), Some(&"d".into()));
    let mentions = CalendarModel::build(&source(&Show::Mentions));
    assert_eq!(mentions.first_post(d1), Some(&"b".into()));
}

#[test]
fn mentions_are_whole_words() {
    let keys = ["@alice".to_owned(), "deploy".to_owned()];
    assert!(mentions("hi @alice, look", &keys));
    assert!(mentions("@Alice", &keys));
    assert!(mentions("Deploy now.", &keys));
    assert!(!mentions("@alice.smith please", &keys));
    assert!(!mentions("@alice_b", &keys));
    assert!(!mentions("redeploy", &keys));
    assert!(!mentions("deployment", &keys));
    assert!(!mentions("nothing", &[]));
    let me: UserId = "me".into();
    let mut post: Post = serde_json::from_value(
        json!({"id": "p", "message": "@alice ping", "user_id": "bob", "is_pinned": true}),
    )
    .unwrap();
    let marks = marks_of(&post, &me, &keys);
    assert!(marks.contains(Marks::MENTION) && marks.contains(Marks::PINNED));
    assert!(!marks.contains(Marks::FILES));
    post.user_id = me.clone();
    let marks = marks_of(&post, &me, &keys);
    assert!(marks.contains(Marks::MINE) && !marks.contains(Marks::MENTION));
}

#[test]
fn gaps_mark_days_not_loaded() {
    let posts = [
        post("a", SEP_1 + 9 * DAY, "u", Marks::default()),
        post("b", SEP_1 + 20 * DAY, "u", Marks::default()),
        post("c", SEP_1 + 25 * DAY, "u", Marks::default()),
    ];
    let clock = clock("UTC");
    let created = SEP_1 - 3 * DAY;
    let build = |gaps: &[(i64, i64)]| {
        CalendarModel::build(&Source {
            posts: &posts,
            sense: None,
            clock: &clock,
            last_viewed_at: None,
            gaps,
            created_at: Some(created),
            today: date(2026, 9, 30),
            show: &Show::All,
        })
    };
    // Older history up to the first message, a gap between two, and the newest not loaded.
    let model = build(&[
        (created, SEP_1 + 9 * DAY),
        (SEP_1 + 12 * DAY, SEP_1 + 20 * DAY),
        (SEP_1 + 25 * DAY, SEP_1 + 29 * DAY),
    ]);
    // The Calendar starts at the channel's creation.
    assert_eq!(model.start, date(2026, 8, 29));
    assert_eq!(model.gap(date(2026, 8, 29)), Some(Gap::Full));
    assert_eq!(model.gap(date(2026, 9, 5)), Some(Gap::Full));
    // The first message's day: its end is loaded, not its start (ReportedIssues.md CAL-001).
    assert_eq!(
        model.gap(date(2026, 9, 10)),
        Some(Gap::Part(Missing::Start))
    );
    assert_eq!(model.gap(date(2026, 9, 11)), None);
    assert_eq!(model.gap(date(2026, 9, 15)), Some(Gap::Full));
    assert_eq!(
        model.gap(date(2026, 9, 21)),
        Some(Gap::Part(Missing::Start))
    );
    assert_eq!(model.gap(date(2026, 9, 22)), None);
    // The last loaded message's day: its end isn't loaded.
    assert_eq!(model.gap(date(2026, 9, 26)), Some(Gap::Part(Missing::End)));
    assert_eq!(model.gap(date(2026, 9, 30)), Some(Gap::Full));
    assert!(!model.is_active(date(2026, 9, 15)));
    // Months: none of August's days is loaded; September's last day isn't.
    let august = Month::of(date(2026, 8, 1));
    let september = Month::of(date(2026, 9, 1));
    assert_eq!(model.month_gap(august), Some(Gap::Full));
    assert_eq!(model.month_gap(september), Some(Gap::Part(Missing::End)));
    // With the newest messages loaded, September's start isn't.
    let model = build(&[(created, SEP_1 + 9 * DAY)]);
    assert_eq!(model.month_gap(september), Some(Gap::Part(Missing::Start)));
    // With all of it loaded, nothing is marked.
    let model = build(&[]);
    assert_eq!(model.month_gap(september), None);
    assert_eq!(model.gap(date(2026, 9, 10)), None);
}

/// Four conversations of 10 messages a minute apart, 20 days apart: pump, pizza, pump,
/// garden; a message outside the analysis on the last day.
fn analysed() -> (Vec<CalPost>, ChatSense) {
    let subjects = [
        "the pump valve leaks into the tank again",
        "pizza place menu tonight with extra cheese",
        "garden hedge trimming before winter frost",
    ];
    let mut messages = Vec::new();
    let mut rows = Vec::new();
    for (c, topic) in [0, 1, 0, 2].into_iter().enumerate() {
        for k in 0..10 {
            messages.push(Message {
                id: format!("p{}", messages.len()).into(),
                at: SEP_1 + c as i64 * 20 * DAY + k * MINUTE,
                user: "Ann Lee".into(),
                text: subjects[topic].into(),
                root: None,
            });
            let mut row = vec![(k as f32 * 0.37).sin() * 0.1; 3];
            row[topic] = 1.0;
            rows.push(row);
        }
    }
    let terms: Vec<Vec<String>> = messages.iter().map(|m| text::terms(&m.text)).collect();
    let sense = mm_sense::analyse(
        &messages,
        &terms,
        &Rows::from_rows(&rows),
        SenseLevel::Embedding,
        &Corrections::default(),
        &Params::default(),
        i64::MAX,
    );
    let mut posts: Vec<CalPost> = messages
        .iter()
        .map(|m| post(m.id.as_str(), m.at, "ann", Marks::default()))
        .collect();
    posts.push(post(
        "late",
        SEP_1 + 60 * DAY + HOUR,
        "ann",
        Marks::default(),
    ));
    (posts, sense)
}

#[test]
fn entries_are_segments_or_the_day() {
    let (posts, sense) = analysed();
    assert_eq!(sense.segments.len(), 4);
    let model = build(&posts, Some(&sense), &Show::All);
    let k0 = sense.segment_of(&"p0".into()).unwrap();
    assert_eq!(
        model.day(date(2026, 9, 1)).unwrap().entries,
        [(Some(k0), 10)]
    );
    // The last day mixes a segment and a message outside the analysis.
    let last = sense.segment_of(&"p30".into()).unwrap();
    assert_eq!(
        model.day(date(2026, 10, 31)).unwrap().entries,
        [(Some(last), 10), (None, 1)]
    );
    assert_eq!(model.largest(date(2026, 10, 31), false), Some(last));
    assert_eq!(model.largest(date(2026, 10, 31), true), None);
    assert_eq!(model.segment_counts[k0], 10);
    // Without an analysis, each day is its own entry.
    let days = build(&posts, None, &Show::All);
    assert_eq!(days.day(date(2026, 9, 21)).unwrap().entries, [(None, 10)]);
}

/// A model with three segments: 0 from Monday to Wednesday, 1 and 2 on Tuesday; 3 from
/// Thursday into the next week; a day entry on Tuesday.
fn week_model() -> (CalendarModel, NaiveDate) {
    let row = date(2026, 8, 31); // Monday
    let day = |n: u64| row + Days::new(n);
    let mut days: HashMap<NaiveDate, DayInfo> = HashMap::new();
    let mut add = |d: NaiveDate, entries: Vec<(Option<usize>, usize)>| {
        let count = entries.iter().map(|(_, n)| n).sum();
        days.insert(
            d,
            DayInfo {
                total: count,
                count,
                marks: Marks::default(),
                first: None,
                entries,
            },
        );
    };
    add(day(0), vec![(Some(0), 5)]);
    add(
        day(1),
        vec![(Some(0), 2), (Some(1), 3), (Some(2), 1), (None, 4)],
    );
    add(day(2), vec![(Some(0), 1)]);
    // A late reply to segment 1 on Thursday: it counts, but draws no line there.
    add(day(3), vec![(Some(3), 2), (Some(1), 1)]);
    add(day(7), vec![(Some(3), 2)]);
    let model = CalendarModel {
        start: row,
        end: day(13),
        days,
        segment_days: vec![
            (day(0), day(2)),
            (day(1), day(1)),
            (day(1), day(1)),
            (day(3), day(7)),
        ],
        segment_counts: vec![8, 3, 1, 4],
        ..CalendarModel::default()
    };
    (model, row)
}

#[test]
fn week_rows_put_bars_first_and_count_the_rest() {
    let (model, row) = week_model();
    let week = model.week_lines(row, 3);
    let find = |entry: Option<usize>| week.lines.iter().find(|line| line.entry == entry);
    // Segment 0 runs Monday to Wednesday: a bar in the first line.
    let bar = find(Some(0)).unwrap();
    assert_eq!((bar.from, bar.to, bar.line), (0, 2, 0));
    // Segment 3 runs past the row's end: a bar from Thursday to Sunday.
    let bar = find(Some(3)).unwrap();
    assert_eq!((bar.from, bar.to, bar.line), (3, 6, 0));
    // Tuesday's others fill lines 1 and 2; the day entry doesn't fit.
    assert_eq!(find(Some(1)).map(|line| line.line), Some(1));
    assert_eq!(find(Some(2)).map(|line| line.line), Some(2));
    assert_eq!(find(None), None);
    assert_eq!(week.more, [0, 1, 0, 0, 0, 0, 0]);
    // With two lines, segment 2 doesn't fit either.
    assert_eq!(model.week_lines(row, 2).more[1], 2);
    // Next week: segment 3's last day, a single line.
    let next = model.week_lines(row + Days::new(7), 3);
    assert_eq!(next.lines.len(), 1);
    assert_eq!((next.lines[0].from, next.lines[0].to), (0, 0));
    // The largest of the day, and of the multi-day ones.
    assert_eq!(model.largest(row + Days::new(1), false), Some(1));
    assert_eq!(model.largest(row + Days::new(1), true), Some(0));
    assert!(!model.weekend_messages(row, row + Days::new(13)));
    // The late reply on Thursday: no line, not the day's largest.
    assert!(
        !week
            .lines
            .iter()
            .any(|line| line.entry == Some(1) && line.from == 3)
    );
    assert_eq!(model.largest(row + Days::new(3), false), Some(3));
    assert!(model.within(1, row + Days::new(1)) && !model.within(1, row + Days::new(3)));
}

#[test]
fn date_queries() {
    let today = date(2026, 11, 18);
    let day = |y, m, d| Some(DateSpan::day(date(y, m, d)));
    let span = |a: NaiveDate, b: NaiveDate| Some(DateSpan { from: a, to: b });
    assert_eq!(
        parse_date("2026", today),
        span(date(2026, 1, 1), date(2026, 12, 31))
    );
    assert_eq!(
        parse_date("Nov", today),
        span(date(2026, 11, 1), date(2026, 11, 30))
    );
    assert_eq!(parse_date("november", today), parse_date("Nov", today));
    // Without a year, the latest one up to today.
    assert_eq!(
        parse_date("Dec", today),
        span(date(2025, 12, 1), date(2025, 12, 31))
    );
    assert_eq!(
        parse_date("Nov 2025", today),
        span(date(2025, 11, 1), date(2025, 11, 30))
    );
    assert_eq!(
        parse_date("2026-02", today),
        span(date(2026, 2, 1), date(2026, 2, 28))
    );
    assert_eq!(parse_date("9 Nov", today), day(2026, 11, 9));
    assert_eq!(parse_date("Nov 9", today), day(2026, 11, 9));
    assert_eq!(parse_date("20 Nov", today), day(2025, 11, 20));
    assert_eq!(parse_date("9 Nov 2026", today), day(2026, 11, 9));
    assert_eq!(parse_date("Nov 9, 2024", today), day(2024, 11, 9));
    assert_eq!(parse_date("2026-11-09", today), day(2026, 11, 9));
    assert_eq!(parse_date("Tue 24 Nov 2026", today), day(2026, 11, 24));
    assert_eq!(parse_date("29 Feb", today), day(2024, 2, 29));
    assert_eq!(
        parse_date("W47", today),
        span(date(2026, 11, 16), date(2026, 11, 22))
    );
    assert_eq!(
        parse_date("w50", today),
        span(date(2025, 12, 8), date(2025, 12, 14))
    );
    assert_eq!(
        parse_date("W47 2025", today),
        span(date(2025, 11, 17), date(2025, 11, 23))
    );
    assert_eq!(
        parse_date("2026-W01", today),
        span(date(2025, 12, 29), date(2026, 1, 4))
    );
    assert_eq!(parse_date("today", today), day(2026, 11, 18));
    assert_eq!(parse_date(" Yesterday ", today), day(2026, 11, 17));
    // Not dates.
    for query in [
        "",
        "deploy",
        "ma",
        "32 Nov",
        "2026-13",
        "2026-02-30",
        "W54",
        "Nov 2026 9 x",
        "1969",
        "9 deploy",
        "12345",
    ] {
        assert_eq!(parse_date(query, today), None, "{query:?}");
    }
    // Out of the chat's range.
    let model = CalendarModel {
        start: date(2022, 2, 3),
        end: today,
        ..CalendarModel::default()
    };
    assert_eq!(
        out_of_range(&parse_date("2021", today).unwrap(), &model).as_deref(),
        Some("The chat started on 3 Feb 2022")
    );
    assert_eq!(
        out_of_range(&parse_date("2022", today).unwrap(), &model),
        None
    );
}

#[test]
fn a_big_chat_builds_quickly() {
    let posts: Vec<CalPost> = (0..25_000)
        .map(|n| {
            post(
                &format!("p{n}"),
                SEP_1 + n * 17 * MINUTE,
                "u",
                Marks::default(),
            )
        })
        .collect();
    let started = std::time::Instant::now();
    let model = build(&posts, None, &Show::All);
    let elapsed = started.elapsed();
    assert!(model.days.len() > 290);
    // Generous for debug builds and slow machines; the design's target is 10 ms in release.
    assert!(elapsed.as_millis() < 500, "{elapsed:?}");
}
