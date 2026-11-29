// SPDX-License-Identifier: AGPL-3.0-only

//! Titles without a language model: class-based TF-IDF keyphrases (`sense/label.py`,
//! `keyphrases` without a model; MatterLite-Sense.md §9.5).

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use regex::Regex;

use crate::topics::Span;

/// Words that rate rather than name a subject; short segments otherwise get "crap" or "sucks".
const EVALUATIVE_WORDS: &str = "
crap crappy suck sucks sucked sucking shit shitty fuck fucking fucked damn stupid idiotic idiot dumb awesome amazing
horrible terrible annoying funny weird strange interesting boring easy hard simple complicated happy sad sorry glad
lucky scary crazy insane cute ugly lovely wow yay ouch meh nah sigh worse worst better best
";

static EVALUATIVE: LazyLock<HashSet<&'static str>> =
    LazyLock::new(|| EVALUATIVE_WORDS.split_whitespace().collect());
static CODE_FILE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\.(h|hpp|c|cc|cpp|cs|py|rs|js|ts|json|xml|txt|log|dll|exe|so)$").expect("regex")
});

/// Whether a term can name a subject: no evaluative words, participant names or code
/// identifiers in it.
pub fn subject_term(term: &str, names: &HashSet<String>) -> bool {
    term.split(' ').all(|part| {
        !(EVALUATIVE.contains(part)
            || names.contains(part)
            || part.contains('_')
            || part.contains("::")
            || part.matches('.').count() > 1
            || CODE_FILE.is_match(part))
    })
}

/// The words of the participants' names, lowercase.
pub fn name_words<'a>(users: impl IntoIterator<Item = &'a str>) -> HashSet<String> {
    users
        .into_iter()
        .flat_map(|user| user.split_whitespace().map(str::to_lowercase))
        .collect()
}

/// The subject-term counts of a whole chat, which c-TF-IDF weighs a document's terms against.
/// Kept up to date as messages come and go, so a changed segment can be titled alone.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Corpus {
    totals: HashMap<String, usize>,
    all: usize,
}

impl Corpus {
    /// The counts over `messages` (each message's terms).
    pub fn of<'a>(
        messages: impl IntoIterator<Item = &'a Vec<String>>,
        names: &HashSet<String>,
    ) -> Corpus {
        let mut corpus = Corpus::default();
        for terms in messages {
            corpus.add(terms, names);
        }
        corpus
    }

    pub fn add(&mut self, terms: &[String], names: &HashSet<String>) {
        for term in terms.iter().filter(|t| subject_term(t, names)) {
            *self.totals.entry(term.clone()).or_insert(0) += 1;
            self.all += 1;
        }
    }

    pub fn remove(&mut self, terms: &[String], names: &HashSet<String>) {
        for term in terms.iter().filter(|t| subject_term(t, names)) {
            if let Some(count) = self.totals.get_mut(term.as_str()) {
                *count -= 1;
                self.all -= 1;
                if *count == 0 {
                    self.totals.remove(term.as_str());
                }
            }
        }
    }
}

/// Keyphrases of documents made of message ranges (a segment, or all segments of a topic):
/// the best `candidates` c-TF-IDF terms that occur in at least two messages of the document
/// (when any does), reduced to `top`, preferring a bigram over its parts.
/// `terms` are each message's terms ([`crate::text::terms`]).
pub fn keyphrases(
    docs: &[Vec<Span>],
    terms: &[Vec<String>],
    names: &HashSet<String>,
    top: usize,
    candidates: usize,
) -> Vec<Vec<String>> {
    let corpus = Corpus::of(
        docs.iter()
            .flatten()
            .flat_map(|span| &terms[span.start..span.end]),
        names,
    );
    keyphrases_in(docs, terms, names, &corpus, docs.len(), top, candidates)
}

/// [`keyphrases`] of some of the `doc_count` documents of a chat whose terms are `corpus`.
pub fn keyphrases_in(
    docs: &[Vec<Span>],
    terms: &[Vec<String>],
    names: &HashSet<String>,
    corpus: &Corpus,
    doc_count: usize,
    top: usize,
    candidates: usize,
) -> Vec<Vec<String>> {
    let avg = corpus.all as f64 / doc_count.max(1) as f64;
    docs.iter()
        .map(|ranges| {
            let (mut count, mut messages): (HashMap<&str, usize>, HashMap<&str, usize>) =
                Default::default();
            for span in ranges {
                for message in &terms[span.start..span.end] {
                    let mut seen: HashSet<&str> = HashSet::new();
                    for term in message {
                        if subject_term(term, names) {
                            *count.entry(term.as_str()).or_insert(0) += 1;
                            if seen.insert(term.as_str()) {
                                *messages.entry(term.as_str()).or_insert(0) += 1;
                            }
                        }
                    }
                }
            }
            let size = count.values().sum::<usize>().max(1) as f64;
            let need = if messages.values().any(|&m| m >= 2) {
                2
            } else {
                1
            };
            let mut ranked: Vec<(f64, &str)> = count
                .iter()
                .filter(|&(t, _)| messages[t] >= need)
                .map(|(&t, &c)| {
                    let total = corpus.totals.get(t).copied().unwrap_or(c).max(1);
                    (c as f64 / size * (1.0 + avg / total as f64).ln(), t)
                })
                .collect();
            // Highest score first, ties by the term, descending (Python's reverse tuple sort).
            ranked.sort_by(|a, b| match b.0.total_cmp(&a.0) {
                Ordering::Equal => b.1.cmp(a.1),
                other => other,
            });
            ranked.truncate(candidates);
            choose(ranked.into_iter().map(|(_, t)| t), top)
        })
        .collect()
}

/// The first `top` terms, preferring a bigram over its own parts and dropping parts of a
/// bigram already chosen.
fn choose<'a>(ranked: impl Iterator<Item = &'a str>, top: usize) -> Vec<String> {
    let mut chosen: Vec<&str> = Vec::new();
    for term in ranked {
        if chosen
            .iter()
            .any(|c| c.contains(' ') && c.split(' ').any(|part| part == term))
        {
            continue;
        }
        if term.contains(' ') {
            let parts: Vec<&str> = term.split(' ').collect();
            chosen.retain(|c| !parts.contains(c));
        }
        chosen.push(term);
        if chosen.len() == top {
            break;
        }
    }
    chosen.into_iter().map(str::to_owned).collect()
}

#[cfg(test)]
#[path = "keyphrases_tests.rs"]
mod tests;
