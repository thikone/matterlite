// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

fn date(y: i32, m: u32, d: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, d).unwrap()
}

fn model(start: NaiveDate, end: NaiveDate) -> CalendarModel {
    CalendarModel {
        start,
        end,
        ..CalendarModel::default()
    }
}

#[test]
fn weekend_columns_narrow_unless_wide() {
    let narrow = columns(40., 300., WeekStart::Monday, false);
    assert!(narrow.w[5] < narrow.w[0] / 3. + 0.01);
    assert_eq!(narrow.w[5], narrow.w[6]);
    let total = narrow.x[6] + narrow.w[6] - 40.;
    assert!((total - 300.).abs() < 0.01, "{total}");
    let wide = columns(40., 300., WeekStart::Monday, true);
    assert_eq!(wide.w[5], wide.w[0]);
    // Sunday first: the narrow columns are at both ends.
    let sunday = columns(0., 300., WeekStart::Sunday, false);
    assert!(sunday.w[0] < sunday.w[1] && sunday.w[6] < sunday.w[1]);
    // Saturday first: at the start.
    let saturday = columns(0., 300., WeekStart::Saturday, false);
    assert!(saturday.w[0] < saturday.w[2] && saturday.w[1] < saturday.w[2]);
}

#[test]
fn rows_are_placed_from_the_date_range() {
    let model = model(date(2025, 1, 15), date(2026, 11, 18));
    let week = Geometry::new(Level::Week, &model, WeekStart::Monday, 320.);
    let Geometry::Week {
        first_row,
        rows,
        ref bands,
        ..
    } = week
    else {
        panic!()
    };
    assert_eq!(first_row, date(2025, 1, 13));
    assert_eq!(rows, 97);
    // A heading for the first row's month and each month starting after it: 23.
    assert_eq!(bands.iter().flatten().count(), 23);
    assert_eq!(bands[2], Some(Month::of(date(2025, 2, 1))));
    let head = WEEK_HEAD + WEEK_MONTH_HEAD;
    assert_eq!(
        week.content(),
        WEEK_HEAD + 23. * WEEK_MONTH_HEAD + 97. * WEEK_ROW
    );
    assert_eq!(
        week.row_of(date(2025, 1, 13), WeekStart::Monday),
        (head, WEEK_ROW)
    );
    assert_eq!(
        week.row_of(date(2025, 1, 22), WeekStart::Monday).0,
        head + WEEK_ROW
    );
    assert_eq!(
        week.row_of(date(2025, 1, 29), WeekStart::Monday).0,
        head + 2. * WEEK_ROW + WEEK_MONTH_HEAD
    );
    // Before the start or after the end: the first or last row.
    assert_eq!(week.row_of(date(2020, 1, 1), WeekStart::Monday).0, head);
    assert_eq!(
        week.row_of(date(2030, 1, 1), WeekStart::Monday).0,
        WEEK_HEAD + 23. * WEEK_MONTH_HEAD + 96. * WEEK_ROW
    );

    let month = Geometry::new(Level::Month, &model, WeekStart::Monday, 320.);
    let Geometry::Month { months } = &month else {
        panic!()
    };
    assert_eq!(months.len(), 23);
    // The chat starts on 15 January 2025: January's rows from that week (13, 20, 27 Jan).
    assert_eq!(
        (months[0].first_row, months[0].rows),
        (date(2025, 1, 13), 3)
    );
    // March 2025 (Saturday the 1st) has 6 rows.
    assert_eq!(
        (months[2].first_row, months[2].rows),
        (date(2025, 2, 24), 6)
    );
    // November 2026 (Sunday the 1st) stops at the end's week: rows from 26 Oct to 16 Nov.
    assert_eq!(
        (months[22].first_row, months[22].rows),
        (date(2026, 10, 26), 4)
    );
    assert_eq!(months[1].top, month_height(3));
    // 3 March 2025 is in March's second row.
    let (top, height) = month.row_of(date(2025, 3, 3), WeekStart::Monday);
    assert_eq!(top, months[2].top + MONTH_HEAD + WEEKDAY_HEAD + CELL + 2.);
    assert_eq!(height, CELL);

    let year = Geometry::new(Level::Year, &model, WeekStart::Monday, 320.);
    let Geometry::Year {
        years,
        block,
        mini_h,
        ..
    } = year
    else {
        panic!()
    };
    assert_eq!(years, 2);
    assert_eq!(year.content(), 2. * block);
    assert_eq!(
        year.row_of(date(2026, 5, 2), WeekStart::Monday).0,
        block + YEAR_HEAD + mini_h + MINI_GAP_Y
    );

    let all = Geometry::new(Level::All, &model, WeekStart::Monday, 320.);
    assert_eq!(
        all.row_of(date(2026, 5, 2), WeekStart::Monday).0,
        4. + ALL_ROW + 2.
    );
}

#[test]
fn heat_ramps_from_the_background_to_the_accent() {
    let colors = CalendarColors {
        dark: false,
        text: ColorU::black(),
        muted: ColorU::black(),
        background: ColorU::new(255, 255, 255, 255),
        accent: ColorU::new(0, 0, 255, 255),
        line: ColorU::black(),
        hit: ColorU::black(),
    };
    assert_eq!(colors.heat(0), None);
    assert_eq!(colors.heat(6), None);
    let reds: Vec<u8> = (1..=5).map(|level| colors.heat(level).unwrap().r).collect();
    assert!(reds.windows(2).all(|pair| pair[0] > pair[1]), "{reds:?}");
    assert_eq!(colors.heat(5).unwrap().b, 255);
}

#[test]
fn the_week_level_keeps_the_month_heading_until_the_next_one_pushes_it() {
    let model = model(date(2025, 1, 15), date(2026, 11, 18));
    let week = Geometry::new(Level::Week, &model, WeekStart::Monday, 320.);
    let sticky = |offset: f32| week_sticky(&week, offset);
    let january = Month::of(date(2025, 1, 15));
    let february = Month::of(date(2025, 2, 1));
    // January's heading in the rows, then kept.
    assert_eq!(sticky(0.), None);
    assert_eq!(sticky(30.), Some((january, WEEK_HEAD)));
    // February's heading (above the third row, 27 Jan to 2 Feb) arrives and pushes it up.
    let feb = WEEK_MONTH_HEAD + 2. * WEEK_ROW + WEEK_MONTH_HEAD;
    let at = |screen: f32| feb - WEEK_MONTH_HEAD - (screen - WEEK_HEAD);
    assert_eq!(
        sticky(at(WEEK_HEAD + 10.)),
        Some((january, WEEK_HEAD - 12.))
    );
    // Pushed away just as February's reaches the place, then February's is kept.
    assert_eq!(sticky(at(WEEK_HEAD)), None);
    assert_eq!(sticky(at(WEEK_HEAD - 5.)), Some((february, WEEK_HEAD)));
}

#[test]
fn the_year_level_keeps_the_year_at_the_top() {
    let model = model(date(2025, 1, 15), date(2026, 11, 18));
    let year = Geometry::new(Level::Year, &model, WeekStart::Monday, 320.);
    let Geometry::Year { block, .. } = year else {
        panic!()
    };
    // Its own heading in view; then scrolled away; then the year about to end.
    assert_eq!(year_kept(&year, 0.), None);
    assert_eq!(year_kept(&year, 40.), Some(2025));
    assert_eq!(year_kept(&year, block - 10.), None);
    assert_eq!(year_kept(&year, block + 40.), Some(2026));
}
