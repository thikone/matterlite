// SPDX-License-Identifier: AGPL-3.0-only

//! The History pane's Calendar (MatterLite-Calendar.md), independent of the view: a chat's
//! days with their message counts, markers, heat and entries (Sense segments, or the day
//! itself for messages outside the analysis), the "not loaded" days, the filters, the week
//! rows' lines and bars, the date maths (week starts, ISO week numbers) and the date queries
//! of §9.3.

use std::collections::{BTreeMap, HashMap};

use chrono::{Datelike as _, Days, NaiveDate, Weekday};
use mm_model::{Post, PostId, UserId};
use mm_sense::ChatSense;
use serde::{Deserialize, Serialize};

use crate::outline::Month;
use crate::timeline::Clock;

/// The first day of the Calendar's weeks (`history.week_start`).
#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    Eq,
    PartialEq,
    Deserialize,
    Serialize,
    schemars::JsonSchema,
    settings_value::SettingsValue,
)]
#[serde(rename_all = "snake_case")]
#[schemars(description = "The first day of the week.", rename_all = "snake_case")]
pub enum WeekStart {
    #[default]
    Monday,
    Sunday,
    Saturday,
}

impl WeekStart {
    pub fn weekday(self) -> Weekday {
        match self {
            WeekStart::Monday => Weekday::Mon,
            WeekStart::Sunday => Weekday::Sun,
            WeekStart::Saturday => Weekday::Sat,
        }
    }

    /// The weekday of column `column` (0–6).
    pub fn column_day(self, column: usize) -> Weekday {
        let mut day = self.weekday();
        for _ in 0..column {
            day = day.succ();
        }
        day
    }
}

/// How wide the Saturday and Sunday columns are (`history.calendar_weekends`).
#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    Eq,
    PartialEq,
    Deserialize,
    Serialize,
    schemars::JsonSchema,
    settings_value::SettingsValue,
)]
#[serde(rename_all = "snake_case")]
#[schemars(
    description = "Weekend columns: narrow unless visible rows have weekend messages, always wide, or always narrow.",
    rename_all = "snake_case"
)]
pub enum Weekends {
    #[default]
    Auto,
    Wide,
    Narrow,
}

pub fn is_weekend(day: Weekday) -> bool {
    matches!(day, Weekday::Sat | Weekday::Sun)
}

/// The Calendar's zoom (§5).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Level {
    #[default]
    Week,
    Month,
    Year,
    All,
}

impl Level {
    pub const ALL: [Level; 4] = [Level::Week, Level::Month, Level::Year, Level::All];

    /// One step out (`out`) or in, if there is one.
    pub fn zoom(self, out: bool) -> Option<Level> {
        let index = Self::ALL.iter().position(|&level| level == self)?;
        let next = if out {
            index + 1
        } else {
            index.checked_sub(1)?
        };
        Self::ALL.get(next).copied()
    }

    pub fn name(self) -> &'static str {
        match self {
            Level::Week => "Week",
            Level::Month => "Month",
            Level::Year => "Year",
            Level::All => "All",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Level::Week => "week",
            Level::Month => "month",
            Level::Year => "year",
            Level::All => "all",
        }
    }

    pub fn parse(key: &str) -> Option<Level> {
        Self::ALL.into_iter().find(|level| level.key() == key)
    }
}

/// The first day of the week holding `date`.
pub fn week_start_of(date: NaiveDate, start: WeekStart) -> NaiveDate {
    let back =
        (7 + date.weekday().num_days_from_monday() - start.weekday().num_days_from_monday()) % 7;
    date - Days::new(u64::from(back))
}

/// The ISO week number of the week row starting on `row`: its Thursday's (so a row keeps one
/// number whatever the week start).
pub fn week_number(row: NaiveDate) -> u32 {
    let thursday = (0..7)
        .map(|n| row + Days::new(n))
        .find(|day| day.weekday() == Weekday::Thu)
        .unwrap_or(row);
    thursday.iso_week().week()
}

pub fn month_first(month: Month) -> NaiveDate {
    NaiveDate::from_ymd_opt(month.year, month.month, 1).unwrap_or_default()
}

pub fn month_last(month: Month) -> NaiveDate {
    let next = if month.month == 12 {
        NaiveDate::from_ymd_opt(month.year + 1, 1, 1)
    } else {
        NaiveDate::from_ymd_opt(month.year, month.month + 1, 1)
    };
    next.and_then(|day| day.pred_opt()).unwrap_or_default()
}

pub fn next_month(month: Month) -> Month {
    if month.month == 12 {
        Month {
            year: month.year + 1,
            month: 1,
        }
    } else {
        Month {
            year: month.year,
            month: month.month + 1,
        }
    }
}

/// What a message is marked with in the Calendar (§7.3), and what the filters pick (§8.4).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Marks(u8);

impl Marks {
    pub const MINE: Marks = Marks(1);
    pub const MENTION: Marks = Marks(2);
    pub const FILES: Marks = Marks(4);
    pub const PINNED: Marks = Marks(8);
    pub const UNREAD: Marks = Marks(16);

    pub fn contains(self, other: Marks) -> bool {
        self.0 & other.0 == other.0 && other.0 != 0
    }

    pub fn insert(&mut self, other: Marks) {
        self.0 |= other.0;
    }

    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// The markers shown, at most `max`, in the order of §7.3: "@", "📎", "📌", "●".
    pub fn symbols(self, max: usize) -> String {
        [
            (Marks::MENTION, "@"),
            (Marks::FILES, "📎"),
            (Marks::PINNED, "📌"),
            (Marks::UNREAD, "●"),
        ]
        .into_iter()
        .filter(|(mark, _)| self.contains(*mark))
        .take(max)
        .map(|(_, symbol)| symbol)
        .collect()
    }

    /// "2 mentions of you, files": what a tooltip spells out.
    pub fn describe(self) -> String {
        [
            (Marks::MENTION, "mentions of you"),
            (Marks::FILES, "files"),
            (Marks::PINNED, "pinned"),
            (Marks::UNREAD, "unread"),
        ]
        .into_iter()
        .filter(|(mark, _)| self.contains(*mark))
        .map(|(_, text)| text)
        .collect::<Vec<_>>()
        .join(", ")
    }
}

/// Whether `text` mentions one of `keys` (lowercase): the key as a whole word.
pub fn mentions(text: &str, keys: &[String]) -> bool {
    if keys.is_empty() {
        return false;
    }
    let lower = text.to_lowercase();
    let word = |c: char| c.is_alphanumeric() || c == '_';
    keys.iter().filter(|key| !key.is_empty()).any(|key| {
        lower.match_indices(key.as_str()).any(|(at, _)| {
            let before = lower[..at].chars().next_back();
            let mut after = lower[at + key.len()..].chars();
            let next = after.next();
            let continues = match next {
                Some(c) if word(c) => true,
                // "@alice.smith", "@alice-b": a longer name.
                Some('.' | '-') => after.next().is_some_and(word),
                _ => false,
            };
            !before.is_some_and(word) && !continues
        })
    })
}

/// A message's marks that don't change with the time of the last view: mine, mentions,
/// files, pinned (`keys`: my mention keys, lowercase).
pub fn marks_of(post: &Post, me: &UserId, keys: &[String]) -> Marks {
    let mut marks = Marks::default();
    if &post.user_id == me {
        marks.insert(Marks::MINE);
    } else if mentions(&post.message, keys) {
        marks.insert(Marks::MENTION);
    }
    let files = !post.file_ids.is_empty()
        || post
            .metadata
            .as_ref()
            .is_some_and(|metadata| !metadata.files.is_empty());
    if files {
        marks.insert(Marks::FILES);
    }
    if post.is_pinned {
        marks.insert(Marks::PINNED);
    }
    marks
}

/// The Calendar's filter, "Show:" (§8.4).
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub enum Show {
    #[default]
    All,
    Mine,
    Mentions,
    Files,
    Pinned,
    From(UserId),
}

impl Show {
    pub fn passes(&self, post: &CalPost) -> bool {
        match self {
            Show::All => true,
            Show::Mine => post.marks.contains(Marks::MINE),
            Show::Mentions => post.marks.contains(Marks::MENTION),
            Show::Files => post.marks.contains(Marks::FILES),
            Show::Pinned => post.marks.contains(Marks::PINNED),
            Show::From(user) => &post.user == user,
        }
    }

    pub fn name(&self) -> &'static str {
        match self {
            Show::All => "All messages",
            Show::Mine => "Mine",
            Show::Mentions => "Mentions",
            Show::Files => "With files",
            Show::Pinned => "Pinned",
            Show::From(_) => "From",
        }
    }
}

/// A message as the Calendar needs it.
#[derive(Clone, Debug, PartialEq)]
pub struct CalPost {
    pub id: PostId,
    pub at: i64,
    pub user: UserId,
    /// Without [`Marks::UNREAD`], which the build adds.
    pub marks: Marks,
}

/// What a day holds (after the filter, but `total` counts every loaded message).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DayInfo {
    pub total: usize,
    pub count: usize,
    pub marks: Marks,
    /// Its first message (after the filter).
    pub first: Option<PostId>,
    /// Its entries in order: a segment (`Some`) or the day itself for its messages outside
    /// the analysis (`None`), with their messages that day (after the filter).
    pub entries: Vec<(Option<usize>, usize)>,
}

/// How much of a day or month lies in history that isn't loaded (§10).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gap {
    /// No messages here: all of it.
    Full,
    /// A gap starts or ends inside it ("12+"): the part that isn't loaded.
    Part(Missing),
}

/// Which part of a partly loaded day or month isn't loaded (ReportedIssues.md CAL-001): its
/// cell marks that half, the top (top left) one for the start, the bottom (bottom right) one
/// for the end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Missing {
    /// The end is loaded: the history before it isn't.
    Start,
    /// The end isn't loaded.
    End,
}

/// What the Calendar is built from.
pub struct Source<'a> {
    /// The chat's loaded messages, oldest first.
    pub posts: &'a [CalPost],
    pub sense: Option<&'a ChatSense>,
    pub clock: &'a Clock,
    /// Messages after this (not mine) are unread.
    pub last_viewed_at: Option<i64>,
    /// History that isn't loaded: spans of time (ms), oldest first.
    pub gaps: &'a [(i64, i64)],
    /// The channel's creation.
    pub created_at: Option<i64>,
    pub today: NaiveDate,
    pub show: &'a Show,
}

/// A chat's Calendar (§12).
#[derive(Clone, Debug, Default)]
pub struct CalendarModel {
    /// The first and last day: the channel's creation (or the oldest message) and today.
    pub start: NaiveDate,
    pub end: NaiveDate,
    pub days: HashMap<NaiveDate, DayInfo>,
    /// Messages per month (after the filter).
    pub months: BTreeMap<Month, usize>,
    /// Days not loaded, as spans of days.
    pub(crate) gaps: Vec<(NaiveDate, NaiveDate)>,
    /// The 20/40/60/80 % quantiles of messages per active day and per active month.
    pub day_thresholds: [usize; 4],
    pub month_thresholds: [usize; 4],
    /// Each segment's first and last day.
    pub segment_days: Vec<(NaiveDate, NaiveDate)>,
    /// Each segment's messages (after the filter).
    pub segment_counts: Vec<usize>,
}

/// The 20/40/60/80 % quantiles of `values`.
pub fn quantiles(mut values: Vec<usize>) -> [usize; 4] {
    if values.is_empty() {
        return [0; 4];
    }
    values.sort_unstable();
    let last = values.len() - 1;
    [0.2, 0.4, 0.6, 0.8].map(|p: f64| values[(p * last as f64).floor() as usize])
}

/// A count's heat: 0 for none, else 1–5 by the thresholds (ties fall into the lower level).
pub fn heat(count: usize, thresholds: &[usize; 4]) -> u8 {
    if count == 0 {
        return 0;
    }
    1 + thresholds.iter().filter(|&&t| count > t).count() as u8
}

impl CalendarModel {
    pub fn build(source: &Source) -> CalendarModel {
        let zone = &source.clock.zone;
        let mut days: HashMap<NaiveDate, DayInfo> = HashMap::new();
        let mut months: BTreeMap<Month, usize> = BTreeMap::new();
        let segments = source.sense.map_or(0, |sense| sense.segments.len());
        let mut segment_counts = vec![0; segments];
        for post in source.posts {
            let date = zone.date(post.at);
            let day = days.entry(date).or_default();
            day.total += 1;
            if !source.show.passes(post) {
                continue;
            }
            let mut marks = post.marks;
            if !marks.contains(Marks::MINE)
                && source.last_viewed_at.is_some_and(|viewed| post.at > viewed)
            {
                marks.insert(Marks::UNREAD);
            }
            day.count += 1;
            day.marks.insert(marks);
            if day.first.is_none() {
                day.first = Some(post.id.clone());
            }
            let segment = source.sense.and_then(|sense| sense.segment_of(&post.id));
            if let Some(k) = segment {
                segment_counts[k] += 1;
            }
            match day.entries.iter_mut().find(|(entry, _)| *entry == segment) {
                Some((_, n)) => *n += 1,
                None => day.entries.push((segment, 1)),
            }
            *months.entry(Month::of(date)).or_default() += 1;
        }
        let first_day = source.posts.first().map(|post| zone.date(post.at));
        let created = source
            .created_at
            .filter(|&at| at > 0)
            .map(|at| zone.date(at));
        let start = [created, first_day, Some(source.today)]
            .into_iter()
            .flatten()
            .min()
            .unwrap_or(source.today);
        let end = source.today.max(start);
        let gaps = source
            .gaps
            .iter()
            .map(|&(from, to)| (zone.date(from).max(start), zone.date(to).min(end)))
            .filter(|(from, to)| from <= to)
            .collect();
        let day_thresholds = quantiles(
            days.values()
                .map(|day| day.count)
                .filter(|&n| n > 0)
                .collect(),
        );
        let month_thresholds = quantiles(months.values().copied().filter(|&n| n > 0).collect());
        let segment_days = source.sense.map_or_else(Vec::new, |sense| {
            sense
                .segments
                .iter()
                .map(|s| (zone.date(s.first_at), zone.date(s.last_at)))
                .collect()
        });
        CalendarModel {
            start,
            end,
            days,
            months,
            gaps,
            day_thresholds,
            month_thresholds,
            segment_days,
            segment_counts,
        }
    }

    pub fn day(&self, date: NaiveDate) -> Option<&DayInfo> {
        self.days.get(&date)
    }

    /// Messages on `date` (after the filter).
    pub fn count(&self, date: NaiveDate) -> usize {
        self.days.get(&date).map_or(0, |day| day.count)
    }

    /// A day with messages (after the filter): it reacts to clicks.
    pub fn is_active(&self, date: NaiveDate) -> bool {
        self.count(date) > 0
    }

    pub fn contains(&self, date: NaiveDate) -> bool {
        (self.start..=self.end).contains(&date)
    }

    pub fn gap(&self, date: NaiveDate) -> Option<Gap> {
        if !self
            .gaps
            .iter()
            .any(|(from, to)| (*from..=*to).contains(&date))
        {
            return None;
        }
        if !self.days.get(&date).is_some_and(|day| day.total > 0) {
            return Some(Gap::Full);
        }
        // a gap starting here, after the day's last loaded message, and ending on a later
        // day: the day's end isn't loaded
        let end_missing = self
            .gaps
            .iter()
            .any(|(from, to)| *from == date && *to != date);
        Some(Gap::Part(if end_missing {
            Missing::End
        } else {
            Missing::Start
        }))
    }

    /// How much of a month isn't loaded: all of it when none of its days (in the Calendar) is
    /// loaded; else the start or the end, by whether its last day's end is loaded.
    pub fn month_gap(&self, month: Month) -> Option<Gap> {
        let (from, to) = (
            month_first(month).max(self.start),
            month_last(month).min(self.end),
        );
        if from > to {
            return None;
        }
        let days = || from.iter_days().take_while(move |date| *date <= to);
        let gaps: Vec<Option<Gap>> = days().map(|date| self.gap(date)).collect();
        if gaps.iter().all(Option::is_none) {
            return None;
        }
        if gaps.iter().all(|gap| *gap == Some(Gap::Full)) {
            return Some(Gap::Full);
        }
        let end_loaded = matches!(gaps.last(), Some(None | Some(Gap::Part(Missing::Start))));
        Some(Gap::Part(if end_loaded {
            Missing::Start
        } else {
            Missing::End
        }))
    }

    pub fn heat(&self, date: NaiveDate) -> u8 {
        heat(self.count(date), &self.day_thresholds)
    }

    pub fn month_count(&self, month: Month) -> usize {
        self.months.get(&month).copied().unwrap_or(0)
    }

    pub fn month_heat(&self, month: Month) -> u8 {
        heat(self.month_count(month), &self.month_thresholds)
    }

    pub fn marks(&self, date: NaiveDate) -> Marks {
        self.days
            .get(&date)
            .map_or_else(Marks::default, |day| day.marks)
    }

    /// The first message of `date` (after the filter): what a click shows.
    pub fn first_post(&self, date: NaiveDate) -> Option<&PostId> {
        self.days.get(&date)?.first.as_ref()
    }

    /// The first active day of `month`.
    pub fn first_day_of(&self, month: Month) -> Option<NaiveDate> {
        let mut day = month_first(month).max(self.start);
        let last = month_last(month).min(self.end);
        while day <= last {
            if self.is_active(day) {
                return Some(day);
            }
            day = day.succ_opt()?;
        }
        None
    }

    /// Whether `date` is within segment `k`'s days. A reply later than its segment belongs to
    /// it (to its root's) but counts as the day's message, not as the topic being there.
    pub fn within(&self, k: usize, date: NaiveDate) -> bool {
        self.segment_days
            .get(k)
            .is_none_or(|(first, last)| (*first..=*last).contains(&date))
    }

    /// Whether the segment runs over more than one day.
    pub fn is_multi_day(&self, k: usize) -> bool {
        self.segment_days.get(k).is_some_and(|(a, b)| a != b)
    }

    /// The day's segment with the most messages that day (`multi`: among those running over
    /// several days, the one with the most messages in all).
    pub fn largest(&self, date: NaiveDate, multi: bool) -> Option<usize> {
        let day = self.days.get(&date)?;
        day.entries
            .iter()
            .filter_map(|&(k, n)| Some((k?, n)))
            .filter(|&(k, _)| self.within(k, date))
            .filter(|&(k, _)| !multi || self.is_multi_day(k))
            .map(|(k, n)| {
                let size = if multi {
                    self.segment_counts.get(k).copied().unwrap_or(n)
                } else {
                    n
                };
                (k, size)
            })
            // The first of equals.
            .fold(None, |best: Option<(usize, usize)>, (k, size)| match best {
                Some((_, top)) if top >= size => best,
                _ => Some((k, size)),
            })
            .map(|(k, _)| k)
    }

    /// Whether a weekend day in `from..=to` has messages (for `Weekends::Auto`).
    pub fn weekend_messages(&self, from: NaiveDate, to: NaiveDate) -> bool {
        self.days.iter().any(|(date, day)| {
            day.count > 0 && is_weekend(date.weekday()) && (from..=to).contains(date)
        })
    }

    /// The Week level's lines of the row starting on `row` (§5.1): segments running over
    /// several of its days as bars in the first free line, then the others, in at most
    /// `lines` lines; what doesn't fit counts as "+N more" in its days.
    pub fn week_lines(&self, row: NaiveDate, lines: usize) -> WeekRow {
        // Each entry with the columns it has messages in.
        let mut columns: Vec<(Option<usize>, Vec<usize>)> = Vec::new();
        for column in 0..7 {
            let Some(day) = self.days.get(&(row + Days::new(column as u64))) else {
                continue;
            };
            for &(entry, n) in &day.entries {
                let date = row + Days::new(column as u64);
                if n == 0 || entry.is_some_and(|k| !self.within(k, date)) {
                    continue;
                }
                match entry.and_then(|k| columns.iter_mut().find(|(e, _)| *e == Some(k))) {
                    Some((_, cols)) => cols.push(column),
                    None => columns.push((entry, vec![column])),
                }
            }
        }
        columns.sort_by_key(|(entry, cols)| (entry.is_none(), *entry, cols[0]));
        let mut taken = vec![[false; 7]; lines];
        let mut out = WeekRow {
            lines: Vec::new(),
            more: [0; 7],
        };
        let mut singles = Vec::new();
        for (entry, cols) in columns {
            let span = entry.and_then(|k| {
                let (first, last) = *self.segment_days.get(k)?;
                let row_end = row + Days::new(6);
                let a = (first.max(row) - row).num_days() as usize;
                let b = (last.min(row_end) - row).num_days() as usize;
                (b > a).then_some((a, b))
            });
            match span {
                Some((a, b)) => match (0..lines).find(|&line| (a..=b).all(|c| !taken[line][c])) {
                    Some(line) => {
                        taken[line][a..=b].fill(true);
                        out.lines.push(WeekLine {
                            entry,
                            from: a,
                            to: b,
                            line,
                            column_of_day: cols[0],
                        });
                    }
                    None => {
                        for column in cols {
                            out.more[column] += 1;
                        }
                    }
                },
                None => singles.extend(cols.into_iter().map(|column| (entry, column))),
            }
        }
        for (entry, column) in singles {
            match (0..lines).find(|&line| !taken[line][column]) {
                Some(line) => {
                    taken[line][column] = true;
                    out.lines.push(WeekLine {
                        entry,
                        from: column,
                        to: column,
                        line,
                        column_of_day: column,
                    });
                }
                None => out.more[column] += 1,
            }
        }
        out
    }
}

/// A Week row's lines.
#[derive(Clone, Debug, PartialEq)]
pub struct WeekRow {
    pub lines: Vec<WeekLine>,
    /// Per column: entries that didn't fit.
    pub more: [usize; 7],
}

/// A line of a Week row: a segment (or a day's messages outside the analysis) in columns
/// `from..=to` (a bar when they differ).
#[derive(Clone, Debug, PartialEq)]
pub struct WeekLine {
    pub entry: Option<usize>,
    pub from: usize,
    pub to: usize,
    pub line: usize,
    /// The first column with its messages (whose count a day line shows).
    pub column_of_day: usize,
}

/// The days a date query names (§9.3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DateSpan {
    pub from: NaiveDate,
    pub to: NaiveDate,
}

impl DateSpan {
    fn day(day: NaiveDate) -> DateSpan {
        DateSpan { from: day, to: day }
    }

    fn month(month: Month) -> DateSpan {
        DateSpan {
            from: month_first(month),
            to: month_last(month),
        }
    }

    pub fn contains(&self, date: NaiveDate) -> bool {
        (self.from..=self.to).contains(&date)
    }
}

const MONTHS: [&str; 12] = [
    "january",
    "february",
    "march",
    "april",
    "may",
    "june",
    "july",
    "august",
    "september",
    "october",
    "november",
    "december",
];
const WEEKDAYS: [&str; 7] = [
    "monday",
    "tuesday",
    "wednesday",
    "thursday",
    "friday",
    "saturday",
    "sunday",
];

/// A month's name or its abbreviation of at least three letters ("nov", "sept").
fn month_name(token: &str) -> Option<u32> {
    if token.len() < 3 {
        return None;
    }
    MONTHS
        .iter()
        .position(|name| name.starts_with(token))
        .map(|index| index as u32 + 1)
}

fn weekday_name(token: &str) -> bool {
    token.len() >= 3 && WEEKDAYS.iter().any(|name| name.starts_with(token))
}

fn year(token: &str) -> Option<i32> {
    (token.len() == 4 && token.bytes().all(|b| b.is_ascii_digit()))
        .then(|| token.parse().ok())
        .flatten()
        .filter(|year| (1970..=9999).contains(year))
}

fn number(token: &str, max: u32) -> Option<u32> {
    (token.len() <= 2 && token.bytes().all(|b| b.is_ascii_digit()))
        .then(|| token.parse().ok())
        .flatten()
        .filter(|n| (1..=max).contains(n))
}

/// "w47" → 47.
fn week_token(token: &str) -> Option<u32> {
    number(token.strip_prefix('w')?, 53)
}

fn iso_week(year: i32, week: u32) -> Option<DateSpan> {
    let from = NaiveDate::from_isoywd_opt(year, week, Weekday::Mon)?;
    Some(DateSpan {
        from,
        to: from + Days::new(6),
    })
}

/// The latest day `month`/`day` not after `today`.
fn latest_day(month: u32, day: u32, today: NaiveDate) -> Option<NaiveDate> {
    (0..=8)
        .filter_map(|back| NaiveDate::from_ymd_opt(today.year() - back, month, day))
        .find(|date| *date <= today)
}

/// A query that reads as a date: a year, a month, a day, an ISO week, "today", "yesterday"
/// (§9.3). Without a year, the latest one up to today.
pub fn parse_date(query: &str, today: NaiveDate) -> Option<DateSpan> {
    let lower = query.trim().to_lowercase();
    let mut tokens: Vec<&str> = lower
        .split(|c: char| c.is_whitespace() || c == ',' || c == '.')
        .filter(|token| !token.is_empty())
        .collect();
    // "Tue 24 Nov 2026": the weekday adds nothing.
    if tokens.len() > 1 && weekday_name(tokens[0]) {
        tokens.remove(0);
    }
    match tokens.as_slice() {
        ["today"] => Some(DateSpan::day(today)),
        ["yesterday"] => today.pred_opt().map(DateSpan::day),
        [token] => {
            if let Some(year) = year(token) {
                return Some(DateSpan {
                    from: NaiveDate::from_ymd_opt(year, 1, 1)?,
                    to: NaiveDate::from_ymd_opt(year, 12, 31)?,
                });
            }
            if let Some(month) = month_name(token) {
                let year = if month <= today.month() {
                    today.year()
                } else {
                    today.year() - 1
                };
                return Some(DateSpan::month(Month { year, month }));
            }
            if let Some(week) = week_token(token) {
                return [today.iso_week().year(), today.iso_week().year() - 1]
                    .into_iter()
                    .filter_map(|year| iso_week(year, week))
                    .find(|span| span.from <= today);
            }
            let parts: Vec<&str> = token.split('-').collect();
            match parts.as_slice() {
                [y, w] if w.starts_with('w') => iso_week(year(y)?, week_token(w)?),
                [y, m] => Some(DateSpan::month(Month {
                    year: year(y)?,
                    month: number(m, 12)?,
                })),
                [y, m, d] => NaiveDate::from_ymd_opt(year(y)?, number(m, 12)?, number(d, 31)?)
                    .map(DateSpan::day),
                _ => None,
            }
        }
        [a, b] => {
            if let (Some(month), Some(year)) = (month_name(a), year(b)) {
                return Some(DateSpan::month(Month { year, month }));
            }
            if let (Some(week), Some(year)) = (week_token(a), year(b)) {
                return iso_week(year, week);
            }
            let (month, day) = match (month_name(a), month_name(b)) {
                (Some(month), _) => (month, number(b, 31)?),
                (_, Some(month)) => (month, number(a, 31)?),
                _ => return None,
            };
            latest_day(month, day, today).map(DateSpan::day)
        }
        [a, b, c] => {
            let year = year(c)?;
            let (month, day) = match (month_name(a), month_name(b)) {
                (Some(month), _) => (month, number(b, 31)?),
                (_, Some(month)) => (month, number(a, 31)?),
                _ => return None,
            };
            NaiveDate::from_ymd_opt(year, month, day).map(DateSpan::day)
        }
        _ => None,
    }
}

/// "The chat started on 3 Feb 2022": a date query before the chat's first day.
pub fn out_of_range(span: &DateSpan, model: &CalendarModel) -> Option<String> {
    if span.to < model.start {
        Some(format!(
            "The chat started on {}",
            model.start.format("%-d %b %Y")
        ))
    } else if span.from > model.end {
        Some("That date is in the future".to_owned())
    } else {
        None
    }
}

#[cfg(test)]
#[path = "calendar_tests.rs"]
mod tests;
