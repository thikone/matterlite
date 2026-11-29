// SPDX-License-Identifier: AGPL-3.0-only

//! One chat's analysis as the UI sees it (MatterLite-Sense.md §3, §9): segments, topics,
//! episodes, titles and confidence, with the user's corrections applied. [`ChatModel`]
//! computes and updates it; [`analyse`] runs it once.

use std::collections::HashMap;

use mm_model::PostId;

use crate::corrections::{self, Corrections};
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
}

impl TitleSource {
    pub fn as_str(self) -> &'static str {
        match self {
            TitleSource::Keyphrases => "keyphrases",
            TitleSource::Text => "text",
            TitleSource::User => "user",
        }
    }

    pub fn parse(text: &str) -> Option<TitleSource> {
        match text {
            "keyphrases" => Some(TitleSource::Keyphrases),
            "text" => Some(TitleSource::Text),
            "user" => Some(TitleSource::User),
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

/// What a segment keeps while its messages don't change.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SegmentInfo {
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
    let segments: Vec<Segment> = spans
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
            }
        })
        .collect();

    let topic_list = |names: &[TopicName], id: fn(&Segment) -> usize, parents: Option<&[usize]>| {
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
    let broad = topic_list(broad_names, |s| s.broad, None);
    let specific = topic_list(specific_names, |s| s.specific, Some(parent));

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
        member,
        index,
    }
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
