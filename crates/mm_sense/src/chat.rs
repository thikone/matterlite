// SPDX-License-Identifier: AGPL-3.0-only

//! One chat's analysis as the UI sees it (MatterLite-Sense.md §3, §9): segments, topics,
//! episodes, titles and confidence, with the user's corrections applied. [`ChatModel`]
//! computes and updates it; [`analyse`] runs it once.

use std::collections::HashMap;

use mm_model::PostId;

use crate::corrections::{self, Correction, Corrections, LabelChoice};
use crate::labels::LabelSet;
use crate::message::Message;
use crate::model::ChatModel;
use crate::segment::Params;
use crate::text;
use crate::topics::{self, Episode, Span};
use crate::vectors::Rows;

/// Which method produced a result (MatterLite-Sense.md §8).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    /// TF-IDF/LSA vectors and keyphrases.
    Words,
    /// Vectors from the bundled embedding model.
    Embedding,
}

impl Level {
    pub fn as_str(self) -> &'static str {
        match self {
            Level::Words => "words",
            Level::Embedding => "embedding",
        }
    }

    pub fn parse(text: &str) -> Option<Level> {
        match text {
            "words" => Some(Level::Words),
            "embedding" => Some(Level::Embedding),
            _ => None,
        }
    }
}

/// Where a segment's title comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TitleSource {
    Keyphrases,
    /// The segment's own text: too short for a title.
    Text,
    /// Renamed by the user.
    User,
    /// A language model's (over the analysis's, never stored: MatterLite-Sense.md §10).
    Llm,
}

impl TitleSource {
    pub fn as_str(self) -> &'static str {
        match self {
            TitleSource::Keyphrases => "keyphrases",
            TitleSource::Text => "text",
            TitleSource::User => "user",
            TitleSource::Llm => "llm",
        }
    }

    pub fn parse(text: &str) -> Option<TitleSource> {
        match text {
            "keyphrases" => Some(TitleSource::Keyphrases),
            "text" => Some(TitleSource::Text),
            "user" => Some(TitleSource::User),
            "llm" => Some(TitleSource::Llm),
            _ => None,
        }
    }
}

/// A run of consecutive messages about one subject.
#[derive(Clone, Debug, PartialEq)]
pub struct Segment {
    /// Messages `span.start..span.end` of [`ChatSense::posts`].
    pub span: Span,
    pub first_post: PostId,
    pub last_post: PostId,
    pub first_at: i64,
    pub last_at: i64,
    pub title: String,
    pub title_source: TitleSource,
    pub broad: usize,
    pub specific: usize,
    /// How well it fits its topic (MatterLite-Sense.md §4.4), and that score's third in the
    /// chat: 0 low, 1 middle, 2 high.
    pub confidence: f64,
    pub third: u8,
    /// In the newest `block` messages of a live chat: shown, but without a divider yet
    /// (MatterLite-Sense.md §11.1).
    pub provisional: bool,
    /// Started by the user's correction.
    pub split_by_user: bool,
    /// Its topic was set by the user ("Set topic…").
    pub topic_by_user: bool,
    /// The user's corrections that apply to it: a start at its first post, joins, a title
    /// or a topic at one of its posts.
    pub corrections: Vec<Correction>,
    /// What the analysis gave it, before the user's title and topic (what the cache keeps).
    pub analysed: SegmentInfo,
}

impl Segment {
    /// Whether the user corrected it (✎).
    pub fn corrected(&self) -> bool {
        !self.corrections.is_empty()
    }
}

/// A discovered topic. Numbers stay across analyses (MatterLite-Sense.md §11.4), so a number
/// can be unused: a topic without segments.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Topic {
    pub name: String,
    pub keywords: Vec<String>,
    /// The broad topic of a specific one.
    pub parent: Option<usize>,
    /// Its segments, in chat order.
    pub segments: Vec<usize>,
    pub messages: usize,
    /// Made by the user ("New topic…"): not a discovered topic, so not stored.
    pub by_user: bool,
}

/// One chat's analysis: what MapWrap, the divider rows and the Outline are built from.
#[derive(Clone, Debug, PartialEq)]
pub struct ChatSense {
    pub level: Level,
    pub params_version: u32,
    /// The messages analysed, in chat order.
    pub posts: Vec<PostId>,
    pub segments: Vec<Segment>,
    /// The lanes of MapWrap without a label set.
    pub broad: Vec<Topic>,
    pub specific: Vec<Topic>,
    /// Runs of segments on one specific topic: the Outline's rows.
    pub episodes: Vec<Episode>,
    /// The chat's label set: its labels are the broad topics, in order (MatterLite-Sense.md
    /// §7).
    pub labels: Option<LabelSet>,
    /// The segment of each message: a reply's is its root's (when the root is analysed).
    member: Vec<usize>,
    index: HashMap<PostId, usize>,
}

impl ChatSense {
    /// The segment a post belongs to.
    pub fn segment_of(&self, post: &PostId) -> Option<usize> {
        self.index.get(post).map(|&i| self.member[i])
    }

    /// Whether the chat has more than one lane.
    pub fn has_lanes(&self) -> bool {
        self.broad.iter().filter(|t| !t.segments.is_empty()).count() > 1
    }
}

/// A topic's name and the keyphrases it was made from.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct TopicName {
    pub name: String,
    pub keywords: Vec<String>,
}

/// What the analysis gives a segment, kept while its messages don't change.
#[derive(Clone, Debug, PartialEq)]
pub struct SegmentInfo {
    /// The generated title (a user's title is applied on top).
    pub title: String,
    pub title_source: TitleSource,
    pub broad: usize,
    pub specific: usize,
}

/// Everything a [`ChatSense`] is built from.
pub(crate) struct Parts<'a> {
    pub level: Level,
    pub params: &'a Params,
    pub messages: &'a [Message],
    pub spans: &'a [Span],
    pub info: &'a [SegmentInfo],
    pub confidence: &'a [f64],
    pub pinned: &'a [bool],
    pub broad_names: &'a [TopicName],
    pub specific_names: &'a [TopicName],
    /// The broad topic of each specific one.
    pub parent: &'a [usize],
    pub labels: Option<&'a LabelSet>,
    pub corrections: &'a Corrections,
    pub now: i64,
}

pub(crate) fn build(parts: Parts<'_>) -> ChatSense {
    let Parts {
        level,
        params: p,
        messages,
        spans,
        info,
        confidence,
        pinned,
        broad_names,
        specific_names,
        parent,
        labels,
        corrections,
        now,
    } = parts;
    let n = messages.len();
    let lanes = info
        .iter()
        .map(|i| i.broad)
        .collect::<std::collections::HashSet<_>>()
        .len();
    let thirds = if lanes > 1 {
        topics::thirds(confidence)
    } else {
        vec![2; spans.len()]
    };
    let starts: Vec<usize> = spans.iter().map(|s| s.start).collect();
    let user_titles = corrections::segment_titles(&starts, messages, corrections);
    let mut by_segment = corrections::segment_corrections(&starts, messages, corrections);
    let mut segments: Vec<Segment> = spans
        .iter()
        .zip(info)
        .enumerate()
        .map(|(k, (&span, info))| {
            let first = &messages[span.start];
            let last = &messages[span.end - 1];
            let (title, title_source) = match user_titles.get(&k) {
                Some(title) => ((*title).to_owned(), TitleSource::User),
                None => (info.title.clone(), info.title_source),
            };
            Segment {
                span,
                first_post: first.id.clone(),
                last_post: last.id.clone(),
                first_at: first.at,
                last_at: last.at,
                title,
                title_source,
                broad: info.broad,
                specific: info.specific,
                confidence: confidence[k],
                third: thirds[k],
                provisional: span.start + p.block > n
                    && span.start > 0
                    && ((now - messages[n - 1].at) as f64 / 1000.0) < p.t_hi,
                split_by_user: pinned.get(span.start).copied().unwrap_or(false),
                topic_by_user: false,
                corrections: by_segment.remove(&k).unwrap_or_default(),
                analysed: info.clone(),
            }
        })
        .collect();

    // The user's topics (§5.2): into a topic of that name, or a new one.
    let mut specific_names = specific_names.to_vec();
    let mut parent = parent.to_vec();
    let mut made = vec![false; specific_names.len()];
    let mut choices: Vec<(usize, &LabelChoice)> =
        corrections::segment_labels(&starts, messages, corrections)
            .into_iter()
            .collect();
    choices.sort_by_key(|(k, _)| *k);
    for (k, choice) in choices {
        user_topic(
            &mut segments[k],
            choice,
            broad_names,
            &mut specific_names,
            &mut parent,
            &mut made,
        );
    }

    let topic_list = |names: &[TopicName],
                      id: fn(&Segment) -> usize,
                      parents: Option<&[usize]>,
                      made: &[bool]| {
        let count = segments
            .iter()
            .map(|s| id(s) + 1)
            .max()
            .unwrap_or(0)
            .max(names.len());
        let mut list: Vec<Topic> = (0..count)
            .map(|t| {
                let name = names.get(t).cloned().unwrap_or_default();
                Topic {
                    name: name.name,
                    keywords: name.keywords,
                    parent: parents.and_then(|parents| parents.get(t).copied()),
                    by_user: made.get(t).copied().unwrap_or(false),
                    ..Topic::default()
                }
            })
            .collect();
        for (k, segment) in segments.iter().enumerate() {
            let topic = &mut list[id(segment)];
            topic.segments.push(k);
            topic.messages += segment.span.len();
        }
        list
    };
    let broad = topic_list(broad_names, |s| s.broad, None, &[]);
    let specific = topic_list(&specific_names, |s| s.specific, Some(&parent), &made);

    let sizes: Vec<usize> = spans.iter().map(Span::len).collect();
    let pause_before: Vec<f64> = spans
        .iter()
        .enumerate()
        .map(|(k, span)| match k {
            0 => 0.0,
            _ => (messages[span.start].at - messages[span.start - 1].at) as f64 / 1000.0,
        })
        .collect();
    let specific_ids: Vec<usize> = segments.iter().map(|s| s.specific).collect();
    let episodes = topics::episodes(
        &specific_ids,
        &sizes,
        &pause_before,
        p.episode_gap,
        p.episode_pause,
    );

    let posts: Vec<PostId> = messages.iter().map(|m| m.id.clone()).collect();
    let index: HashMap<PostId, usize> = posts
        .iter()
        .enumerate()
        .map(|(i, id)| (id.clone(), i))
        .collect();
    let mut member: Vec<usize> = (0..n)
        .map(|i| corrections::segment_at(&starts, i))
        .collect();
    for (i, m) in messages.iter().enumerate() {
        if let Some(&root) = m.root.as_ref().and_then(|root| index.get(root)) {
            member[i] = member[root];
        }
    }
    ChatSense {
        level,
        params_version: Params::VERSION,
        posts,
        segments,
        broad,
        specific,
        episodes,
        labels: labels.cloned(),
        member,
        index,
    }
}

/// Puts a segment into the user's topic: the specific topic of that name (its broad topic
/// with it), else a new one, in the broad topic named by the choice's label (else the
/// segment's own). A choice without a topic moves it to the broad topic of that name.
fn user_topic(
    segment: &mut Segment,
    choice: &LabelChoice,
    broad_names: &[TopicName],
    specific_names: &mut Vec<TopicName>,
    parent: &mut Vec<usize>,
    made: &mut Vec<bool>,
) {
    let broad_named = broad_names
        .iter()
        .position(|t| !t.name.is_empty() && t.name == choice.label);
    match &choice.topic {
        Some(name) if !name.is_empty() => {
            match specific_names.iter().position(|t| t.name == *name) {
                Some(t) => {
                    segment.specific = t;
                    segment.broad = parent.get(t).copied().unwrap_or(segment.broad);
                }
                None => {
                    let t = specific_names.len().max(parent.len());
                    let broad = broad_named.unwrap_or(segment.broad);
                    specific_names.resize(t + 1, TopicName::default());
                    specific_names[t].name = name.clone();
                    parent.resize(t + 1, 0);
                    parent[t] = broad;
                    made.resize(t + 1, false);
                    made[t] = true;
                    segment.specific = t;
                    segment.broad = broad;
                }
            }
        }
        _ => {
            // Into the label (or broad topic): its first specific topic, else a new one named
            // after it.
            if let Some(broad) = broad_named.filter(|&b| b != segment.broad) {
                segment.broad = broad;
                segment.specific = match parent.iter().position(|&p| p == broad) {
                    Some(t) => t,
                    None => {
                        let t = specific_names.len().max(parent.len());
                        specific_names.resize(t + 1, TopicName::default());
                        specific_names[t].name = broad_names[broad].name.clone();
                        parent.resize(t + 1, 0);
                        parent[t] = broad;
                        made.resize(t + 1, false);
                        made[t] = true;
                        t
                    }
                };
            }
        }
    }
    segment.topic_by_user = true;
    // Set by the user: nothing to be unsure about.
    segment.third = 2;
}

/// The no-model analysis of `messages` (in chat order). `now` (ms) decides which segments are
/// still provisional.
pub fn analyse_words(
    messages: &[Message],
    corrections: &Corrections,
    params: &Params,
    now: i64,
) -> ChatSense {
    ChatModel::analyse(messages.to_vec(), corrections, params, now, None).1
}

/// The analysis of `messages` with their `vectors` (one row each) and `terms`.
pub fn analyse(
    messages: &[Message],
    terms: &[Vec<String>],
    vectors: &Rows,
    level: Level,
    corrections: &Corrections,
    params: &Params,
    now: i64,
) -> ChatSense {
    let model = ChatModel::full(
        messages.to_vec(),
        terms.to_vec(),
        vectors.clone(),
        None,
        level,
        corrections,
        None,
        params,
        None,
    );
    model.snapshot(corrections, now)
}

/// A segment's own text when it has fewer than `title_words` words, else its keyphrases.
pub(crate) fn generated_title(
    messages: &[Message],
    keyphrases: &[String],
    p: &Params,
) -> (String, TitleSource) {
    let words: usize = messages.iter().map(|m| text::word_count(&m.text)).sum();
    if words < p.title_words || keyphrases.is_empty() {
        let text = messages
            .iter()
            .map(|m| m.text.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        return (shorten(&text, 60), TitleSource::Text);
    }
    (keyphrases.join(" · "), TitleSource::Keyphrases)
}

/// `text` cut to `max` characters with "…".
fn shorten(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let cut: String = text.chars().take(max - 1).collect();
    format!("{}…", cut.trim_end())
}

#[cfg(test)]
#[path = "chat_tests.rs"]
mod tests;
