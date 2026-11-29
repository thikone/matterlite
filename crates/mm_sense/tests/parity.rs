// SPDX-License-Identifier: AGPL-3.0-only

//! The port against the Python prototype: `tests/fixtures/synthetic.json` is written by
//! `sense/fixtures.py` from a synthetic chat (MatterLite-Sense.md §15).

use std::collections::{HashMap, HashSet};

use mm_sense::corrections::{self, Corrections};
use mm_sense::keyphrases::{self, name_words};
use mm_sense::segment::{self, Params};
use mm_sense::topics::{self, Span};
use mm_sense::vectors::{self, Rows};
use mm_sense::{Message, metrics, text};
use serde::Deserialize;

#[derive(Deserialize)]
struct FixtureMessage {
    id: String,
    at: i64,
    user: String,
    text: String,
}

#[derive(Deserialize)]
struct FixtureCorrections {
    starts: Vec<String>,
    joins: Vec<String>,
}

#[derive(Deserialize)]
struct FixtureMetrics {
    k: usize,
    pk: f64,
    windowdiff: f64,
    matches: usize,
}

#[derive(Deserialize)]
struct Fixture {
    messages: Vec<FixtureMessage>,
    vectors: Vec<Vec<f32>>,
    tokens: Vec<Vec<String>>,
    weights: Vec<f64>,
    similarity: Vec<f64>,
    smoothed: Vec<f64>,
    depth: Vec<f64>,
    time: Vec<f64>,
    scores: Vec<f64>,
    boundaries: Vec<usize>,
    corrections: FixtureCorrections,
    corrected: Vec<usize>,
    pinned: Vec<usize>,
    n_spec: usize,
    n_broad: usize,
    ward_heights: Vec<f64>,
    broad: Vec<usize>,
    specific: Vec<usize>,
    episodes: Vec<[usize; 3]>,
    confidence: Vec<f64>,
    thirds: Vec<u8>,
    titles: Vec<Vec<String>>,
    broad_keywords: Vec<Vec<String>>,
    specific_keywords: Vec<Vec<String>>,
    tfidf: Vec<HashMap<String, f64>>,
    lsa_cosines: Vec<f64>,
    truth: Vec<usize>,
    metrics: FixtureMetrics,
}

fn fixture() -> Fixture {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/synthetic.json");
    serde_json::from_str(&std::fs::read_to_string(path).expect("fixture")).expect("fixture json")
}

fn close(name: &str, got: &[f64], want: &[f64]) {
    assert_eq!(got.len(), want.len(), "{name}: length");
    for (i, (g, w)) in got.iter().zip(want).enumerate() {
        assert!((g - w).abs() < 1e-4, "{name}[{i}]: {g} vs {w}");
    }
}

fn at(flags: &[bool]) -> Vec<usize> {
    (0..flags.len()).filter(|&i| flags[i]).collect()
}

/// Topic ids renumbered by first appearance, to compare partitions.
fn canonical(ids: &[usize]) -> Vec<usize> {
    let mut seen = HashMap::new();
    ids.iter()
        .map(|id| {
            let next = seen.len();
            *seen.entry(*id).or_insert(next)
        })
        .collect()
}

struct Chat {
    f: Fixture,
    messages: Vec<Message>,
    vectors: Rows,
    p: Params,
}

fn chat() -> Chat {
    let f = fixture();
    let messages = f
        .messages
        .iter()
        .map(|m| Message {
            id: m.id.as_str().into(),
            at: m.at,
            user: m.user.clone(),
            text: m.text.clone(),
            root: None,
        })
        .collect();
    let vectors = Rows::from_rows(&f.vectors);
    Chat {
        f,
        messages,
        vectors,
        p: Params::default(),
    }
}

#[test]
fn segmentation_matches_the_prototype() {
    let Chat {
        f,
        messages,
        vectors,
        p,
    } = chat();
    for (i, want) in f.tokens.iter().enumerate() {
        assert_eq!(
            &text::terms(&messages[i].text),
            want,
            "terms of message {i}"
        );
    }
    let w = segment::weights(&messages, &p);
    close("weights", &w, &f.weights);
    let sim = segment::block_similarity(&vectors, &w, &p);
    close("similarity", &sim, &f.similarity);
    let smooth = segment::moving_average(&sim, p.smooth);
    close("smoothed", &smooth, &f.smoothed);
    let mut depth = segment::depth(&smooth);
    depth[0] = 0.0;
    close("depth", &depth, &f.depth);
    close("time", &segment::time_evidence(&messages, &p), &f.time);
    close(
        "scores",
        &segment::scores(&vectors, &messages, &p),
        &f.scores,
    );
    let bounds = segment::segment(&vectors, &messages, &p);
    assert_eq!(at(&bounds), f.boundaries);

    let corrections = Corrections {
        starts: f
            .corrections
            .starts
            .iter()
            .map(|s| s.as_str().into())
            .collect(),
        joins: f
            .corrections
            .joins
            .iter()
            .map(|s| s.as_str().into())
            .collect(),
        ..Corrections::default()
    };
    let (corrected, pinned) =
        corrections::apply_boundaries(&bounds, &messages, &corrections, p.min_gap);
    assert_eq!(at(&corrected), f.corrected);
    assert_eq!(at(&pinned), f.pinned);

    let mut truth = vec![false; messages.len()];
    f.truth.iter().for_each(|&i| truth[i] = true);
    let k = f.metrics.k;
    assert!((metrics::pk(&truth, &corrected, k) - f.metrics.pk).abs() < 1e-12);
    assert!((metrics::windowdiff(&truth, &corrected, k) - f.metrics.windowdiff).abs() < 1e-12);
    assert_eq!(metrics::matches(&truth, &corrected, 2), f.metrics.matches);
}

#[test]
fn topics_and_titles_match_the_prototype() {
    let Chat {
        f,
        messages,
        vectors,
        p,
    } = chat();
    let w = segment::weights(&messages, &p);
    let mut corrected = vec![false; messages.len()];
    f.corrected.iter().for_each(|&i| corrected[i] = true);
    let spans = topics::spans(&corrected);
    let big: Vec<usize> = (0..spans.len())
        .filter(|&k| spans[k].len() >= p.min_messages)
        .collect();
    assert_eq!(
        topics::topic_counts(big.len(), 60, 15),
        (f.n_spec, f.n_broad)
    );

    let centred = topics::centred_vectors(&spans, &vectors, &w);
    let tree = topics::ward(&big.iter().map(|&k| centred[k].clone()).collect::<Vec<_>>());
    close(
        "ward heights",
        &tree.iter().map(|m| m.height).collect::<Vec<_>>(),
        &f.ward_heights,
    );
    let (broad, specific) =
        topics::topic_levels(&spans, &centred, f.n_broad, f.n_spec, p.min_messages);
    assert_eq!(canonical(&broad), canonical(&f.broad));
    assert_eq!(canonical(&specific), canonical(&f.specific));

    let sizes: Vec<usize> = spans.iter().map(Span::len).collect();
    let pause: Vec<f64> = spans
        .iter()
        .enumerate()
        .map(|(k, s)| {
            if k == 0 {
                0.0
            } else {
                (messages[s.start].at - messages[s.start - 1].at) as f64 / 1000.0
            }
        })
        .collect();
    let episodes = topics::episodes(&specific, &sizes, &pause, p.episode_gap, p.episode_pause);
    let rows: Vec<(usize, usize)> = episodes.iter().map(|e| (e.first, e.last)).collect();
    let want: Vec<(usize, usize)> = f.episodes.iter().map(|e| (e[0], e[1])).collect();
    assert_eq!(rows, want);

    let segment_vectors = topics::segment_vectors(&spans, &vectors, &w);
    let confidence = topics::topic_confidence(&segment_vectors, &broad);
    close("confidence", &confidence, &f.confidence);
    assert_eq!(topics::thirds(&confidence), f.thirds);

    let terms: Vec<Vec<String>> = messages.iter().map(|m| text::terms(&m.text)).collect();
    let names = name_words(messages.iter().map(|m| m.user.as_str()));
    let titles = keyphrases::keyphrases(
        &spans.iter().map(|&s| vec![s]).collect::<Vec<_>>(),
        &terms,
        &names,
        4,
        15,
    );
    assert_eq!(titles, f.titles);
    // Topic keyphrases, matched through the prototype's numbering.
    for (ids, want_ids, top, want) in [
        (&broad, &f.broad, 5, &f.broad_keywords),
        (&specific, &f.specific, 4, &f.specific_keywords),
    ] {
        let count = ids.iter().max().unwrap() + 1;
        let docs: Vec<Vec<Span>> = (0..count)
            .map(|t| {
                (0..spans.len())
                    .filter(|&k| ids[k] == t)
                    .map(|k| spans[k])
                    .collect()
            })
            .collect();
        let got = keyphrases::keyphrases(&docs, &terms, &names, top, 15);
        for (k, &theirs) in want_ids.iter().enumerate() {
            assert_eq!(
                got[ids[k]], want[theirs],
                "keyphrases of the topic of segment {k}"
            );
        }
    }
}

#[test]
fn tfidf_matches_and_lsa_keeps_the_geometry() {
    let Chat { f, messages, .. } = chat();
    let terms: Vec<Vec<String>> = messages.iter().map(|m| text::terms(&m.text)).collect();
    let x = vectors::tfidf(&terms, 2);
    let vocabulary: HashSet<&str> = f
        .tfidf
        .iter()
        .flat_map(|row| row.keys().map(String::as_str))
        .collect();
    assert_eq!(
        x.vocabulary
            .iter()
            .map(String::as_str)
            .collect::<HashSet<_>>(),
        vocabulary
    );
    for (i, want) in f.tfidf.iter().enumerate() {
        let got: HashMap<&str, f64> = x
            .row(i)
            .map(|(j, v)| (x.vocabulary[j].as_str(), v))
            .collect();
        assert_eq!(got.len(), want.len(), "row {i}");
        for (term, v) in want {
            assert!((got[term.as_str()] - v).abs() < 1e-9, "row {i} {term}");
        }
    }
    // Both SVDs are randomised: the cosines agree closely, not exactly.
    let lsa = vectors::lexical(&terms, 128);
    let cos: Vec<f64> = (1..lsa.len())
        .map(|i| {
            lsa.row(i - 1)
                .iter()
                .zip(lsa.row(i))
                .map(|(a, b)| f64::from(a * b))
                .sum()
        })
        .collect();
    let diffs: Vec<f64> = cos
        .iter()
        .zip(&f.lsa_cosines)
        .map(|(a, b)| (a - b).abs())
        .collect();
    let mean = diffs.iter().sum::<f64>() / diffs.len() as f64;
    let max = diffs.iter().copied().fold(0.0, f64::max);
    assert!(
        mean < 0.01 && max < 0.1,
        "LSA cosines differ: mean {mean}, max {max}"
    );
}
