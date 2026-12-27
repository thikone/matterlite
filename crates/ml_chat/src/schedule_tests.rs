// SPDX-License-Identifier: AGPL-3.0-only

use chrono::NaiveDate;

use super::*;

fn clock(zone: &str) -> Clock {
    Clock {
        zone: Zone::Named(zone.parse().unwrap()),
        military: false,
    }
}

/// `hour` o'clock on a day of December 2026 in `clock`'s zone (the 27th is a Sunday).
fn at(clock: &Clock, day: u32, hour: u32) -> i64 {
    let date = NaiveDate::from_ymd_opt(2026, 12, day).unwrap();
    clock.zone.local_ms(date.and_hms_opt(hour, 0, 0).unwrap())
}

fn labels(offers: &[Offer]) -> Vec<&str> {
    offers.iter().map(|offer| offer.label.as_str()).collect()
}

#[test]
fn the_fixed_times_follow_the_day_of_the_week() {
    // ReportedIssues.md COMP-003: the webapp's `CoreMenuOptions`
    let clock = clock("Europe/Berlin");
    // Sunday: tomorrow is Monday
    let sunday = offers(at(&clock, 27, 15), &clock);
    assert_eq!(labels(&sunday), ["Tomorrow at 9:00 AM"]);
    assert_eq!(sunday[0].at, at(&clock, 28, 9));
    // Monday: the Monday after
    let monday = offers(at(&clock, 28, 15), &clock);
    assert_eq!(
        labels(&monday),
        ["Tomorrow at 9:00 AM", "Next Monday at 9:00 AM"]
    );
    assert_eq!(monday[0].at, at(&clock, 29, 9));
    // Tuesday to Thursday
    let wednesday = offers(at(&clock, 23, 15), &clock);
    assert_eq!(
        labels(&wednesday),
        ["Tomorrow at 9:00 AM", "Monday at 9:00 AM"]
    );
    assert_eq!(wednesday[1].at, at(&clock, 28, 9));
    // Friday and Saturday: Monday only
    for day in [25, 26] {
        let weekend = offers(at(&clock, day, 15), &clock);
        assert_eq!(labels(&weekend), ["Monday at 9:00 AM"]);
        assert_eq!(weekend[0].at, at(&clock, 28, 9));
    }
    // my clock decides the day and the time format
    let military = Clock {
        military: true,
        ..clock
    };
    assert_eq!(
        labels(&offers(at(&clock, 27, 15), &military)),
        ["Tomorrow at 09:00"]
    );
    let tokyo = self::clock("Asia/Tokyo");
    // Sunday 23:00 in Berlin is Monday morning in Tokyo
    assert_eq!(offers(at(&clock, 27, 23), &tokyo).len(), 2);
}

#[test]
fn the_recent_custom_time_is_offered_while_ahead_and_chosen_lately() {
    let clock = clock("UTC");
    let now = at(&clock, 23, 15);
    let preference = |update_at: i64, timestamp: i64| {
        format!(r#"{{"update_at":{update_at},"timestamp":{timestamp}}}"#)
    };
    let day = Duration::days(1).num_milliseconds();
    let offer = recent_offer(
        Some(&preference(now - day, at(&clock, 24, 16))),
        now,
        &clock,
    );
    assert_eq!(offer.unwrap().label, "Tomorrow at 4:00 PM");
    let friday = recent_offer(Some(&preference(now - day, at(&clock, 25, 8))), now, &clock);
    assert_eq!(friday.unwrap().label, "Friday at 8:00 AM");
    let next_week = recent_offer(Some(&preference(now - day, at(&clock, 30, 8))), now, &clock);
    assert_eq!(next_week.unwrap().label, "December 30 at 8:00 AM");
    // passed, chosen long ago, one of the fixed times, or unreadable
    for stale in [
        preference(now - day, now - 1),
        preference(now - 31 * day, at(&clock, 24, 16)),
        preference(now - day, at(&clock, 24, 9)),
        preference(now - day, at(&clock, 28, 9)),
        "{}".to_owned(),
    ] {
        assert_eq!(recent_offer(Some(&stale), now, &clock), None);
    }
    assert_eq!(recent_offer(None, now, &clock), None);
}

#[test]
fn a_teammates_time_is_on_their_clock() {
    let clock = clock("Europe/Berlin");
    let mut bob = User::default();
    bob.timezone
        .insert("useAutomaticTimezone".into(), "false".into());
    bob.timezone
        .insert("manualTimezone".into(), "America/New_York".into());
    assert_eq!(teammate_time(at(&clock, 28, 9), &bob, &clock), "3:00 AM");
    // no timezone: UTC
    assert_eq!(
        teammate_time(at(&clock, 28, 9), &User::default(), &clock),
        "8:00 AM"
    );
}

#[test]
fn the_composers_line_counts_the_waiting_messages() {
    let clock = clock("UTC");
    let now = at(&clock, 23, 15);
    let post = |at: i64, weekly: bool| ScheduledPost {
        scheduled_at: at,
        repeat_type: if weekly {
            ScheduledPost::WEEKLY.into()
        } else {
            String::new()
        },
        ..Default::default()
    };
    let (once, weekly) = (
        post(at(&clock, 23, 18), false),
        post(at(&clock, 24, 9), true),
    );
    assert_eq!(indicator(&[], false, &clock, now), None);
    assert_eq!(
        indicator(&[&once], false, &clock, now).unwrap(),
        "Message scheduled for Today at 6:00 PM."
    );
    assert_eq!(
        indicator(&[&once, &weekly], false, &clock, now).unwrap(),
        "2 scheduled messages in channel."
    );
    assert_eq!(
        indicator(&[&once, &once], true, &clock, now).unwrap(),
        "2 scheduled messages in thread."
    );
    // weekly ones alone don't keep the line
    assert_eq!(indicator(&[&weekly], false, &clock, now), None);
}

#[test]
fn the_custom_times_are_a_quarter_apart_and_ahead() {
    // ReportedIssues.md COMP-003 step 4b: the webapp's custom time dialog
    let clock = clock("Europe/Berlin");
    let now = at(&clock, 27, 15) + 20 * 60 * 1000;
    let day = |day: u32| NaiveDate::from_ymd_opt(2026, 12, day).unwrap();
    let time = |hour: u32, minute: u32| NaiveTime::from_hms_opt(hour, minute, 0).unwrap();
    assert_eq!(default_custom_time(now, &clock), (day(28), time(9, 0)));
    // another day: the whole day
    let tomorrow = times_of(day(28), now, &clock);
    assert_eq!(tomorrow.len(), 96);
    assert_eq!((tomorrow[0], tomorrow[95]), (time(0, 0), time(23, 45)));
    // today at 15:20: from 15:30
    let today = times_of(day(27), now, &clock);
    assert_eq!(today[0], time(15, 30));
    assert_eq!(today.len(), 34);
    assert!(times_of(day(26), now, &clock).is_empty());
    assert_eq!(time_label(time(9, 15), &clock), "9:15 AM");
    assert_eq!(time_label(time(0, 0), &clock), "12:00 AM");
    let military = Clock {
        military: true,
        ..clock
    };
    assert_eq!(time_label(time(15, 45), &military), "15:45");
    assert_eq!(recent_preference(5, 9), r#"{"update_at":5,"timestamp":9}"#);
    // the preference written here is read back
    let chosen = at(&clock, 29, 16);
    let offer = recent_offer(Some(&recent_preference(now, chosen)), now + 1, &clock);
    assert_eq!(offer.unwrap().at, chosen);
}

#[test]
fn a_months_grid_has_whole_weeks_from_the_week_start() {
    let day = |month: u32, day: u32| NaiveDate::from_ymd_opt(2026, month, day).unwrap();
    // December 2026 starts on a Tuesday and ends on a Thursday
    let monday = month_weeks(day(12, 15), WeekStart::Monday);
    assert_eq!(monday.len(), 5);
    assert_eq!(
        (monday[0][0], monday[4][6]),
        (day(11, 30), NaiveDate::from_ymd_opt(2027, 1, 3).unwrap())
    );
    let sunday = month_weeks(day(12, 1), WeekStart::Sunday);
    assert_eq!((sunday[0][0], sunday[0][2]), (day(11, 29), day(12, 1)));
    // February 2026 starts on a Sunday: four weeks from Sunday, five from Monday
    assert_eq!(month_weeks(day(2, 1), WeekStart::Sunday).len(), 4);
    assert_eq!(month_weeks(day(2, 1), WeekStart::Monday).len(), 5);
    // the same day a month on, or the month's last
    assert_eq!(shift_month(day(1, 31), 1), Some(day(2, 28)));
    assert_eq!(shift_month(day(3, 15), -1), Some(day(2, 15)));
}

#[test]
fn the_dialog_names_my_zone_and_a_teammates_time() {
    let clock = clock("Europe/Berlin");
    let now = at(&clock, 27, 15);
    assert_eq!(
        zone_label(Some("Europe/Berlin"), now, &clock),
        "Europe/Berlin (UTC+01:00)"
    );
    let newfoundland = self::clock("America/St_Johns");
    assert_eq!(
        zone_label(None, now, &newfoundland),
        "This computer's time (UTC-03:30)"
    );
    assert_eq!(
        zone_name(clock.zone, None).as_deref(),
        Some("Europe/Berlin")
    );
    assert_eq!(
        zone_name(Zone::Local, Some("Asia/Tokyo".into())).as_deref(),
        Some("Asia/Tokyo")
    );
    assert_eq!(zone_name(Zone::Local, None), None);
    let mut bob = User::default();
    bob.timezone
        .insert("useAutomaticTimezone".into(), "false".into());
    bob.timezone
        .insert("manualTimezone".into(), "Asia/Tokyo".into());
    // Monday 20:00 in Berlin is Tuesday 4:00 in Tokyo, the day after their tomorrow, in the
    // week after their Sunday
    assert_eq!(
        teammate_line(at(&clock, 28, 20), &bob, "bob", now, &clock),
        "December 29 at 4:00 AM for bob"
    );
    assert_eq!(
        teammate_line(at(&clock, 28, 9), &bob, "bob", now, &clock),
        "Tomorrow at 5:00 PM for bob"
    );
}
