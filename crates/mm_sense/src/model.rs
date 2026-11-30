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
        let terms: Vec<Vec<String>> = messages.iter().map(|m| text::terms(&m.text)).collect();
        let (vectors, lexical) = vectors::fit_lexical(&terms, params.lexical_dims);
        let model = Self::full(
            messages,
            terms,
            vectors,
            Some(lexical),
            Level::Words,
            corrections,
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
        params: &Params,
        previous: Option<&ChatSense>,
    ) -> ChatModel {
        let p = params.clone();
        let weights = segment::weights(&messages, &p);
        let (automatic, stats) = segment::segment_and_stats(&vectors, &messages, &p);
        let (bounds, pinned) =
            corrections::apply_boundaries(&automatic, &messages, corrections, p.min_gap);
        let spans = topics::spans(&bounds);
        let big = spans.iter().filter(|s| s.len() >= p.min_messages).count();
        let (n_specific, n_broad) = topics::topic_counts(big, p.max_specific, p.max_broad);
        let mean = topics::weighted_mean(&vectors, &weights);
        let centred: Vec<Vec<f64>> = spans
            .iter()
            .map(|&s| topics::centred_vector(s, &vectors, &weights, &mean))
            .collect();
        let (mut broad, mut specific) =
            topics::topic_levels(&spans, &centred, n_broad, n_specific, p.min_messages);
        if let Some(previous) = previous {
            let old = |of: fn(&chat::Segment) -> usize| -> Vec<Option<usize>> {
                messages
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
                &spans,
                &old(|s| s.analysed.specific),
                previous.specific.len(),
            );
            remap(
                &mut broad,
                &spans,
                &old(|s| s.analysed.broad),
                previous.broad.len(),
            );
        }
        let names = name_words(messages.iter().map(|m| m.user.as_str()));
        let corpus = Corpus::of(&terms, &names);

        let count = specific.iter().map(|t| t + 1).max().unwrap_or(0);
        let mut parent = vec![0; count];
        let mut sums: Vec<Option<Vec<f64>>> = vec![None; count];
        for (k, span) in spans.iter().enumerate() {
            parent[specific[k]] = broad[k];
            if span.len() >= p.min_messages {
                let sum = sums[specific[k]].get_or_insert_with(|| vec![0.0; vectors.dim]);
                sum.iter_mut().zip(&centred[k]).for_each(|(s, x)| *s += x);
            }
        }
        let centroids = sums.into_iter().map(|c| c.map(unit)).collect();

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
            .enumerate()
            .map(|(k, (span, keyphrases))| {
                let (title, title_source) =
                    generated_title(&messages[span.start..span.end], keyphrases, &p);
                SegmentInfo {
                    title,
                    title_source,
                    broad: broad[k],
                    specific: specific[k],
                }
            })
            .collect();
        // Broad names use three of five keyphrases, specific names all four (`analysis.py`).
        let topic_names = |ids: &[usize], top: usize, named: usize| -> Vec<TopicName> {
            let count = ids.iter().map(|t| t + 1).max().unwrap_or(0);
            let docs: Vec<Vec<Span>> = (0..count)
                .map(|t| {
                    (0..spans.len())
                        .filter(|&k| ids[k] == t)
                        .map(|k| spans[k])
                        .collect()
                })
                .collect();
            let used = docs.iter().filter(|d| !d.is_empty()).count();
            keyphrases_in(&docs, &terms, &names, &corpus, used, top, 15)
                .into_iter()
                .map(|keywords| TopicName {
                    name: keywords[..keywords.len().min(named)].join(" · "),
                    keywords,
                })
                .collect()
        };
        let broad_names = topic_names(&broad, 5, 3);
        let specific_names = topic_names(&specific, 4, 4);
        let segments_at_full = spans.len();
        ChatModel {
            level,
            params: p,
            messages,
            terms,
            weights,
            vectors,
            lexical,
            stats,
            automatic,
            names,
            corpus,
            mean,
            centroids,
            parent,
            broad_names,
            specific_names,
            spans,
            info,
            pinned,
            since_full: 0,
            segments_at_full,
        }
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
        let previous = stored.snapshot(&messages, corrections, params, now);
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
        if stored.params_version != Params::VERSION
            || stored.level != Level::Words
            || stored.segments.is_empty()
            || stored.since_full + new >= FULL_AFTER_MESSAGES
        {
            return Self::analyse(messages, corrections, params, now, Some(&previous));
        }

        let (vectors, lexical) = vectors::fit_lexical(&terms, params.lexical_dims);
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
            level: Level::Words,
            params: p,
            messages,
            terms,
            weights,
            vectors,
            lexical: Some(lexical),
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
        for span in topics::spans(&bounds) {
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
    /// or the corrections changed.
    pub fn update(
        &mut self,
        messages: Vec<Message>,
        corrections: &Corrections,
        now: i64,
    ) -> ChatSense {
        let changes = diff(&self.messages, &messages);
        let names = name_words(messages.iter().map(|m| m.user.as_str()));
        if self.lexical.is_none()
            || self.since_full + changes.added >= FULL_AFTER_MESSAGES
            || names != self.names
        {
            let previous = self.snapshot(corrections, now);
            return self.again(messages, corrections, now, previous);
        }
        let lexical = self.lexical.take().expect("a fitted model");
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
                    vectors.push(&lexical.fold(&t));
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
        self.lexical = Some(lexical);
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
            return self.again(messages, corrections, now, sense);
        }
        sense
    }

    /// A full analysis in place of this one, keeping the topic numbers of `previous`.
    fn again(
        &mut self,
        messages: Vec<Message>,
        corrections: &Corrections,
        now: i64,
        previous: ChatSense,
    ) -> ChatSense {
        let (model, sense) =
            Self::analyse(messages, corrections, &self.params, now, Some(&previous));
        *self = model;
        sense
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
        let (bounds, pinned) =
            corrections::apply_boundaries(&self.automatic, &self.messages, corrections, p.min_gap);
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
            .collect();
        self.spans = spans;
        self.info = info;
        self.pinned = pinned;
    }

    /// A new or changed segment's topic (the nearest centroid) and title.
    fn segment_info(&self, span: Span) -> SegmentInfo {
        let v = topics::centred_vector(span, &self.vectors, &self.weights, &self.mean);
        let specific = topics::nearest(&v, &self.centroids).unwrap_or(0);
        let keyphrases = keyphrases_in(
            &[vec![span]],
            &self.terms,
            &self.names,
            &self.corpus,
            self.spans.len().max(1),
            4,
            15,
        );
        let (title, title_source) = generated_title(
            &self.messages[span.start..span.end],
            &keyphrases[0],
            &self.params,
        );
        SegmentInfo {
            title,
            title_source,
            broad: self.parent.get(specific).copied().unwrap_or(0),
            specific,
        }
    }

    /// The current result.
    pub fn snapshot(&self, corrections: &Corrections, now: i64) -> ChatSense {
        let broad: Vec<usize> = self.info.iter().map(|i| i.broad).collect();
        // With one lane there is nothing to be unsure between.
        let lanes = broad.iter().collect::<HashSet<_>>().len();
        let confidence = if lanes > 1 {
            let vectors = topics::segment_vectors(&self.spans, &self.vectors, &self.weights);
            topics::topic_confidence(&vectors, &broad)
        } else {
            vec![1.0; self.spans.len()]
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
