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
