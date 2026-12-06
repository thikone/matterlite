// SPDX-License-Identifier: AGPL-3.0-only

//! What the cache keeps of a chat's analysis (MatterLite-Sense.md §12): the shown result and
//! the counters of the incremental updates. From it a chat shows its topics at once after a
//! restart ([`StoredChat::snapshot`]) and [`crate::ChatModel::restore`] continues without a
//! full analysis.

use std::collections::HashMap;

use mm_model::PostId;

use crate::chat::{self, ChatSense, Level, Parts, SegmentInfo, TitleSource, TopicName};
use crate::corrections::{self, Corrections};
use crate::labels::LabelSet;
use crate::message::Message;
use crate::segment::Params;
use crate::topics;

/// A row of `sense_segments`.
#[derive(Clone, Debug, PartialEq)]
pub struct StoredSegment {
    pub first_post: PostId,
    pub last_post: PostId,
    pub first_at: i64,
    pub messages: usize,
    pub title: String,
    pub title_source: TitleSource,
    pub broad: usize,
    pub specific: usize,
    /// The label, with a label set (step 7).
    pub label: Option<String>,
    pub confidence: f64,
    pub provisional: bool,
}

/// A row of `sense_topics`.
#[derive(Clone, Debug, PartialEq)]
pub struct StoredTopic {
    pub idx: usize,
    pub parent: Option<usize>,
    pub name: String,
    /// The lane colour's index in `ChatColors::topics`.
    pub colour: usize,
}

/// A chat's stored analysis: its `sense_chats` row with its segments and topics.
#[derive(Clone, Debug, PartialEq)]
pub struct StoredChat {
    pub level: Level,
    pub params_version: u32,
    /// The newest message analysed.
    pub analysed_to: Option<PostId>,
    pub since_full: usize,
    pub segments_at_full: usize,
    pub updated_at: i64,
    pub segments: Vec<StoredSegment>,
    pub broad: Vec<StoredTopic>,
    pub specific: Vec<StoredTopic>,
}

impl StoredChat {
    pub fn of(
        sense: &ChatSense,
        since_full: usize,
        segments_at_full: usize,
        updated_at: i64,
    ) -> StoredChat {
        let topics = |list: &[chat::Topic]| -> Vec<StoredTopic> {
            list.iter()
                .enumerate()
                .filter(|(_, t)| !t.by_user && (!t.segments.is_empty() || !t.name.is_empty()))
                .map(|(idx, t)| StoredTopic {
                    idx,
                    parent: t.parent,
                    name: t.name.clone(),
                    colour: idx,
                })
                .collect()
        };
        StoredChat {
            level: sense.level,
            params_version: sense.params_version,
            analysed_to: sense.posts.last().cloned(),
            since_full,
            segments_at_full,
            updated_at,
            segments: sense
                .segments
                .iter()
                .map(|s| StoredSegment {
                    first_post: s.first_post.clone(),
                    last_post: s.last_post.clone(),
                    first_at: s.first_at,
                    messages: s.span.len(),
                    // What the analysis gave it: corrections are applied when it is read.
                    title: s.analysed.title.clone(),
                    title_source: s.analysed.title_source,
                    broad: s.analysed.broad,
                    specific: s.analysed.specific,
                    label: sense
                        .labels
                        .as_ref()
                        .and_then(|set| set.labels.get(s.analysed.broad))
                        .map(|l| l.name.clone()),
                    confidence: s.confidence,
                    provisional: s.provisional,
                })
                .collect(),
            broad: topics(&sense.broad),
            specific: topics(&sense.specific),
        }
    }

    /// The stored result over the chat's current `messages`: segments start at their stored
    /// first posts (where those still exist); messages added since join the last segment.
    pub fn snapshot(
        &self,
        messages: &[Message],
        corrections: &Corrections,
        labels: Option<&LabelSet>,
        params: &Params,
        now: i64,
    ) -> ChatSense {
        let index: HashMap<&PostId, usize> = messages
            .iter()
            .enumerate()
            .map(|(i, m)| (&m.id, i))
            .collect();
        let stored: HashMap<&PostId, &StoredSegment> =
            self.segments.iter().map(|s| (&s.first_post, s)).collect();
        let mut bounds = vec![false; messages.len()];
        for s in &self.segments {
            if let Some(&i) = index.get(&s.first_post) {
                bounds[i] = true;
            }
        }
        if let Some(first) = bounds.first_mut() {
            *first = true;
        }
        // Starts and joins made after it was stored apply too (its own boundaries already
        // have the earlier ones).
        let (bounds, pinned) = corrections::apply_boundaries(&bounds, messages, corrections, 0);
        let spans = topics::spans(&bounds);
        let mut info = Vec::with_capacity(spans.len());
        let mut confidence = Vec::with_capacity(spans.len());
        for span in &spans {
            match stored.get(&messages[span.start].id) {
                Some(s) => {
                    info.push(SegmentInfo {
                        title: s.title.clone(),
                        title_source: s.title_source,
                        broad: s.broad,
                        specific: s.specific,
                    });
                    confidence.push(s.confidence);
                }
                None => {
                    let (title, title_source) =
                        chat::generated_title(&messages[span.start..span.end], &[], params);
                    info.push(SegmentInfo {
                        title,
                        title_source,
                        broad: 0,
                        specific: 0,
                    });
                    confidence.push(0.0);
                }
            }
        }
        let names = |topics: &[StoredTopic]| -> Vec<TopicName> {
            let count = topics.iter().map(|t| t.idx + 1).max().unwrap_or(0);
            let mut out = vec![TopicName::default(); count];
            for t in topics {
                out[t.idx].name = t.name.clone();
            }
            out
        };
        let mut parent = vec![0; self.specific.iter().map(|t| t.idx + 1).max().unwrap_or(0)];
        for t in &self.specific {
            parent[t.idx] = t.parent.unwrap_or(0);
        }
        chat::build(Parts {
            level: self.level,
            params,
            messages,
            spans: &spans,
            info: &info,
            confidence: &confidence,
            pinned: &pinned,
            broad_names: &names(&self.broad),
            specific_names: &names(&self.specific),
            parent: &parent,
            labels: labels.filter(|&set| self.labelled_by(Some(set))),
            corrections,
            now,
        })
    }

    /// Whether it was analysed with the label set `labels` (by its labels' names in order),
    /// or without one when that is none.
    pub fn labelled_by(&self, labels: Option<&LabelSet>) -> bool {
        let labelled = self.segments.iter().any(|s| s.label.is_some());
        match labels {
            None => !labelled,
            Some(set) => {
                labelled
                    && self.broad.len() == set.len()
                    && self
                        .broad
                        .iter()
                        .all(|t| set.labels.get(t.idx).is_some_and(|l| l.name == t.name))
            }
        }
    }
}
