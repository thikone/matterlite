// SPDX-License-Identifier: AGPL-3.0-only

//! The user's corrections, keyed by post id, applied after every analysis
//! (`sense/overrides.py`; MatterLite-Sense.md §5.2).

use std::collections::{BTreeMap, BTreeSet, HashMap};

use mm_model::PostId;

use crate::message::Message;

/// A label and optionally a specific topic inside it, set by the user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LabelChoice {
    pub label: String,
    pub topic: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Corrections {
    /// Posts that start a segment ("Start topic here", a dragged boundary).
    pub starts: BTreeSet<PostId>,
    /// Posts that never start one ("Merge with previous topic").
    pub joins: BTreeSet<PostId>,
    /// The label (and topic) of the segment that contains the post.
    pub labels: BTreeMap<PostId, LabelChoice>,
    /// The title of the segment that contains the post.
    pub titles: BTreeMap<PostId, String>,
}

impl Corrections {
    pub fn is_empty(&self) -> bool {
        self.starts.is_empty()
            && self.joins.is_empty()
            && self.labels.is_empty()
            && self.titles.is_empty()
    }

    /// Adds or replaces a correction. A start and a join of one post exclude each other; the
    /// one replaced is returned, for the cache to delete.
    pub fn set(&mut self, correction: Correction) -> Option<CorrectionKind> {
        match correction {
            Correction::Start(post) => {
                let had_join = self.joins.remove(&post);
                self.starts.insert(post);
                had_join.then_some(CorrectionKind::Join)
            }
            Correction::Join(post) => {
                let had_start = self.starts.remove(&post);
                self.joins.insert(post);
                had_start.then_some(CorrectionKind::Start)
            }
            Correction::Label(post, choice) => {
                self.labels.insert(post, choice);
                None
            }
            Correction::Title(post, title) => {
                self.titles.insert(post, title);
                None
            }
        }
    }

    /// Removes the user's correction of `kind` at `post` ("Remove my correction").
    pub fn remove(&mut self, post: &PostId, kind: CorrectionKind) -> bool {
        match kind {
            CorrectionKind::Start => self.starts.remove(post),
            CorrectionKind::Join => self.joins.remove(post),
            CorrectionKind::Label => self.labels.remove(post).is_some(),
            CorrectionKind::Title => self.titles.remove(post).is_some(),
        }
    }

    /// Every correction, one per stored row.
    pub fn list(&self) -> Vec<Correction> {
        let mut out: Vec<Correction> = Vec::new();
        out.extend(self.starts.iter().cloned().map(Correction::Start));
        out.extend(self.joins.iter().cloned().map(Correction::Join));
        out.extend(
            self.labels
                .iter()
                .map(|(post, choice)| Correction::Label(post.clone(), choice.clone())),
        );
        out.extend(
            self.titles
                .iter()
                .map(|(post, title)| Correction::Title(post.clone(), title.clone())),
        );
        out
    }
}

/// One correction, as the user makes it and the cache keeps it (`sense_corrections`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Correction {
    /// "Start topic here".
    Start(PostId),
    /// "Merge with previous topic".
    Join(PostId),
    /// "Set label…" / "Set topic…".
    Label(PostId, LabelChoice),
    /// "Rename…".
    Title(PostId, String),
}

impl Correction {
    pub fn post(&self) -> &PostId {
        match self {
            Correction::Start(post)
            | Correction::Join(post)
            | Correction::Label(post, _)
            | Correction::Title(post, _) => post,
        }
    }

    pub fn kind(&self) -> CorrectionKind {
        match self {
            Correction::Start(_) => CorrectionKind::Start,
            Correction::Join(_) => CorrectionKind::Join,
            Correction::Label(..) => CorrectionKind::Label,
            Correction::Title(..) => CorrectionKind::Title,
        }
    }
}

/// What a correction changes; one correction of each kind per post.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CorrectionKind {
    Start,
    Join,
    Label,
    Title,
}

impl CorrectionKind {
    pub fn as_str(self) -> &'static str {
        match self {
            CorrectionKind::Start => "start",
            CorrectionKind::Join => "join",
            CorrectionKind::Label => "label",
            CorrectionKind::Title => "title",
        }
    }

    pub fn parse(text: &str) -> Option<CorrectionKind> {
        match text {
            "start" => Some(CorrectionKind::Start),
            "join" => Some(CorrectionKind::Join),
            "label" => Some(CorrectionKind::Label),
            "title" => Some(CorrectionKind::Title),
            _ => None,
        }
    }
}

/// `bounds` with the forced starts and joins applied, and which boundaries are forced.
/// Automatic boundaries closer than `min_gap` messages to a forced start are dropped, so a
/// split never gets an automatic near-duplicate. Starts on replies are ignored: replies never
/// start a segment.
pub fn apply_boundaries(
    bounds: &[bool],
    messages: &[Message],
    corrections: &Corrections,
    min_gap: usize,
) -> (Vec<bool>, Vec<bool>) {
    let n = bounds.len();
    let index = index_of(messages);
    let mut b = bounds.to_vec();
    let mut pinned = vec![false; n];
    for id in &corrections.starts {
        if let Some(&i) = index.get(id) {
            pinned[i] = messages[i].root.is_none();
        }
    }
    for i in (0..n).filter(|&i| pinned[i]) {
        let lo = (i + 1).saturating_sub(min_gap).max(1);
        let hi = (i + min_gap).min(n);
        // With `min_gap` 0 (a stored result read back) nothing is dropped.
        if lo < hi {
            b[lo..hi].iter_mut().for_each(|x| *x = false);
        }
    }
    for (b, &p) in b.iter_mut().zip(&pinned) {
        *b |= p;
    }
    for id in &corrections.joins {
        if let Some(&i) = index.get(id)
            && i > 0
        {
            b[i] = false;
            pinned[i] = false;
        }
    }
    if let Some(first) = b.first_mut() {
        *first = true;
    }
    (b, pinned)
}

/// The segment (by index into `starts`, the first message of each) that holds message `i`.
pub fn segment_at(starts: &[usize], i: usize) -> usize {
    starts.partition_point(|&s| s <= i).saturating_sub(1)
}

/// The user's labels by segment.
pub fn segment_labels<'a>(
    starts: &[usize],
    messages: &[Message],
    corrections: &'a Corrections,
) -> HashMap<usize, &'a LabelChoice> {
    let index = index_of(messages);
    corrections
        .labels
        .iter()
        .filter_map(|(id, choice)| index.get(id).map(|&i| (segment_at(starts, i), choice)))
        .collect()
}

/// The user's corrections by segment: a start where it pins a segment's first message, a
/// join, label or title at any message of it (a join's message is then inside it).
pub fn segment_corrections(
    starts: &[usize],
    messages: &[Message],
    corrections: &Corrections,
) -> HashMap<usize, Vec<Correction>> {
    let index = index_of(messages);
    let mut out: HashMap<usize, Vec<Correction>> = HashMap::new();
    for correction in corrections.list() {
        let Some(&i) = index.get(correction.post()) else {
            continue;
        };
        let k = segment_at(starts, i);
        let applies = match &correction {
            Correction::Start(_) => starts.get(k) == Some(&i),
            Correction::Join(_) => i > 0 && starts.get(k) != Some(&i),
            Correction::Label(..) | Correction::Title(..) => true,
        };
        if applies {
            out.entry(k).or_default().push(correction);
        }
    }
    out
}

/// The user's titles by segment.
pub fn segment_titles<'a>(
    starts: &[usize],
    messages: &[Message],
    corrections: &'a Corrections,
) -> HashMap<usize, &'a str> {
    let index = index_of(messages);
    corrections
        .titles
        .iter()
        .filter_map(|(id, title)| {
            index
                .get(id)
                .map(|&i| (segment_at(starts, i), title.as_str()))
        })
        .collect()
}

fn index_of(messages: &[Message]) -> HashMap<&PostId, usize> {
    messages
        .iter()
        .enumerate()
        .map(|(i, m)| (&m.id, i))
        .collect()
}

#[cfg(test)]
#[path = "corrections_tests.rs"]
mod tests;
