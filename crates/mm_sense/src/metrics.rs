// SPDX-License-Identifier: AGPL-3.0-only

//! Segmentation and topic metrics against reference annotations (`sense/metrics.py`), for
//! tests and diagnostics. A segmentation is a `bool` per message, true where a segment
//! starts (the first is ignored).

fn segment_ids(b: &[bool]) -> Vec<usize> {
    let mut id = 0;
    b.iter()
        .enumerate()
        .map(|(i, &start)| {
            id += usize::from(i > 0 && start);
            id
        })
        .collect()
}

/// Beeferman's Pk with window `k`: lower is better.
pub fn pk(reference: &[bool], hypothesis: &[bool], k: usize) -> f64 {
    let (r, h) = (segment_ids(reference), segment_ids(hypothesis));
    let n = reference.len().saturating_sub(k);
    if n == 0 {
        return 0.0;
    }
    let wrong = (0..n)
        .filter(|&i| (r[i] == r[i + k]) != (h[i] == h[i + k]))
        .count();
    wrong as f64 / n as f64
}

/// Pevzner & Hearst's WindowDiff: share of windows whose boundary counts differ.
pub fn windowdiff(reference: &[bool], hypothesis: &[bool], k: usize) -> f64 {
    let (r, h) = (segment_ids(reference), segment_ids(hypothesis));
    let n = reference.len().saturating_sub(k);
    if n == 0 {
        return 0.0;
    }
    let wrong = (0..n)
        .filter(|&i| r[i + k] - r[i] != h[i + k] - h[i])
        .count();
    wrong as f64 / n as f64
}

/// Boundaries of `hypothesis` matched one-to-one to reference boundaries within ±`tolerance`
/// messages (each to the nearest unused one).
pub fn matches(reference: &[bool], hypothesis: &[bool], tolerance: usize) -> usize {
    let r: Vec<usize> = (1..reference.len()).filter(|&i| reference[i]).collect();
    let mut used = vec![false; r.len()];
    let mut hit = 0;
    for h in (1..hypothesis.len()).filter(|&i| hypothesis[i]) {
        let best = r
            .iter()
            .enumerate()
            .filter(|&(j, _)| !used[j])
            .map(|(j, &x)| (h.abs_diff(x), x, j))
            .min();
        if let Some((distance, _, j)) = best
            && distance <= tolerance
        {
            used[j] = true;
            hit += 1;
        }
    }
    hit
}

/// Pairwise F1 of "same topic": over all pairs of reference segments, whether they share a
/// reference topic and whether they share a predicted one (each reference segment takes the
/// predicted topic of most of its messages; ties to the smallest topic).
pub fn pairwise_f1(segments: &[(usize, usize)], reference: &[&str], predicted: &[usize]) -> f64 {
    let majority: Vec<usize> = segments
        .iter()
        .map(|&(start, end)| {
            let mut counts: std::collections::BTreeMap<usize, usize> = Default::default();
            for &t in &predicted[start..=end] {
                *counts.entry(t).or_default() += 1;
            }
            let most = counts.values().copied().max().unwrap_or(0);
            counts
                .into_iter()
                .find(|&(_, c)| c == most)
                .map_or(0, |(t, _)| t)
        })
        .collect();
    let (mut tp, mut fp, mut fn_) = (0usize, 0usize, 0usize);
    for i in 0..segments.len() {
        for j in i + 1..segments.len() {
            let (same_p, same_t) = (majority[i] == majority[j], reference[i] == reference[j]);
            tp += usize::from(same_p && same_t);
            fp += usize::from(same_p && !same_t);
            fn_ += usize::from(same_t && !same_p);
        }
    }
    let p = if tp + fp > 0 {
        tp as f64 / (tp + fp) as f64
    } else {
        0.0
    };
    let r = if tp + fn_ > 0 {
        tp as f64 / (tp + fn_) as f64
    } else {
        0.0
    };
    if p + r > 0.0 {
        2.0 * p * r / (p + r)
    } else {
        0.0
    }
}

/// A stretch of a chat with reference boundaries: messages `start..=end`.
#[derive(Clone, Debug, PartialEq)]
pub struct Window {
    pub start: usize,
    pub end: usize,
    /// One per message of the window.
    pub reference: Vec<bool>,
}

/// Mean Pk and WindowDiff over the windows (each with `k` = half its mean reference segment
/// length, at least 2) and boundary precision, recall and F1 within ±`tolerance`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Evaluation {
    pub pk: f64,
    pub windowdiff: f64,
    pub precision: f64,
    pub recall: f64,
    pub f1: f64,
    pub predicted: usize,
    pub reference: usize,
}

/// `sense/metrics.py`, `evaluate`.
pub fn evaluate(windows: &[Window], hypothesis: &[bool], tolerance: usize) -> Evaluation {
    let (mut pks, mut wds) = (Vec::new(), Vec::new());
    let (mut n_ref, mut n_hyp, mut hit) = (0, 0, 0);
    for w in windows {
        let hyp = &hypothesis[w.start..=w.end];
        let boundaries = w.reference[1..].iter().filter(|&&b| b).count();
        let k = ((w.reference.len() as f64 / (boundaries + 1) as f64 / 2.0).round_ties_even()
            as usize)
            .max(2);
        pks.push(pk(&w.reference, hyp, k));
        wds.push(windowdiff(&w.reference, hyp, k));
        n_ref += boundaries;
        n_hyp += hyp[1..].iter().filter(|&&b| b).count();
        hit += matches(&w.reference, hyp, tolerance);
    }
    let mean = |x: &[f64]| x.iter().sum::<f64>() / x.len().max(1) as f64;
    let precision = if n_hyp > 0 {
        hit as f64 / n_hyp as f64
    } else {
        0.0
    };
    let recall = if n_ref > 0 {
        hit as f64 / n_ref as f64
    } else {
        0.0
    };
    let f1 = if precision + recall > 0.0 {
        2.0 * precision * recall / (precision + recall)
    } else {
        0.0
    };
    Evaluation {
        pk: mean(&pks),
        windowdiff: mean(&wds),
        precision,
        recall,
        f1,
        predicted: n_hyp,
        reference: n_ref,
    }
}
