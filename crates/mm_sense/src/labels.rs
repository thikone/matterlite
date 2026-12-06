// SPDX-License-Identifier: AGPL-3.0-only

//! The user's label sets and labelling without a model (MatterLite-Sense.md §7;
//! `sense/fixed_labels.py` `by_words`, `label_confidence`).
//!
//! A chat with a label set files every segment under exactly one label: the nearest by TF-IDF
//! cosine between the segment's text and the label's "name: description", refined once by
//! rebuilding each label from its more confident half of segments, so a label also reaches
//! segments through words its description doesn't contain. A segment that shares no term with
//! any label goes to the catch-all, which is never chosen by similarity (its description says
//! nothing). Its confidence (§4.4) is the margin of its label over the best other one.

use std::collections::HashMap;

use crate::text;

/// A label of a chat's label set.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Label {
    pub name: String,
    /// Words that appear in the conversations it should take: what the labellers match.
    pub description: String,
    /// Takes the segments no other label fits ("Other").
    pub catch_all: bool,
}

/// A chat's labels, in the user's order (the order of lanes and colours).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LabelSet {
    pub labels: Vec<Label>,
}

/// Why a label set can't be saved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LabelProblem {
    /// No label besides the catch-all.
    NoLabels,
    /// The label at this position has no name.
    NoName(usize),
    /// The label at this position has the name of an earlier one.
    Duplicate(usize),
    /// Not exactly one catch-all: how many there are.
    CatchAll(usize),
}

impl LabelProblem {
    pub fn describe(self) -> String {
        match self {
            LabelProblem::NoLabels => "Add a label besides the catch-all".to_owned(),
            LabelProblem::NoName(i) => format!("Label {} has no name", i + 1),
            LabelProblem::Duplicate(i) => format!("Label {} has the name of another one", i + 1),
            LabelProblem::CatchAll(0) => "Choose a catch-all label".to_owned(),
            LabelProblem::CatchAll(_) => "Only one label can be the catch-all".to_owned(),
        }
    }
}

impl LabelSet {
    /// The catch-all's position.
    pub fn catch_all(&self) -> Option<usize> {
        self.labels.iter().position(|l| l.catch_all)
    }

    /// The position of the label named `name`.
    pub fn position(&self, name: &str) -> Option<usize> {
        self.labels.iter().position(|l| l.name == name)
    }

    pub fn len(&self) -> usize {
        self.labels.len()
    }

    pub fn is_empty(&self) -> bool {
        self.labels.is_empty()
    }

    /// The first thing that keeps it from being saved: names (trimmed) must be there and
    /// differ (ignoring case), exactly one label is the catch-all, and one other exists.
    pub fn problem(&self) -> Option<LabelProblem> {
        let mut seen: Vec<String> = Vec::new();
        for (i, label) in self.labels.iter().enumerate() {
            let name = label.name.trim().to_lowercase();
            if name.is_empty() {
                return Some(LabelProblem::NoName(i));
            }
            if seen.contains(&name) {
                return Some(LabelProblem::Duplicate(i));
            }
            seen.push(name);
        }
        let catch_alls = self.labels.iter().filter(|l| l.catch_all).count();
        if catch_alls != 1 {
            return Some(LabelProblem::CatchAll(catch_alls));
        }
        if self.labels.len() < 2 {
            return Some(LabelProblem::NoLabels);
        }
        None
    }

    /// The set with names and descriptions trimmed.
    pub fn trimmed(&self) -> LabelSet {
        LabelSet {
            labels: self
                .labels
                .iter()
                .map(|l| Label {
                    name: l.name.trim().to_owned(),
                    description: l.description.trim().to_owned(),
                    catch_all: l.catch_all,
                })
                .collect(),
        }
    }

    /// The set with a label named `name` added before the catch-all ("New label…" while
    /// correcting, §5.2); its description is its name until the user writes one.
    pub fn with_label(&self, name: &str) -> LabelSet {
        let mut out = self.clone();
        if out.position(name).is_none() {
            let at = out.catch_all().unwrap_or(out.labels.len());
            out.labels.insert(
                at,
                Label {
                    name: name.to_owned(),
                    description: String::new(),
                    catch_all: false,
                },
            );
        }
        out
    }

    /// A starting set for a chat without one: the catch-all alone.
    pub fn starter() -> LabelSet {
        LabelSet {
            labels: vec![Label {
                name: "Other".to_owned(),
                description: String::new(),
                catch_all: true,
            }],
        }
    }
}

/// The confidence of a segment in the catch-all: below every margin (§4.4: it has no label
/// vector and counts as low).
pub const CATCH_ALL_SCORE: f64 = -2.0;

/// A segment's label and how sure the labeller is (the margin over the best other label).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Labelled {
    pub label: usize,
    pub confidence: f64,
}

/// A fitted no-model labeller: the chat's TF-IDF vocabulary and the refined label vectors.
/// It labels segments that come later (incremental updates) in the same space.
#[derive(Clone, Debug, Default)]
pub struct Labeller {
    columns: HashMap<String, usize>,
    idf: Vec<f64>,
    /// The label of each vector: every label but the catch-all.
    real: Vec<usize>,
    /// Unit label vectors over the vocabulary.
    vectors: Vec<Vec<f64>>,
    catch_all: Option<usize>,
}

impl Labeller {
    /// Labels `docs` (each segment's terms, [`crate::text::terms`] of its messages) with
    /// `set`; `refine` rebuilds each label once from its more confident half of segments.
    pub fn fit(docs: &[Vec<String>], set: &LabelSet, refine: bool) -> (Labeller, Vec<Labelled>) {
        // TF-IDF of the segments (scikit-learn's `TfidfVectorizer(sublinear_tf=True)`).
        let mut df: HashMap<&str, usize> = HashMap::new();
        for doc in docs {
            let mut seen: Vec<&str> = doc.iter().map(String::as_str).collect();
            seen.sort_unstable();
            seen.dedup();
            for term in seen {
                *df.entry(term).or_default() += 1;
            }
        }
        let mut vocabulary: Vec<&str> = df.keys().copied().collect();
        vocabulary.sort_unstable();
        let n = docs.len() as f64;
        let mut labeller = Labeller {
            idf: vocabulary
                .iter()
                .map(|term| ((1.0 + n) / (1.0 + df[term] as f64)).ln() + 1.0)
                .collect(),
            columns: vocabulary
                .iter()
                .enumerate()
                .map(|(j, &term)| (term.to_owned(), j))
                .collect(),
            real: Vec::new(),
            vectors: Vec::new(),
            catch_all: set.catch_all(),
        };
        let dim = vocabulary.len();
        let rows: Vec<Vec<(usize, f64)>> = docs.iter().map(|doc| labeller.row(doc)).collect();
        for (k, label) in set.labels.iter().enumerate() {
            if label.catch_all {
                continue;
            }
            let terms = text::terms(&format!("{}: {}", label.name, label.description));
            let mut v = vec![0.0; dim];
            for (j, x) in labeller.row(&terms) {
                v[j] = x;
            }
            labeller.real.push(k);
            labeller.vectors.push(unit(v));
        }
        if refine && !labeller.vectors.is_empty() {
            let best: Vec<(usize, f64)> = rows.iter().map(|row| labeller.best(row)).collect();
            let vectors = (0..labeller.vectors.len())
                .map(|j| {
                    let confidences: Vec<f64> = best
                        .iter()
                        .filter(|&&(b, s)| b == j && s > 0.0)
                        .map(|&(_, s)| s)
                        .collect();
                    let mut v = labeller.vectors[j].clone();
                    if !confidences.is_empty() {
                        let median = quantile(&confidences, 0.5);
                        let mut sum = vec![0.0; dim];
                        let mut count = 0;
                        for (row, &(b, s)) in rows.iter().zip(&best) {
                            if b == j && s > 0.0 && s >= median {
                                row.iter().for_each(|&(c, x)| sum[c] += x);
                                count += 1;
                            }
                        }
                        if count > 0 {
                            let mean = unit(sum.iter().map(|x| x / count as f64).collect());
                            v.iter_mut().zip(&mean).for_each(|(a, b)| *a += b);
                        }
                    }
                    unit(v)
                })
                .collect();
            labeller.vectors = vectors;
        }
        let labelled = rows.iter().map(|row| labeller.label_row(row)).collect();
        (labeller, labelled)
    }

    /// The label of a segment with `terms`.
    pub fn label<'a>(&self, terms: impl IntoIterator<Item = &'a String>) -> Labelled {
        self.label_row(&self.row(terms))
    }

    /// How sure the labeller is of `label` for a segment with `terms` (a user's label, or its
    /// own): the margin over the best other label.
    pub fn confidence<'a>(&self, terms: impl IntoIterator<Item = &'a String>, label: usize) -> f64 {
        let sims = self.sims(&self.row(terms));
        self.margin(&sims, label)
    }

    fn label_row(&self, row: &[(usize, f64)]) -> Labelled {
        let sims = self.sims(row);
        let (j, best) = argmax(&sims);
        let label = match (self.real.get(j), self.catch_all) {
            (Some(_), Some(catch_all)) if best <= 0.0 => catch_all,
            (Some(&k), _) => k,
            (None, catch_all) => catch_all.unwrap_or(0),
        };
        Labelled {
            label,
            confidence: self.margin(&sims, label),
        }
    }

    fn margin(&self, sims: &[f64], label: usize) -> f64 {
        let Some(j) = self.real.iter().position(|&k| k == label) else {
            return CATCH_ALL_SCORE;
        };
        let other = sims
            .iter()
            .enumerate()
            .filter(|&(i, _)| i != j)
            .map(|(_, &s)| s)
            .fold(f64::NEG_INFINITY, f64::max);
        if other.is_finite() {
            sims[j] - other
        } else {
            sims[j]
        }
    }

    /// The nearest label vector and its similarity.
    fn best(&self, row: &[(usize, f64)]) -> (usize, f64) {
        argmax(&self.sims(row))
    }

    fn sims(&self, row: &[(usize, f64)]) -> Vec<f64> {
        self.vectors
            .iter()
            .map(|v| row.iter().map(|&(j, x)| x * v[j]).sum())
            .collect()
    }

    /// The l2-normalised TF-IDF row of `terms` (terms outside the vocabulary are left out).
    fn row<'a>(&self, terms: impl IntoIterator<Item = &'a String>) -> Vec<(usize, f64)> {
        let mut counts: HashMap<usize, usize> = HashMap::new();
        for term in terms {
            if let Some(&j) = self.columns.get(term) {
                *counts.entry(j).or_default() += 1;
            }
        }
        let mut row: Vec<(usize, f64)> = counts
            .into_iter()
            .map(|(j, count)| (j, (1.0 + (count as f64).ln()) * self.idf[j]))
            .collect();
        row.sort_unstable_by_key(|&(j, _)| j);
        let norm = row.iter().map(|(_, v)| v * v).sum::<f64>().sqrt();
        if norm > 0.0 {
            row.iter_mut().for_each(|(_, v)| *v /= norm);
        }
        row
    }
}

/// The first largest value and its index ((0, -inf) when empty).
fn argmax(values: &[f64]) -> (usize, f64) {
    let mut best = (0, f64::NEG_INFINITY);
    for (i, &v) in values.iter().enumerate() {
        if v > best.1 {
            best = (i, v);
        }
    }
    best
}

fn unit(mut v: Vec<f64>) -> Vec<f64> {
    let norm = v.iter().map(|x| x * x).sum::<f64>().sqrt().max(1e-12);
    v.iter_mut().for_each(|x| *x /= norm);
    v
}

/// NumPy's default (linear) quantile of non-empty `values`.
fn quantile(values: &[f64], q: f64) -> f64 {
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    let position = q * (sorted.len() - 1) as f64;
    let (low, high) = (position.floor() as usize, position.ceil() as usize);
    sorted[low] + (sorted[high] - sorted[low]) * (position - low as f64)
}

#[cfg(test)]
#[path = "labels_tests.rs"]
mod tests;
