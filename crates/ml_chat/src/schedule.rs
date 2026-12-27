// SPDX-License-Identifier: AGPL-3.0-only
// MatterLite: new code, after the Mattermost webapp's schedule menu
// (`webapp/channels/src/components/advanced_text_editor/send_button/send_post_options/`) and
// its composer line (`scheduled_post_indicator/`).

//! Scheduling a message from the composer (ReportedIssues.md COMP-003): the times the send
//! button's menu offers, the recently used custom time, a teammate's time for them in a DM, and
//! the line above the composer about the messages waiting in its chat or thread.

use chrono::{Datelike, Duration, Months, NaiveDate, NaiveTime, Timelike, Weekday};
use mm_model::{ScheduledPost, User};
use mm_store::Zone;
use serde::Deserialize;

use crate::calendar::{WeekStart, week_start_of};
use crate::timeline::Clock;

/// The preference with the last custom time scheduled for (`scheduledPosts` in the webapp's
/// `constants.tsx`): `{"update_at": <when chosen>, "timestamp": <the time>}`.
pub const CATEGORY: &str = "scheduled_posts";
pub const RECENT_CUSTOM_TIME: &str = "recently_used_custom_time";
/// The recently used custom time is offered this long after it was chosen.
const RECENT_DAYS: i64 = 30;
/// The fixed times are at this hour.
const HOUR: u32 = 9;
/// The custom time dialog's times are this many minutes apart
/// (`SCHEDULED_POST_CUSTOM_TIME_INTERVAL`).
pub const STEP_MINUTES: u32 = 15;

/// The current time in ms.
pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |time| time.as_millis() as i64)
}

/// A time the menu offers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Offer {
    /// "Tomorrow at 9:00 AM".
    pub label: String,
    pub at: i64,
}

/// The menu's fixed times for now, as the webapp picks them by the day of the week
/// (`CoreMenuOptions`): tomorrow and Monday at nine, without the one that is the other (on
/// Sunday) or after a weekend (Friday and Saturday have Monday only), and "Next Monday" on a
/// Monday.
pub fn offers(now_ms: i64, clock: &Clock) -> Vec<Offer> {
    let today = clock.today(now_ms);
    let time = clock.time(tomorrow(now_ms, clock));
    let tomorrow = Offer {
        label: format!("Tomorrow at {time}"),
        at: tomorrow(now_ms, clock),
    };
    let monday = |name: &str| Offer {
        label: format!("{name} at {time}"),
        at: next_monday(now_ms, clock),
    };
    match today.weekday() {
        Weekday::Sun => vec![tomorrow],
        Weekday::Mon => vec![tomorrow, monday("Next Monday")],
        Weekday::Fri | Weekday::Sat => vec![monday("Monday")],
        _ => vec![tomorrow, monday("Monday")],
    }
}

/// Nine tomorrow morning, on my clock.
fn tomorrow(now_ms: i64, clock: &Clock) -> i64 {
    nine(clock.today(now_ms) + Duration::days(1), clock)
}

/// Nine in the morning of the Monday after today, on my clock.
fn next_monday(now_ms: i64, clock: &Clock) -> i64 {
    let today = clock.today(now_ms);
    let days = match (7 - today.weekday().num_days_from_monday()) % 7 {
        0 => 7,
        days => days,
    };
    nine(today + Duration::days(i64::from(days)), clock)
}

fn nine(date: NaiveDate, clock: &Clock) -> i64 {
    let time = NaiveTime::from_hms_opt(HOUR, 0, 0).unwrap_or_default();
    clock.zone.local_ms(date.and_time(time))
}

/// The recently used custom time to offer, from its preference
/// (`shouldShowRecentlyUsedCustomTime`): one still ahead, chosen in the last thirty days, that
/// isn't one of the fixed times.
pub fn recent_offer(preference: Option<&str>, now_ms: i64, clock: &Clock) -> Option<Offer> {
    #[derive(Deserialize)]
    struct Recent {
        update_at: i64,
        timestamp: i64,
    }
    let recent: Recent = serde_json::from_str(preference?).ok()?;
    let chosen_lately = recent.update_at <= now_ms
        && recent.update_at >= now_ms - Duration::days(RECENT_DAYS).num_milliseconds();
    let fixed = [tomorrow(now_ms, clock), next_monday(now_ms, clock)];
    (recent.timestamp > now_ms && chosen_lately && !fixed.contains(&recent.timestamp)).then(|| {
        Offer {
            label: when_label(clock, recent.timestamp, now_ms),
            at: recent.timestamp,
        }
    })
}

/// "Today at 3:15 PM", "Tomorrow at 9:00 AM", "Thursday at 9:00 AM" this week, else
/// "January 5 at 9:00 AM" (with the year in another one).
pub fn when_label(clock: &Clock, at_ms: i64, now_ms: i64) -> String {
    let (date, today) = (clock.zone.date(at_ms), clock.today(now_ms));
    let day = if date == today {
        "Today".to_owned()
    } else if date == today + Duration::days(1) {
        "Tomorrow".to_owned()
    } else if date.iso_week() == today.iso_week() {
        date.format("%A").to_string()
    } else if date.year() == today.year() {
        date.format("%B %-d").to_string()
    } else {
        date.format("%B %-d, %Y").to_string()
    };
    format!("{day} at {}", clock.time(at_ms))
}

/// The time `at_ms` on a DM teammate's clock, in my time format: "3:00 PM". A teammate
/// without a timezone counts as in UTC, as in the webapp.
pub fn teammate_time(at_ms: i64, teammate: &User, clock: &Clock) -> String {
    Clock {
        zone: teammate_zone(teammate),
        military: clock.military,
    }
    .time(at_ms)
}

/// The line above a composer about the scheduled messages waiting in its chat or thread
/// (`posts`: `Store::scheduled_in`), as the webapp's (`ScheduledPostIndicator`): none while only
/// weekly ones wait, which always have a next time.
pub fn indicator(
    posts: &[&ScheduledPost],
    in_thread: bool,
    clock: &Clock,
    now_ms: i64,
) -> Option<String> {
    if posts.iter().all(|post| post.is_recurring()) {
        return None;
    }
    Some(match posts {
        [post] => format!(
            "Message scheduled for {}.",
            when_label(clock, post.scheduled_at, now_ms)
        ),
        _ if in_thread => format!("{} scheduled messages in thread.", posts.len()),
        _ => format!("{} scheduled messages in channel.", posts.len()),
    })
}

/// The value of the recently used custom time's preference after scheduling for `at_ms` now.
pub fn recent_preference(now_ms: i64, at_ms: i64) -> String {
    format!(r#"{{"update_at":{now_ms},"timestamp":{at_ms}}}"#)
}

/// What the custom time dialog starts with, as the webapp's: tomorrow at nine.
pub fn default_custom_time(now_ms: i64, clock: &Clock) -> (NaiveDate, NaiveTime) {
    let time = NaiveTime::from_hms_opt(HOUR, 0, 0).unwrap_or_default();
    (clock.today(now_ms) + Duration::days(1), time)
}

/// The times of day the custom time dialog offers for `date`: every [`STEP_MINUTES`], and of
/// today only the ones still ahead.
pub fn times_of(date: NaiveDate, now_ms: i64, clock: &Clock) -> Vec<NaiveTime> {
    let now = clock.zone.local(now_ms);
    (0..24 * 60 / STEP_MINUTES)
        .filter_map(|step| {
            NaiveTime::from_hms_opt(step * STEP_MINUTES / 60, step * STEP_MINUTES % 60, 0)
        })
        .filter(|time| date.and_time(*time) > now)
        .collect()
}

/// A time of day in my time format: "9:15 AM" or "09:15".
pub fn time_label(time: NaiveTime, clock: &Clock) -> String {
    if clock.military {
        format!("{:02}:{:02}", time.hour(), time.minute())
    } else {
        let (pm, hour) = time.hour12();
        format!(
            "{hour}:{:02} {}",
            time.minute(),
            if pm { "PM" } else { "AM" }
        )
    }
}

/// The weeks a month's grid shows, from the week of its first day to the week of its last,
/// each from the week's first day; `month`: any day of it.
pub fn month_weeks(month: NaiveDate, start: WeekStart) -> Vec<[NaiveDate; 7]> {
    let first = month.with_day(1).unwrap_or(month);
    let last = first + Months::new(1) - Duration::days(1);
    let mut week = week_start_of(first, start);
    let mut weeks = Vec::new();
    while week <= last {
        weeks.push(std::array::from_fn(|day| week + Duration::days(day as i64)));
        week += Duration::days(7);
    }
    weeks
}

/// `date` moved by whole months, on the same day or the month's last; none past the calendar.
pub fn shift_month(date: NaiveDate, months: i32) -> Option<NaiveDate> {
    if months >= 0 {
        date.checked_add_months(Months::new(months.unsigned_abs()))
    } else {
        date.checked_sub_months(Months::new(months.unsigned_abs()))
    }
}

/// My timezone as the dialog names it under its title: "Europe/Berlin (UTC+01:00)" at
/// `at_ms`; `name`: the zone's IANA name ([`zone_name`]), "This computer's time" without one.
pub fn zone_label(name: Option<&str>, at_ms: i64, clock: &Clock) -> String {
    let offset = clock.zone.offset_seconds(at_ms);
    let (sign, minutes) = (if offset < 0 { '-' } else { '+' }, offset.abs() / 60);
    format!(
        "{} (UTC{sign}{:02}:{:02})",
        name.unwrap_or("This computer's time"),
        minutes / 60,
        minutes % 60
    )
}

/// The IANA name of my zone, for a weekly post (`repeat_timezone`): the account's, or
/// `computer` (this computer's) when the account follows it.
pub fn zone_name(zone: Zone, computer: Option<String>) -> Option<String> {
    match zone {
        Zone::Named(zone) => Some(zone.name().to_owned()),
        Zone::Local => computer,
    }
}

/// The dialog's line about a DM teammate: "Tomorrow at 3:00 PM for bob", the chosen time on
/// their clock (`DMUserTimezone`).
pub fn teammate_line(
    at_ms: i64,
    teammate: &User,
    name: &str,
    now_ms: i64,
    clock: &Clock,
) -> String {
    let theirs = Clock {
        zone: teammate_zone(teammate),
        military: clock.military,
    };
    format!("{} for {name}", when_label(&theirs, at_ms, now_ms))
}

/// A DM teammate's zone; one without a timezone counts as in UTC, as in the webapp.
fn teammate_zone(teammate: &User) -> Zone {
    match Zone::of(teammate) {
        Zone::Local => Zone::Named(chrono_tz::UTC),
        zone => zone,
    }
}

#[cfg(test)]
#[path = "schedule_tests.rs"]
mod tests;
