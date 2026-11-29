// SPDX-License-Identifier: AGPL-3.0-only

//! Running the stages for one chat (`sense/analysis.py`, `analyse`; MatterLite-Sense.md §9):
//! segments, topics, episodes, titles and confidence, with the user's corrections applied.

use std::collections::HashMap;

use mm_model::PostId;

use crate::corrections::{self, Corrections};
use crate::keyphrases::{self, name_words};
use crate::message::Message;
use crate::segment::{self, Params};
use crate::text;
use crate::topics::{self, Episode, Span};
use crate::vectors::{self, Rows};

/// Which method produced a result (MatterLite-Sense.md §8).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    /// TF-IDF/LSA vectors and keyphrases.
    Words,
    /// Vectors from the bundled embedding model.
    Embedding,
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

/// A discovered topic.
#[derive(Clone, Debug, PartialEq)]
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
        self.broad.len() > 1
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
    let terms: Vec<Vec<String>> = messages.iter().map(|m| text::terms(&m.text)).collect();
    let vectors = vectors::lexical(&terms, params.lexical_dims);
    analyse(
        messages,
        &terms,
        &vectors,
        Level::Words,
        corrections,
        params,
        now,
    )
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
    let p = params;
    let weights = segment::weights(messages, p);
    let automatic = segment::segment(vectors, messages, p);
    let (bounds, pinned) =
        corrections::apply_boundaries(&automatic, messages, corrections, p.min_gap);
    let spans = topics::spans(&bounds);

    let big = spans.iter().filter(|s| s.len() >= p.min_messages).count();
    let (n_specific, n_broad) = topics::topic_counts(big, p.max_specific, p.max_broad);
    let centred = topics::centred_vectors(&spans, vectors, &weights);
    let (broad, specific) =
        topics::topic_levels(&spans, &centred, n_broad, n_specific, p.min_messages);
    let sizes: Vec<usize> = spans.iter().map(Span::len).collect();
    let pause_before: Vec<f64> = spans
        .iter()
        .enumerate()
        .map(|(k, span)| match k {
            0 => 0.0,
            _ => (messages[span.start].at - messages[span.start - 1].at) as f64 / 1000.0,
        })
        .collect();
    let episodes = topics::episodes(
        &specific,
        &sizes,
        &pause_before,
        p.episode_gap,
        p.episode_pause,
    );

    let segment_vectors = topics::segment_vectors(&spans, vectors, &weights);
    let confidence = if spans.len() > 1 {
        topics::topic_confidence(&segment_vectors, &broad)
    } else {
        vec![1.0; spans.len()]
    };
    let thirds = if spans.len() > 1 {
        topics::thirds(&confidence)
    } else {
        vec![2; spans.len()]
    };

    let names = name_words(messages.iter().map(|m| m.user.as_str()));
    let titles = keyphrases::keyphrases(
        &spans.iter().map(|&s| vec![s]).collect::<Vec<_>>(),
        terms,
        &names,
        4,
        15,
    );
    let starts: Vec<usize> = spans.iter().map(|s| s.start).collect();
    let user_titles = corrections::segment_titles(&starts, messages, corrections);

    // Broad names use three of five keyphrases, specific names all four (`analysis.py`).
    let topic_list = |ids: &[usize], top: usize, named: usize, parents: Option<&[usize]>| {
        let count = ids.iter().max().map_or(0, |m| m + 1);
        let members: Vec<Vec<usize>> = (0..count)
            .map(|t| (0..ids.len()).filter(|&k| ids[k] == t).collect())
            .collect();
        let docs: Vec<Vec<Span>> = members
            .iter()
            .map(|m| m.iter().map(|&k| spans[k]).collect())
            .collect();
        let words = keyphrases::keyphrases(&docs, terms, &names, top, 15);
        members
            .into_iter()
            .zip(words)
            .map(|(segments, keywords)| Topic {
                name: keywords[..keywords.len().min(named)].join(" · "),
                messages: segments.iter().map(|&k| sizes[k]).sum(),
                parent: parents.map(|parents| parents[segments[0]]),
                keywords,
                segments,
            })
            .collect::<Vec<Topic>>()
    };
    let broad_topics = topic_list(&broad, 5, 3, None);
    let specific_topics = topic_list(&specific, 4, 4, Some(&broad));

    let n = messages.len();
    let segments: Vec<Segment> = spans
        .iter()
        .enumerate()
        .map(|(k, &span)| {
            let first = &messages[span.start];
            let last = &messages[span.end - 1];
            let (title, title_source) = match user_titles.get(&k) {
                Some(title) => ((*title).to_owned(), TitleSource::User),
                None => generated_title(&messages[span.start..span.end], &titles[k], p),
            };
            Segment {
                span,
                first_post: first.id.clone(),
                last_post: last.id.clone(),
                first_at: first.at,
                last_at: last.at,
                title,
                title_source,
                broad: broad[k],
                specific: specific[k],
                confidence: confidence[k],
                third: thirds[k],
                provisional: span.start + p.block > n
                    && span.start > 0
                    && ((now - messages[n - 1].at) as f64 / 1000.0) < p.t_hi,
                split_by_user: pinned[span.start],
            }
        })
        .collect();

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
        broad: broad_topics,
        specific: specific_topics,
        episodes,
        member,
        index,
    }
}

/// A segment's own text when it has fewer than `title_words` words, else its keyphrases.
fn generated_title(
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
