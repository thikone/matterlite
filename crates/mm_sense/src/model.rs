// SPDX-License-Identifier: AGPL-3.0-only

//! Keeping a chat's analysis current (MatterLite-Sense.md §11).
//!
//! A full analysis fits the vectors, finds every boundary, clusters the segments and titles
//! them. Between full analyses, [`ChatModel::update`] takes the chat's messages again and
//! changes only what new, edited or deleted messages touch: their vectors are folded into the
//! fitted space, the gaps around them are scored with the full analysis's statistics, and the
//! segments there get the nearest topic and a new title. Segments elsewhere keep their
//! boundaries, topics and titles, so dividers and lanes don't move while a conversation goes
//! on. After [`FULL_AFTER_MESSAGES`] changed messages or [`FULL_AFTER_SEGMENTS`] new segments
//! (half as many again in a small chat) a full analysis runs again, with its topics matched
//! to the old ones (§11.4).

use std::collections::{HashMap, HashSet};

use mm_model::PostId;

use crate::chat::{self, ChatSense, Level, Parts, SegmentInfo, TopicName, generated_title};
use crate::corrections::{self, Corrections};
use crate::keyphrases::{Corpus, keyphrases_in, name_words};
use crate::labels::{LabelSet, Labeller};
use crate::message::Message;
use crate::segment::{self, Params, Stats};
use crate::stored::StoredChat;
use crate::text;
use crate::topics::{self, Span};
use crate::vectors::{self, LexicalModel, Rows};

/// Changed messages since the last full analysis after which the next update runs one.
pub const FULL_AFTER_MESSAGES: usize = 500;
/// New segments since the last full analysis after which the next update runs one; a
/// small chat runs one when it has half as many segments again.
pub const FULL_AFTER_SEGMENTS: usize = 50;

/// A segment's first and last post and what it keeps while they and its messages stay.
type Known = HashMap<PostId, (PostId, SegmentInfo)>;

/// Where a chat's message vectors come from (MatterLite-Sense.md §8).
#[derive(Clone, Debug)]
pub enum Source {
    /// TF-IDF/LSA fitted on the chat: no model.
    Words,
    /// The embedding model's vectors, one row per message in chat order.
    Embedded(Rows),
}

impl Source {
    pub fn level(&self) -> Level {
        match self {
            Source::Words => Level::Words,
            Source::Embedded(_) => Level::Embedding,
        }
    }
}

/// A language model's segmentation of a chat, by post so it stays with its messages
/// (MatterLite-Sense.md §8, "+ language model for segments"): it covers the messages up to
/// `covered_to`, where its starts take the place of the automatic boundaries; titles by
/// first post; and, once grouped, each segment's broad topic and topic with their names.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LlmSegments {
    pub covered_to: Option<PostId>,
    pub starts: HashSet<PostId>,
    pub titles: HashMap<PostId, String>,
    pub topics: Option<LlmTopics>,
}

/// The model's grouping: per segment's first post, its broad topic and topic.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LlmTopics {
    pub of: HashMap<PostId, (usize, usize)>,
    pub broad_names: Vec<String>,
    pub specific_names: Vec<String>,
}

/// A new segment's specific topic when its label has none yet: [`ChatModel::refresh`] makes
/// one.
const NEW_TOPIC: usize = usize::MAX;

/// One chat's analysis state between full analyses.
pub struct ChatModel {
    level: Level,
    params: Params,
    messages: Vec<Message>,
    terms: Vec<Vec<String>>,
    weights: Vec<f64>,
    vectors: Rows,
    /// The no-model fit, which gives new messages vectors.
    lexical: Option<LexicalModel>,
    /// The chat's label set (MatterLite-Sense.md §7), and the labeller fitted to it, which
    /// labels new segments.
    labels: Option<LabelSet>,
    labeller: Option<Labeller>,
    /// A language model's labels, by segment's first post (MatterLite-Sense.md §8): they
    /// take the place of the labeller's.
    llm_labels: HashMap<PostId, usize>,
    /// A language model's segmentation, over the automatic boundaries it covers.
    llm_segments: Option<LlmSegments>,
    stats: Stats,
    /// Boundaries before the user's corrections.
    automatic: Vec<bool>,
    names: HashSet<String>,
    corpus: Corpus,
    mean: Vec<f64>,
    /// Specific topics' centroids (centred vectors), by topic number.
    centroids: Vec<Option<Vec<f64>>>,
    /// The broad topic of each specific one.
    parent: Vec<usize>,
    broad_names: Vec<TopicName>,
    specific_names: Vec<TopicName>,
    spans: Vec<Span>,
    info: Vec<SegmentInfo>,
    pinned: Vec<bool>,
    since_full: usize,
    segments_at_full: usize,
}

impl ChatModel {
    /// A full no-model analysis; with `previous`, its topics keep the previous numbers.
    pub fn analyse(
        messages: Vec<Message>,
        corrections: &Corrections,
        params: &Params,
        now: i64,
        previous: Option<&ChatSense>,
    ) -> (ChatModel, ChatSense) {
        Self::analyse_labelled(messages, corrections, None, params, now, previous)
    }

    /// [`ChatModel::analyse`] of a chat with the label set `labels`.
    pub fn analyse_labelled(
        messages: Vec<Message>,
        corrections: &Corrections,
        labels: Option<&LabelSet>,
        params: &Params,
        now: i64,
        previous: Option<&ChatSense>,
    ) -> (ChatModel, ChatSense) {
        Self::analyse_with(
            messages,
            Source::Words,
            corrections,
            labels,
            params,
            now,
            previous,
        )
    }

    /// A full analysis with the vectors of `source` (the level follows from it).
    pub fn analyse_with(
        messages: Vec<Message>,
        source: Source,
        corrections: &Corrections,
        labels: Option<&LabelSet>,
        params: &Params,
        now: i64,
        previous: Option<&ChatSense>,
    ) -> (ChatModel, ChatSense) {
        let terms: Vec<Vec<String>> = messages.iter().map(|m| text::terms(&m.text)).collect();
        let level = source.level();
        let (vectors, lexical) = match source {
            Source::Words => {
                let (vectors, lexical) = vectors::fit_lexical(&terms, params.lexical_dims);
                (vectors, Some(lexical))
            }
            Source::Embedded(rows) => (rows, None),
        };
        let model = Self::full(
            messages,
            terms,
            vectors,
            lexical,
            level,
            corrections,
            labels.cloned(),
            params,
            previous,
        );
        let sense = model.snapshot(corrections, now);
        (model, sense)
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn full(
        messages: Vec<Message>,
        terms: Vec<Vec<String>>,
        vectors: Rows,
        lexical: Option<LexicalModel>,
        level: Level,
        corrections: &Corrections,
        labels: Option<LabelSet>,
        params: &Params,
        previous: Option<&ChatSense>,
    ) -> ChatModel {
        let p = params.clone();
        let weights = segment::weights(&messages, &p);
        let (automatic, stats) = segment::segment_and_stats(&vectors, &messages, &p);
        let (bounds, pinned) =
            corrections::apply_boundaries(&automatic, &messages, corrections, p.min_gap);
        let spans = topics::spans(&bounds);
        let mean = topics::weighted_mean(&vectors, &weights);
        let names = name_words(messages.iter().map(|m| m.user.as_str()));
        let corpus = Corpus::of(&terms, &names);

        let titles = keyphrases_in(
            &spans.iter().map(|&s| vec![s]).collect::<Vec<_>>(),
            &terms,
            &names,
            &corpus,
            spans.len(),
            4,
            15,
        );
        let info = spans
            .iter()
            .zip(&titles)
            .map(|(span, keyphrases)| {
                let (title, title_source) =
                    generated_title(&messages[span.start..span.end], keyphrases, &p);
                SegmentInfo {
                    title,
                    title_source,
                    broad: 0,
                    specific: 0,
                }
            })
            .collect();
        let segments_at_full = spans.len();
        let mut model = ChatModel {
            level,
            params: p,
            messages,
            terms,
            weights,
            vectors,
            lexical,
            labels,
            labeller: None,
            llm_labels: HashMap::new(),
            llm_segments: None,
            stats,
            automatic,
            names,
            corpus,
            mean,
            centroids: Vec::new(),
            parent: Vec::new(),
            broad_names: Vec::new(),
            specific_names: Vec::new(),
            spans,
            info,
            pinned,
            since_full: 0,
            segments_at_full,
        };
        model.assign_topics(previous);
        model
    }

    /// The segments' topics, from scratch: with a label set each segment's label is its
    /// broad topic and specific topics are discovered inside each label, else one Ward tree
    /// gives both (MatterLite-Sense.md §9.4). With `previous`, topics keep its numbers. Also
    /// the topics' centroids and names; the segments' titles stay.
    fn assign_topics(&mut self, previous: Option<&ChatSense>) {
        let p = &self.params;
        let spans = &self.spans;
        let centred: Vec<Vec<f64>> = spans
            .iter()
            .map(|&s| topics::centred_vector(s, &self.vectors, &self.weights, &self.mean))
            .collect();
        let (mut broad, mut specific, labeller) = match &self.labels {
            Some(set) => {
                let docs: Vec<Vec<String>> = spans
                    .iter()
                    .map(|s| self.terms[s.start..s.end].concat())
                    .collect();
                let (labeller, labelled) = Labeller::fit(&docs, set, true);
                let broad: Vec<usize> = spans
                    .iter()
                    .zip(&labelled)
                    .map(|(s, l)| {
                        self.llm_labels
                            .get(&self.messages[s.start].id)
                            .copied()
                            .filter(|&k| k < set.len())
                            .unwrap_or(l.label)
                    })
                    .collect();
                let (specific, _) =
                    topics::label_topics(spans, &centred, &broad, p.max_specific, p.min_messages);
                (broad, specific, Some(labeller))
            }
            None => match self.llm_segments.as_ref().and_then(|s| s.topics.as_ref()) {
                Some(grouped) => {
                    let (broad, specific) = self.grouped_topics(grouped, &centred);
                    (broad, specific, None)
                }
                None => {
                    let big = spans.iter().filter(|s| s.len() >= p.min_messages).count();
                    let (n_specific, n_broad) =
                        topics::topic_counts(big, p.max_specific, p.max_broad);
                    let (broad, specific) =
                        topics::topic_levels(spans, &centred, n_broad, n_specific, p.min_messages);
                    (broad, specific, None)
                }
            },
        };
        let grouped = self.labels.is_none()
            && self
                .llm_segments
                .as_ref()
                .is_some_and(|s| s.topics.is_some());
        // The model's topics are numbered by its grouping.
        if let Some(previous) = previous.filter(|_| !grouped) {
            let old = |of: fn(&chat::Segment) -> usize| -> Vec<Option<usize>> {
                self.messages
                    .iter()
                    .map(|m| {
                        previous
                            .segment_of(&m.id)
                            .map(|k| of(&previous.segments[k]))
                    })
                    .collect()
            };
            // By what the analysis gave, so a topic the user made gives no number away.
            remap(
                &mut specific,
                spans,
                &old(|s| s.analysed.specific),
                previous.specific.len(),
            );
            // Labels are numbered by the set, and discovered topics don't take their numbers
            // from labels.
            if self.labels.is_none() && previous.labels.is_none() {
                remap(
                    &mut broad,
                    spans,
                    &old(|s| s.analysed.broad),
                    previous.broad.len(),
                );
            }
        }

        // Centroids from the big segments; a topic of small ones only (a label's) from those.
        let count = specific.iter().map(|t| t + 1).max().unwrap_or(0);
        let mut parent = vec![0; count];
        let mut sums: Vec<Option<Vec<f64>>> = vec![None; count];
        let mut small: Vec<Option<Vec<f64>>> = vec![None; count];
        for (k, span) in spans.iter().enumerate() {
            parent[specific[k]] = broad[k];
            let into = if span.len() >= p.min_messages {
                &mut sums
            } else {
                &mut small
            };
            let sum = into[specific[k]].get_or_insert_with(|| vec![0.0; self.vectors.dim]);
            sum.iter_mut().zip(&centred[k]).for_each(|(s, x)| *s += x);
        }
        self.centroids = sums
            .into_iter()
            .zip(small)
            .map(|(big, small)| big.or(small).map(unit))
            .collect();
        self.parent = parent;
        self.labeller = labeller;
        // Broad names use three of five keyphrases, specific names all four (`analysis.py`).
        let named = |names: &[String]| -> Vec<TopicName> {
            names
                .iter()
                .map(|name| TopicName {
                    name: name.clone(),
                    keywords: Vec::new(),
                })
                .collect()
        };
        let grouping = self
            .llm_segments
            .as_ref()
            .and_then(|s| s.topics.as_ref())
            .filter(|_| self.labels.is_none());
        self.broad_names = match (&self.labels, grouping) {
            (Some(set), _) => named(
                &set.labels
                    .iter()
                    .map(|l| l.name.clone())
                    .collect::<Vec<_>>(),
            ),
            (None, Some(grouped)) => named(&grouped.broad_names),
            (None, None) => self.topic_names(&broad, 5, 3),
        };
        self.specific_names = match grouping {
            Some(grouped) => named(&grouped.specific_names),
            None => self.topic_names(&specific, 4, 4),
        };
        for (info, (&b, &s)) in self.info.iter_mut().zip(broad.iter().zip(&specific)) {
            info.broad = b;
            info.specific = s;
        }
    }

    /// Names of the topics `ids` gives the segments: the keyphrases of their segments
    /// together, `named` of the `top` best.
    fn topic_names(&self, ids: &[usize], top: usize, named: usize) -> Vec<TopicName> {
        let count = ids.iter().map(|t| t + 1).max().unwrap_or(0);
        let docs: Vec<Vec<Span>> = (0..count)
            .map(|t| {
                (0..self.spans.len())
                    .filter(|&k| ids[k] == t)
                    .map(|k| self.spans[k])
                    .collect()
            })
            .collect();
        let used = docs.iter().filter(|d| !d.is_empty()).count();
        keyphrases_in(&docs, &self.terms, &self.names, &self.corpus, used, top, 15)
            .into_iter()
            .map(|keywords| TopicName {
                name: keywords[..keywords.len().min(named)].join(" · "),
                keywords,
            })
            .collect()
    }

    /// The analysis with the chat's label set changed to `labels` (none: discovered topics).
    /// Segments and titles stay; only topics are assigned again (MatterLite-Sense.md §7,
    /// "Saving relabels the chat").
    pub fn relabel(
        &mut self,
        labels: Option<LabelSet>,
        corrections: &Corrections,
        now: i64,
    ) -> ChatSense {
        let previous = self.snapshot(corrections, now);
        self.labels = labels;
        self.assign_topics(Some(&previous));
        self.snapshot(corrections, now)
    }

    /// Which method produced it.
    pub fn level(&self) -> Level {
        self.level
    }

    /// Topics from the model's grouping: segments it grouped keep theirs; the others (past
    /// what it covers, or split since) join the nearest of its topics.
    fn grouped_topics(
        &self,
        grouped: &LlmTopics,
        centred: &[Vec<f64>],
    ) -> (Vec<usize>, Vec<usize>) {
        let n = self.spans.len();
        let mut specific: Vec<Option<usize>> = self
            .spans
            .iter()
            .map(|s| grouped.of.get(&self.messages[s.start].id).map(|&(_, t)| t))
            .collect();
        let topics = grouped.specific_names.len();
        let mut parent = vec![0; topics];
        for (b, t) in grouped.of.values() {
            if *t < topics {
                parent[*t] = *b;
            }
        }
        let dim = self.vectors.dim;
        let mut sums = vec![vec![0.0; dim]; topics];
        for (k, t) in specific.iter().enumerate() {
            if let Some(t) = t.filter(|&t| t < topics) {
                sums[t]
                    .iter_mut()
                    .zip(&centred[k])
                    .for_each(|(s, x)| *s += x);
            }
        }
        let centroids: Vec<Option<Vec<f64>>> = sums
            .into_iter()
            .map(|s| (s.iter().any(|x| *x != 0.0)).then(|| unit(s)))
            .collect();
        for k in 0..n {
            if specific[k].is_none_or(|t| t >= topics) {
                specific[k] = Some(topics::nearest(&centred[k], &centroids).unwrap_or(0));
            }
        }
        let specific: Vec<usize> = specific.into_iter().map(|t| t.unwrap_or(0)).collect();
        let broad = specific
            .iter()
            .map(|&t| parent.get(t).copied().unwrap_or(0))
            .collect();
        (broad, specific)
    }

    /// The automatic boundaries with the model's segmentation over the messages it covers.
    fn effective_automatic(&self) -> Vec<bool> {
        let mut bounds = self.automatic.clone();
        let Some(seg) = &self.llm_segments else {
            return bounds;
        };
        let covered = seg
            .covered_to
            .as_ref()
            .and_then(|id| self.messages.iter().position(|m| m.id == *id));
        if let Some(c) = covered {
            for (i, b) in bounds.iter_mut().enumerate().take(c + 1) {
                *b = seg.starts.contains(&self.messages[i].id);
            }
        }
        if let Some(first) = bounds.first_mut() {
            *first = true;
        }
        bounds
    }

    /// The model's title of the segment `span`, when it starts where the model's does.
    fn llm_title(&self, span: Span) -> Option<String> {
        let seg = self.llm_segments.as_ref()?;
        seg.titles
            .get(&self.messages[span.start].id)
            .filter(|t| !t.is_empty())
            .cloned()
    }

    /// Takes a language model's segmentation (none: the automatic boundaries alone), and
    /// the result when that changed it: boundaries, titles and topics again; the vectors
    /// stay.
    pub fn set_llm_segments(
        &mut self,
        segments: Option<LlmSegments>,
        corrections: &Corrections,
        now: i64,
    ) -> Option<ChatSense> {
        if segments == self.llm_segments {
            return None;
        }
        let previous = self.snapshot(corrections, now);
        let grouped = |s: &Option<LlmSegments>| s.as_ref().is_some_and(|s| s.topics.is_some());
        // Topics numbered by the model's grouping give no numbers to discovered ones, nor
        // take theirs.
        let renumber = grouped(&self.llm_segments) || grouped(&segments);
        self.llm_segments = segments;
        let (bounds, pinned) = corrections::apply_boundaries(
            &self.effective_automatic(),
            &self.messages,
            corrections,
            self.params.min_gap,
        );
        let spans = topics::spans(&bounds);
        let titles = keyphrases_in(
            &spans.iter().map(|&s| vec![s]).collect::<Vec<_>>(),
            &self.terms,
            &self.names,
            &self.corpus,
            spans.len(),
            4,
            15,
        );
        self.info = spans
            .iter()
            .zip(&titles)
            .map(|(&span, keyphrases)| {
                let (title, title_source) = match self.llm_title(span) {
                    Some(title) => (title, chat::TitleSource::Llm),
                    None => generated_title(
                        &self.messages[span.start..span.end],
                        keyphrases,
                        &self.params,
                    ),
                };
                SegmentInfo {
                    title,
                    title_source,
                    broad: 0,
                    specific: 0,
                }
            })
            .collect();
        self.spans = spans;
        self.pinned = pinned;
        self.assign_topics((!renumber).then_some(&previous));
        Some(self.snapshot(corrections, now))
    }

    /// Takes a language model's labels (by segment's first post; empty: none), and the
    /// result when that changed the topics.
    pub fn set_llm_labels(
        &mut self,
        labels: HashMap<PostId, usize>,
        corrections: &Corrections,
        now: i64,
    ) -> Option<ChatSense> {
        if labels == self.llm_labels {
            return None;
        }
        let previous = self.snapshot(corrections, now);
        self.llm_labels = labels;
        self.labels.as_ref()?;
        self.assign_topics(Some(&previous));
        Some(self.snapshot(corrections, now))
    }

    /// The chat's label set.
    pub fn labels(&self) -> Option<&LabelSet> {
        self.labels.as_ref()
    }

    /// The model of a chat whose last result was `stored`, without a full analysis: the
    /// vectors are fitted again, the stored boundaries, topics and titles are kept, and only
    /// what changed since (new, edited or deleted messages) is analysed. A different
    /// parameter version, or too many changes, runs a full analysis.
    pub fn restore(
        stored: &StoredChat,
        messages: Vec<Message>,
        corrections: &Corrections,
        params: &Params,
        now: i64,
    ) -> (ChatModel, ChatSense) {
        Self::restore_labelled(stored, messages, corrections, None, params, now)
    }

    /// [`ChatModel::restore`] of a chat with the label set `labels`; a result stored with
    /// other labels is analysed again.
    pub fn restore_labelled(
        stored: &StoredChat,
        messages: Vec<Message>,
        corrections: &Corrections,
        labels: Option<&LabelSet>,
        params: &Params,
        now: i64,
    ) -> (ChatModel, ChatSense) {
        Self::restore_with(
            stored,
            messages,
            Source::Words,
            corrections,
            labels,
            params,
            now,
        )
    }

    /// [`ChatModel::restore_labelled`] with the vectors of `source`; a result stored at
    /// another level is analysed again.
    pub fn restore_with(
        stored: &StoredChat,
        messages: Vec<Message>,
        source: Source,
        corrections: &Corrections,
        labels: Option<&LabelSet>,
        params: &Params,
        now: i64,
    ) -> (ChatModel, ChatSense) {
        let previous = stored.snapshot(&messages, corrections, labels, params, now);
        let terms: Vec<Vec<String>> = messages.iter().map(|m| text::terms(&m.text)).collect();
        let index: HashMap<&PostId, usize> = messages
            .iter()
            .enumerate()
            .map(|(i, m)| (&m.id, i))
            .collect();
        let analysed_to = stored
            .segments
            .last()
            .and_then(|s| index.get(&s.last_post))
            .map_or(0, |&i| i + 1);
        let new = messages.len().saturating_sub(analysed_to);
        let level = source.level();
        if stored.params_version != Params::VERSION
            || stored.level != level
            || stored.segments.is_empty()
            || stored.since_full + new >= FULL_AFTER_MESSAGES
            || !stored.labelled_by(labels)
        {
            return Self::analyse_with(
                messages,
                source,
                corrections,
                labels,
                params,
                now,
                Some(&previous),
            );
        }

        let (vectors, lexical) = match source {
            Source::Words => {
                let (vectors, lexical) = vectors::fit_lexical(&terms, params.lexical_dims);
                (vectors, Some(lexical))
            }
            Source::Embedded(rows) => (rows, None),
        };
        let n = messages.len();
        let p = params.clone();
        let weights = segment::weights(&messages, &p);
        let (_, stats) = segment::scores_and_stats(&vectors, &messages, &p);
        let names = name_words(messages.iter().map(|m| m.user.as_str()));
        let corpus = Corpus::of(&terms, &names);
        let mean = topics::weighted_mean(&vectors, &weights);

        // Boundaries and what each stored segment keeps; the stretches that differ are dirty.
        let mut automatic = vec![false; n];
        let mut dirty: Vec<usize> = (analysed_to..n).collect();
        let mut known = Known::new();
        for (k, s) in stored.segments.iter().enumerate() {
            let Some(&i) = index.get(&s.first_post) else {
                dirty.push(
                    messages
                        .partition_point(|m| m.at < s.first_at)
                        .min(n.saturating_sub(1)),
                );
                continue;
            };
            automatic[i] = !corrections.starts.contains(&s.first_post);
            let end = match stored.segments.get(k + 1) {
                Some(next) => index.get(&next.first_post).copied(),
                None => Some(analysed_to),
            };
            if end.is_none_or(|end| end < i || end - i != s.messages) {
                dirty.extend(i..end.filter(|&e| e > i).unwrap_or(i + 1));
            }
            if s.title_source != chat::TitleSource::User {
                known.insert(
                    s.first_post.clone(),
                    (
                        s.last_post.clone(),
                        SegmentInfo {
                            title: s.title.clone(),
                            title_source: s.title_source,
                            broad: s.broad,
                            specific: s.specific,
                        },
                    ),
                );
            }
        }
        if let Some(first) = automatic.first_mut() {
            *first = true;
        }
        let names_of = |topics: &[crate::stored::StoredTopic]| -> Vec<TopicName> {
            let count = topics.iter().map(|t| t.idx + 1).max().unwrap_or(0);
            let mut out = vec![TopicName::default(); count];
            for t in topics {
                out[t.idx].name = t.name.clone();
            }
            out
        };
        let mut parent = vec![0; stored.specific.iter().map(|t| t.idx + 1).max().unwrap_or(0)];
        for t in &stored.specific {
            parent[t.idx] = t.parent.unwrap_or(0);
        }
        let mut model = ChatModel {
            level,
            params: p,
            messages,
            terms,
            weights,
            vectors,
            lexical,
            labels: labels.cloned(),
            labeller: None,
            llm_labels: HashMap::new(),
            llm_segments: None,
            stats,
            automatic,
            names,
            corpus,
            mean,
            centroids: Vec::new(),
            parent,
            broad_names: names_of(&stored.broad),
            specific_names: names_of(&stored.specific),
            spans: Vec::new(),
            info: Vec::new(),
            pinned: Vec::new(),
            since_full: stored.since_full + new,
            segments_at_full: stored.segments_at_full,
        };
        // Centroids from the stored topics of the unchanged segments.
        let (bounds, _) = corrections::apply_boundaries(
            &model.automatic,
            &model.messages,
            corrections,
            model.params.min_gap,
        );
        let mut sums: Vec<Option<Vec<f64>>> = vec![None; model.parent.len()];
        let restored = topics::spans(&bounds);
        // The labeller for new segments, fitted to the segments as they are.
        if let Some(set) = labels {
            let docs: Vec<Vec<String>> = restored
                .iter()
                .map(|s| model.terms[s.start..s.end].concat())
                .collect();
            model.labeller = Some(Labeller::fit(&docs, set, true).0);
        }
        for span in restored {
            let first = &model.messages[span.start].id;
            if let Some((_, info)) = known.get(first)
                && span.len() >= model.params.min_messages
                && info.specific < sums.len()
            {
                let v = topics::centred_vector(span, &model.vectors, &model.weights, &model.mean);
                let sum = sums[info.specific].get_or_insert_with(|| vec![0.0; v.len()]);
                sum.iter_mut().zip(&v).for_each(|(s, x)| *s += x);
            }
        }
        model.centroids = sums.into_iter().map(|c| c.map(unit)).collect();
        dirty.sort_unstable();
        dirty.dedup();
        model.refresh(&dirty, corrections, &known);
        let sense = model.snapshot(corrections, now);
        (model, sense)
    }

    /// The analysis after the chat's messages became `messages` (all of them, in chat order)
    /// or the corrections changed, without a model.
    pub fn update(
        &mut self,
        messages: Vec<Message>,
        corrections: &Corrections,
        now: i64,
    ) -> ChatSense {
        self.update_with(messages, Source::Words, corrections, now)
    }

    /// [`ChatModel::update`] with the vectors of `source` (all messages' rows, in chat order):
    /// new and changed messages take their rows from it. Another level than this model's
    /// analyses again from scratch.
    pub fn update_with(
        &mut self,
        messages: Vec<Message>,
        source: Source,
        corrections: &Corrections,
        now: i64,
    ) -> ChatSense {
        let changes = diff(&self.messages, &messages);
        let names = name_words(messages.iter().map(|m| m.user.as_str()));
        let unusable = source.level() != self.level
            || (matches!(source, Source::Words) && self.lexical.is_none());
        if unusable || self.since_full + changes.added >= FULL_AFTER_MESSAGES || names != self.names
        {
            let previous = self.snapshot(corrections, now);
            return self.again(messages, source, corrections, now, previous);
        }
        let lexical = self.lexical.take();
        let known: Known = self
            .spans
            .iter()
            .zip(&self.info)
            .map(|(span, info)| {
                (
                    self.messages[span.start].id.clone(),
                    (self.messages[span.end - 1].id.clone(), info.clone()),
                )
            })
            .collect();
        let n = messages.len();
        let dim = self.vectors.dim;
        let mut terms = Vec::with_capacity(n);
        let mut vectors = Rows::new(dim);
        let mut automatic = vec![false; n];
        for (j, m) in messages.iter().enumerate() {
            match changes.kept[j] {
                Some(i) => {
                    terms.push(std::mem::take(&mut self.terms[i]));
                    vectors.push(self.vectors.row(i));
                    automatic[j] = self.automatic[i];
                }
                None => {
                    let t = text::terms(&m.text);
                    self.corpus.add(&t, &names);
                    match (&source, &lexical) {
                        (Source::Embedded(rows), _) => vectors.push(rows.row(j)),
                        (Source::Words, Some(lexical)) => vectors.push(&lexical.fold(&t)),
                        (Source::Words, None) => unreachable!("checked above"),
                    }
                    terms.push(t);
                }
            }
        }
        for &i in &changes.gone {
            self.corpus.remove(&self.terms[i], &names);
        }
        if let Some(first) = automatic.first_mut() {
            *first = true;
        }
        self.lexical = lexical;
        self.weights = segment::weights(&messages, &self.params);
        self.messages = messages;
        self.terms = terms;
        self.vectors = vectors;
        self.automatic = automatic;
        self.since_full += changes.added;
        self.refresh(&changes.dirty, corrections, &known);
        let sense = self.snapshot(corrections, now);
        let growth = FULL_AFTER_SEGMENTS.min((self.segments_at_full / 2).max(2));
        if self.spans.len() >= self.segments_at_full + growth {
            let messages = self.messages.clone();
            let source = match self.level {
                Level::Words => Source::Words,
                Level::Embedding => Source::Embedded(self.vectors.clone()),
            };
            return self.again(messages, source, corrections, now, sense);
        }
        sense
    }

    /// A full analysis in place of this one, keeping the topic numbers of `previous`.
    fn again(
        &mut self,
        messages: Vec<Message>,
        source: Source,
        corrections: &Corrections,
        now: i64,
        previous: ChatSense,
    ) -> ChatSense {
        let (model, sense) = Self::analyse_with(
            messages,
            source,
            corrections,
            self.labels.as_ref(),
            &self.params,
            now,
            Some(&previous),
        );
        // The model's labels and segmentation stay with their posts.
        let llm_labels = std::mem::take(&mut self.llm_labels);
        let llm_segments = self.llm_segments.take();
        *self = model;
        let mut sense = sense;
        if llm_segments.is_some()
            && let Some(again) = self.set_llm_segments(llm_segments, corrections, now)
        {
            sense = again;
        }
        if llm_labels.is_empty() {
            return sense;
        }
        self.set_llm_labels(llm_labels, corrections, now)
            .unwrap_or(sense)
    }

    /// Boundaries again around the `dirty` messages, then the segments: unchanged ones keep
    /// what `known` has for them, the others get the nearest topic and a title.
    fn refresh(&mut self, dirty: &[usize], corrections: &Corrections, known: &Known) {
        let p = &self.params;
        let n = self.messages.len();
        let reach = p.block + p.smooth + p.min_gap + 1;
        let mut regions: Vec<(usize, usize)> = Vec::new();
        for &d in dirty {
            let (a, b) = (d.saturating_sub(reach), (d + reach + 1).min(n));
            match regions.last_mut() {
                Some(last) if a <= last.1 => last.1 = last.1.max(b),
                _ => regions.push((a, b)),
            }
        }
        for (a, b) in regions {
            segment::rescore(
                &self.vectors,
                &self.messages,
                p,
                &self.stats,
                &mut self.automatic,
                a,
                b,
            );
        }
        let (bounds, pinned) = corrections::apply_boundaries(
            &self.effective_automatic(),
            &self.messages,
            corrections,
            p.min_gap,
        );
        let spans = topics::spans(&bounds);
        let mut changed = vec![false; n];
        dirty
            .iter()
            .filter(|&&d| d < n)
            .for_each(|&d| changed[d] = true);
        let info = spans
            .iter()
            .map(|&span| {
                let first = &self.messages[span.start].id;
                let last = &self.messages[span.end - 1].id;
                match known.get(first) {
                    Some((known_last, info))
                        if known_last == last && !changed[span.start..span.end].contains(&true) =>
                    {
                        info.clone()
                    }
                    _ => self.segment_info(span),
                }
            })
            .collect::<Vec<_>>();
        self.spans = spans;
        self.info = info;
        self.pinned = pinned;
        // A label without a topic yet gets one, named after it.
        let mut made: HashMap<usize, usize> = HashMap::new();
        for k in 0..self.spans.len() {
            if self.info[k].specific != NEW_TOPIC {
                continue;
            }
            let label = self.info[k].broad;
            let t = *made.entry(label).or_insert_with(|| {
                let t = self.parent.len().max(self.specific_names.len());
                let v =
                    topics::centred_vector(self.spans[k], &self.vectors, &self.weights, &self.mean);
                self.parent.resize(t + 1, 0);
                self.parent[t] = label;
                self.centroids.resize(t + 1, None);
                self.centroids[t] = Some(v);
                self.specific_names.resize(t + 1, TopicName::default());
                self.specific_names[t].name = self
                    .broad_names
                    .get(label)
                    .map(|n| n.name.clone())
                    .unwrap_or_default();
                t
            });
            self.info[k].specific = t;
        }
    }

    /// A new or changed segment's topic (the nearest centroid; with a label set, its label
    /// and the nearest topic of that label) and title.
    fn segment_info(&self, span: Span) -> SegmentInfo {
        let v = topics::centred_vector(span, &self.vectors, &self.weights, &self.mean);
        let (broad, specific) = match &self.labeller {
            Some(labeller) => {
                let label = match self.llm_labels.get(&self.messages[span.start].id) {
                    Some(&label) => label,
                    None => {
                        labeller
                            .label(self.terms[span.start..span.end].iter().flatten())
                            .label
                    }
                };
                let nearest = self
                    .centroids
                    .iter()
                    .enumerate()
                    .filter(|&(t, _)| self.parent.get(t) == Some(&label))
                    .filter_map(|(t, c)| {
                        c.as_ref()
                            .map(|c| (t, c.iter().zip(&v).map(|(a, b)| a * b).sum::<f64>()))
                    })
                    .max_by(|a, b| a.1.total_cmp(&b.1))
                    .map(|(t, _)| t);
                (label, nearest.unwrap_or(NEW_TOPIC))
            }
            None => {
                let specific = topics::nearest(&v, &self.centroids).unwrap_or(0);
                (self.parent.get(specific).copied().unwrap_or(0), specific)
            }
        };
        let keyphrases = keyphrases_in(
            &[vec![span]],
            &self.terms,
            &self.names,
            &self.corpus,
            self.spans.len().max(1),
            4,
            15,
        );
        let (title, title_source) = match self.llm_title(span) {
            Some(title) => (title, chat::TitleSource::Llm),
            None => generated_title(
                &self.messages[span.start..span.end],
                &keyphrases[0],
                &self.params,
            ),
        };
        SegmentInfo {
            title,
            title_source,
            broad,
            specific,
        }
    }

    /// The current result.
    pub fn snapshot(&self, corrections: &Corrections, now: i64) -> ChatSense {
        let broad: Vec<usize> = self.info.iter().map(|i| i.broad).collect();
        // With one lane there is nothing to be unsure between.
        let lanes = broad.iter().collect::<HashSet<_>>().len();
        let confidence = match &self.labeller {
            _ if lanes <= 1 => vec![1.0; self.spans.len()],
            // The margin of its label (MatterLite-Sense.md §4.4).
            Some(labeller) => self
                .spans
                .iter()
                .zip(&self.info)
                .map(|(s, info)| {
                    labeller.confidence(self.terms[s.start..s.end].iter().flatten(), info.broad)
                })
                .collect(),
            None => {
                let vectors = topics::segment_vectors(&self.spans, &self.vectors, &self.weights);
                topics::topic_confidence(&vectors, &broad)
            }
        };
        chat::build(Parts {
            level: self.level,
            params: &self.params,
            messages: &self.messages,
            spans: &self.spans,
            info: &self.info,
            confidence: &confidence,
            pinned: &self.pinned,
            broad_names: &self.broad_names,
            specific_names: &self.specific_names,
            parent: &self.parent,
            labels: self.labels.as_ref(),
            corrections,
            now,
        })
    }

    /// What the cache keeps of `sense` (this model's snapshot).
    pub fn stored(&self, sense: &ChatSense, updated_at: i64) -> StoredChat {
        StoredChat::of(sense, self.since_full, self.segments_at_full, updated_at)
    }

    /// Messages added or changed since the last full analysis.
    pub fn since_full(&self) -> usize {
        self.since_full
    }

    /// The messages analysed.
    pub fn messages(&self) -> &[Message] {
        &self.messages
    }
}

fn unit(mut v: Vec<f64>) -> Vec<f64> {
    let norm = v.iter().map(|x| x * x).sum::<f64>().sqrt().max(1e-12);
    v.iter_mut().for_each(|x| *x /= norm);
    v
}

/// Topic numbers of a new analysis (per segment) changed to the previous analysis's, by
/// message overlap. `old` has each message's previous topic.
fn remap(ids: &mut [usize], spans: &[Span], old: &[Option<usize>], old_count: usize) {
    let new: Vec<usize> = spans
        .iter()
        .zip(ids.iter())
        .flat_map(|(span, &t)| std::iter::repeat_n(t, span.len()))
        .collect();
    let map = topics::match_clusters(old, &new, old_count);
    ids.iter_mut().for_each(|t| *t = map[*t]);
}

/// How a chat's messages changed.
struct Changes {
    /// Per new message, its old index when it is unchanged.
    kept: Vec<Option<usize>>,
    /// Old messages removed or changed.
    gone: Vec<usize>,
    /// New indices where something changed: new or changed messages, and where removed ones
    /// were.
    dirty: Vec<usize>,
    /// New or changed messages.
    added: usize,
}

/// Old and new messages are both in `(at, id)` order.
fn diff(old: &[Message], new: &[Message]) -> Changes {
    let mut kept = vec![None; new.len()];
    let (mut gone, mut dirty, mut added) = (Vec::new(), Vec::new(), 0);
    let (mut i, mut j) = (0, 0);
    while i < old.len() || j < new.len() {
        let order = match (old.get(i), new.get(j)) {
            (Some(a), Some(b)) => (a.at, &a.id).cmp(&(b.at, &b.id)),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, _) => std::cmp::Ordering::Greater,
        };
        match order {
            std::cmp::Ordering::Equal => {
                if old[i].text == new[j].text && old[i].root == new[j].root {
                    kept[j] = Some(i);
                } else {
                    gone.push(i);
                    dirty.push(j);
                    added += 1;
                }
                i += 1;
                j += 1;
            }
            std::cmp::Ordering::Less => {
                gone.push(i);
                dirty.push(j.min(new.len().saturating_sub(1)));
                i += 1;
            }
            std::cmp::Ordering::Greater => {
                dirty.push(j);
                added += 1;
                j += 1;
            }
        }
    }
    dirty.dedup();
    Changes {
        kept,
        gone,
        dirty,
        added,
    }
}

#[cfg(test)]
#[path = "model_tests.rs"]
mod tests;
