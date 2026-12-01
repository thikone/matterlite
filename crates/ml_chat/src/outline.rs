// SPDX-License-Identifier: AGPL-3.0-only

//! The History pane's Outline (MatterLite-Sense.md §6), independent of the view: a chat's
//! episodes grouped by month, oldest first (a one-segment episode by its title, a longer one
//! by its topic with its segments below), or its days when it has no analysis; search over
//! messages (💬) and over topics and dates (◆), with matching messages as children; the
//! topic focus and stepping through the focused segments.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use chrono::{Datelike as _, NaiveDate};
use mm_model::{Post, PostId};
use mm_sense::ChatSense;

use crate::timeline::Clock;

/// What a chat's topic focus picks (§6 "Focus"): the timeline, MapWrap and the Outline dim
/// everything else.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TopicFocus {
    /// A broad topic (a lane).
    Broad(usize),
    Specific(usize),
    /// The segments in the chat's low third of confidence whose topic the user hasn't set.
    LowConfidence,
}

impl TopicFocus {
    /// Whether segment `k` is in the focus.
    pub fn contains(self, sense: &ChatSense, k: usize) -> bool {
        let Some(s) = sense.segments.get(k) else {
            return false;
        };
        match self {
            TopicFocus::Broad(b) => s.broad == b,
            TopicFocus::Specific(t) => s.specific == t,
            TopicFocus::LowConfidence => s.third == 0 && !s.topic_by_user && sense.has_lanes(),
        }
    }

    /// Whether its topic still has segments (a topic the user made goes when its last
    /// segment does; a stale focus then means nothing).
    pub fn exists(self, sense: &ChatSense) -> bool {
        let has = |topic: Option<&mm_sense::Topic>| topic.is_some_and(|t| !t.segments.is_empty());
        match self {
            TopicFocus::Broad(b) => has(sense.broad.get(b)),
            TopicFocus::Specific(t) => has(sense.specific.get(t)),
            TopicFocus::LowConfidence => true,
        }
    }

    pub fn name(self, sense: &ChatSense) -> String {
        let named = |topic: Option<&mm_sense::Topic>, fallback: String| {
            topic
                .map(|t| t.name.clone())
                .filter(|name| !name.is_empty())
                .unwrap_or(fallback)
        };
        match self {
            TopicFocus::Broad(b) => named(sense.broad.get(b), format!("Topic {}", b + 1)),
            TopicFocus::Specific(t) => named(sense.specific.get(t), format!("Topic {}", t + 1)),
            TopicFocus::LowConfidence => "Low confidence (to check)".to_owned(),
        }
    }
}

/// "12 segments, 340 messages": what the focus (or the whole chat) holds.
pub fn summary(sense: &ChatSense, focus: Option<TopicFocus>) -> String {
    let (segments, messages) = sense
        .segments
        .iter()
        .enumerate()
        .filter(|&(k, _)| focus.is_none_or(|f| f.contains(sense, k)))
        .fold((0, 0), |(n, m), (_, s)| (n + 1, m + s.span.len()));
    let plural = |n: usize, word: &str| format!("{n} {word}{}", if n == 1 { "" } else { "s" });
    format!(
        "{}, {}",
        plural(segments, "segment"),
        plural(messages, "message")
    )
}

/// The segment after (`forward`) or before `from` in the focus (any segment without one);
/// from nowhere, the first or the last.
pub fn step(
    sense: &ChatSense,
    focus: Option<TopicFocus>,
    from: Option<usize>,
    forward: bool,
) -> Option<usize> {
    let ok = |k: &usize| focus.is_none_or(|f| f.contains(sense, *k));
    let n = sense.segments.len();
    match (from, forward) {
        (Some(from), true) => (from + 1..n).find(ok),
        (None, true) => (0..n).find(ok),
        (Some(from), false) => (0..from.min(n)).rev().find(ok),
        (None, false) => (0..n).rev().find(ok),
    }
}

/// A calendar month.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Month {
    pub year: i32,
    pub month: u32,
}

impl Month {
    pub fn of(date: NaiveDate) -> Month {
        Month {
            year: date.year(),
            month: date.month(),
        }
    }

    /// "November 2026".
    pub fn label(self) -> String {
        NaiveDate::from_ymd_opt(self.year, self.month, 1)
            .map(|date| date.format("%B %Y").to_string())
            .unwrap_or_default()
    }

    fn key(self) -> String {
        format!("{:04}-{:02}", self.year, self.month)
    }

    fn parse(key: &str) -> Option<Month> {
        let (year, month) = key.split_once('-')?;
        Some(Month {
            year: year.parse().ok()?,
            month: month.parse().ok()?,
        })
    }
}

/// Which months are open: the newest by default, the others closed; what the user changed is
/// kept per chat (as JSON in the UI state).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OpenMonths {
    changed: BTreeMap<Month, bool>,
}

impl OpenMonths {
    pub fn is_open(&self, month: Month, newest: Option<Month>) -> bool {
        self.changed
            .get(&month)
            .copied()
            .unwrap_or(Some(month) == newest)
    }

    pub fn toggle(&mut self, month: Month, newest: Option<Month>) {
        let open = !self.is_open(month, newest);
        if open == (Some(month) == newest) {
            self.changed.remove(&month);
        } else {
            self.changed.insert(month, open);
        }
    }

    pub fn to_json(&self) -> String {
        let map: serde_json::Map<String, serde_json::Value> = self
            .changed
            .iter()
            .map(|(month, open)| (month.key(), (*open).into()))
            .collect();
        serde_json::Value::Object(map).to_string()
    }

    pub fn from_json(json: &str) -> Self {
        let map: serde_json::Map<String, serde_json::Value> =
            serde_json::from_str(json).unwrap_or_default();
        Self {
            changed: map
                .into_iter()
                .filter_map(|(key, open)| Some((Month::parse(&key)?, open.as_bool()?)))
                .collect(),
        }
    }
}

/// One line of the Outline.
#[derive(Clone, Debug, PartialEq)]
pub enum Entry {
    Month {
        month: Month,
        /// Its segments (or days without an analysis).
        count: usize,
        /// While searching: what matched in it.
        matches: Option<usize>,
        open: bool,
    },
    /// A one-segment episode, the topic heading of a longer one, or (`child`) one segment of
    /// a longer one.
    Topic {
        /// The first post of its first segment.
        post: PostId,
        at: i64,
        title: String,
        /// The lane colour's number (its broad topic).
        colour: usize,
        corrected: bool,
        /// Its segments, inclusive.
        segments: (usize, usize),
        child: bool,
        matches: Option<usize>,
    },
    /// A day of a chat without an analysis: "Mon 9 Nov".
    Day {
        date: NaiveDate,
        post: PostId,
        label: String,
        count: usize,
        matches: Option<usize>,
    },
    /// A matching message, under its topic or day (`depth` 1), or under a segment of a
    /// longer episode (2).
    Message { post: PostId, depth: u8 },
}

/// What the Outline is built from.
pub struct Input<'a> {
    /// The chat's loaded messages (and those the server search found), oldest first.
    pub posts: &'a [Arc<Post>],
    pub sense: Option<&'a ChatSense>,
    pub clock: &'a Clock,
    /// Messages matching the query (💬), while searching messages.
    pub matches: Option<&'a HashSet<PostId>>,
    /// The query against titles, topic names and dates (◆), while searching topics.
    pub topic_match: Option<&'a dyn Fn(&str) -> bool>,
    pub open: &'a OpenMonths,
    /// Only these messages count (the Calendar's filter and range, MatterLite-Calendar.md
    /// §8.3–8.4): segments and days without any of them hide. `None`: all.
    pub only: Option<&'a HashSet<PostId>>,
}

impl Input<'_> {
    fn searching(&self) -> bool {
        self.matches.is_some() || self.topic_match.is_some()
    }

    fn message_matches(&self, post: &PostId) -> bool {
        self.matches.is_some_and(|ids| ids.contains(post)) && self.counts(post)
    }

    fn counts(&self, post: &PostId) -> bool {
        self.only.is_none_or(|only| only.contains(post))
    }

    fn text_matches(&self, text: &str) -> bool {
        self.topic_match.is_some_and(|matches| matches(text))
    }

    /// "Tue 24 Nov 2026", what a typed date is matched against.
    fn date_text(&self, at: i64) -> String {
        self.clock
            .zone
            .date(at)
            .format("%a %-d %b %Y %Y-%m-%d")
            .to_string()
    }
}

/// The Outline's lines.
pub fn outline(input: &Input) -> Vec<Entry> {
    match input.sense {
        Some(sense) if !sense.segments.is_empty() => by_topic(input, sense),
        _ => by_day(input),
    }
}

/// An item of a month: its time and its lines.
type Item = (i64, Vec<Entry>);

fn by_topic(input: &Input, sense: &ChatSense) -> Vec<Entry> {
    let searching = input.searching();
    // Matching messages by segment, and those outside the analysis.
    let mut found: HashMap<usize, Vec<&Arc<Post>>> = HashMap::new();
    let mut outside: Vec<&Arc<Post>> = Vec::new();
    for post in input.posts {
        if !input.message_matches(&post.id) {
            continue;
        }
        match sense.segment_of(&post.id) {
            Some(k) => found.entry(k).or_default().push(post),
            None => outside.push(post),
        }
    }
    let topic_name = |t: usize| {
        sense
            .specific
            .get(t)
            .map(|t| t.name.clone())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| format!("Topic {}", t + 1))
    };
    let hit = |k: usize| {
        let s = &sense.segments[k];
        input.text_matches(&s.title)
            || input.text_matches(&topic_name(s.specific))
            || sense
                .broad
                .get(s.broad)
                .is_some_and(|b| input.text_matches(&b.name))
            || input.text_matches(&input.date_text(s.first_at))
    };
    let messages = |k: usize, depth: u8| -> Vec<Entry> {
        found
            .get(&k)
            .into_iter()
            .flatten()
            .map(|post| Entry::Message {
                post: post.id.clone(),
                depth,
            })
            .collect()
    };
    // With a filter or range: the segments holding messages that count.
    let kept: Option<HashSet<usize>> = input
        .only
        .map(|only| only.iter().filter_map(|id| sense.segment_of(id)).collect());
    let segment = |k: usize, child: bool, matches: Option<usize>| {
        let s = &sense.segments[k];
        Entry::Topic {
            post: s.first_post.clone(),
            at: s.first_at,
            title: s.title.clone(),
            colour: s.broad,
            corrected: s.corrected(),
            segments: (k, k),
            child,
            matches,
        }
    };

    let mut months: BTreeMap<Month, (usize, usize, Vec<Item>)> = BTreeMap::new();
    for episode in &sense.episodes {
        let (first, last) = (episode.first, episode.last);
        let at = sense.segments[first].first_at;
        let month = Month::of(input.clock.zone.date(at));
        let entry = months.entry(month).or_default();
        entry.0 += last + 1 - first;
        let shown: Vec<(usize, usize)> = (first..=last)
            .filter(|k| kept.as_ref().is_none_or(|kept| kept.contains(k)))
            .filter_map(|k| {
                let n = found.get(&k).map_or(0, Vec::len);
                let topic = hit(k);
                (!searching || n > 0 || topic).then_some((k, n + usize::from(topic && n == 0)))
            })
            .collect();
        if shown.is_empty() {
            continue;
        }
        let matched: usize = shown.iter().map(|(_, n)| n).sum();
        entry.1 += matched;
        let matches = searching.then_some(matched);
        let mut lines = Vec::new();
        if first == last {
            lines.push(segment(first, false, matches));
            lines.extend(messages(first, 1));
        } else {
            let s = &sense.segments[first];
            lines.push(Entry::Topic {
                post: s.first_post.clone(),
                at,
                title: topic_name(episode.topic),
                colour: s.broad,
                corrected: (first..=last).any(|k| sense.segments[k].corrected()),
                segments: (first, last),
                child: false,
                matches,
            });
            for (k, n) in shown {
                lines.push(segment(k, true, searching.then_some(n)));
                lines.extend(messages(k, 2));
            }
        }
        entry.2.push((at, lines));
    }
    for post in outside {
        let month = Month::of(input.clock.zone.date(post.create_at));
        let entry = months.entry(month).or_default();
        entry.1 += 1;
        entry.2.push((
            post.create_at,
            vec![Entry::Message {
                post: post.id.clone(),
                depth: 1,
            }],
        ));
    }
    assemble(input, months)
}

fn by_day(input: &Input) -> Vec<Entry> {
    let searching = input.searching();
    let mut days: Vec<(NaiveDate, Vec<&Arc<Post>>)> = Vec::new();
    for post in input.posts.iter().filter(|post| input.counts(&post.id)) {
        let date = input.clock.zone.date(post.create_at);
        match days.last_mut() {
            Some((day, posts)) if *day == date => posts.push(post),
            _ => days.push((date, vec![post])),
        }
    }
    let mut months: BTreeMap<Month, (usize, usize, Vec<Item>)> = BTreeMap::new();
    for (date, posts) in days {
        let entry = months.entry(Month::of(date)).or_default();
        entry.0 += 1;
        let label = date.format("%a %-d %b").to_string();
        let found: Vec<&&Arc<Post>> = posts
            .iter()
            .filter(|post| input.message_matches(&post.id))
            .collect();
        let date_hit = input.text_matches(&input.date_text(posts[0].create_at));
        if searching && found.is_empty() && !date_hit {
            continue;
        }
        let matched = found.len().max(usize::from(date_hit));
        entry.1 += matched;
        let mut lines = vec![Entry::Day {
            date,
            post: posts[0].id.clone(),
            label,
            count: posts.len(),
            matches: searching.then_some(matched),
        }];
        lines.extend(found.into_iter().map(|post| Entry::Message {
            post: post.id.clone(),
            depth: 1,
        }));
        entry.2.push((posts[0].create_at, lines));
    }
    assemble(input, months)
}

/// Month headings over their items in time order; while searching, only months with matches,
/// open; with a filter or range, only months with entries.
fn assemble(input: &Input, months: BTreeMap<Month, (usize, usize, Vec<Item>)>) -> Vec<Entry> {
    let searching = input.searching();
    let newest = months.keys().next_back().copied();
    let mut out = Vec::new();
    for (month, (count, matched, mut items)) in months {
        // Searching or filtering: months with nothing to show hide.
        if (searching || input.only.is_some()) && items.is_empty() {
            continue;
        }
        let open = searching || input.open.is_open(month, newest);
        out.push(Entry::Month {
            month,
            count,
            matches: searching.then_some(matched),
            open,
        });
        if open {
            items.sort_by_key(|(at, _)| *at);
            out.extend(items.into_iter().flat_map(|(_, lines)| lines));
        }
    }
    out
}

/// The newest month of the chat (open by default).
pub fn newest_month(entries: &[Entry]) -> Option<Month> {
    entries.iter().rev().find_map(|entry| match entry {
        Entry::Month { month, .. } => Some(*month),
        _ => None,
    })
}

/// The line holding `post` (the message being read): its own line when it is a matching
/// message, else its segment's line (a segment row before its episode's heading), its day,
/// or its episode's month when that is closed.
pub fn current_line(
    entries: &[Entry],
    sense: Option<&ChatSense>,
    post: &PostId,
    at: i64,
    clock: &Clock,
) -> Option<usize> {
    if let Some(index) = entries
        .iter()
        .position(|entry| matches!(entry, Entry::Message { post: p, .. } if p == post))
    {
        return Some(index);
    }
    let date = clock.zone.date(at);
    let segment = sense.and_then(|sense| sense.segment_of(post));
    // A closed month stands for its episodes: the month of the episode holding the post.
    let episode_at = sense.zip(segment).and_then(|(sense, k)| {
        let e = sense
            .episodes
            .iter()
            .find(|e| (e.first..=e.last).contains(&k))?;
        Some(sense.segments[e.first].first_at)
    });
    let month_of_post = Month::of(clock.zone.date(episode_at.unwrap_or(at)));
    let (mut topic, mut month_line) = (None, None);
    for (index, entry) in entries.iter().enumerate() {
        match entry {
            Entry::Month { month, .. } if *month == month_of_post => month_line = Some(index),
            Entry::Topic {
                segments, child, ..
            } if segment.is_some_and(|k| (segments.0..=segments.1).contains(&k)) => {
                topic = Some(index);
                if *child {
                    return topic;
                }
            }
            Entry::Day { date: day, .. } if *day == date => return Some(index),
            _ => {}
        }
    }
    topic.or(month_line)
}

#[cfg(test)]
#[path = "outline_tests.rs"]
mod tests;
