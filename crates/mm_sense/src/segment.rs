// SPDX-License-Identifier: AGPL-3.0-only

//! Topic segmentation: block similarity, depth scores, time gaps and peak picking
//! (`sense/segment.py`; MatterLite-Sense.md §9.3). TextTiling (Hearst 1997) on message
//! vectors plus a time-gap prior.

use crate::message::Message;
use crate::vectors::Rows;

/// The analysis parameters. Changing any of them changes [`Params::VERSION`], which triggers
/// a full recompute (MatterLite-Sense.md §11.2).
#[derive(Clone, Debug, PartialEq)]
pub struct Params {
    /// Messages on each side of a candidate gap.
    pub block: usize,
    /// Half-width of the moving average over the similarity curve.
    pub smooth: usize,
    /// Messages shorter than this many words get proportionally less weight.
    pub min_words: f64,
    /// Gaps (s) up to this carry no time evidence.
    pub t_lo: f64,
    /// Gaps (s) from this on carry full time evidence.
    pub t_hi: f64,
    /// Time evidence relative to semantic depth (in std units).
    pub time_weight: f64,
    /// A boundary where the score is over mean + threshold · std.
    pub threshold: f64,
    /// Minimum messages between two boundaries.
    pub min_gap: usize,
    /// A pause longer than this (s) always starts a segment.
    pub force_pause: f64,
    /// Segments with fewer messages don't take part in clustering.
    pub min_messages: usize,
    pub max_specific: usize,
    pub max_broad: usize,
    /// Interruptions of up to this many messages don't end an episode.
    pub episode_gap: usize,
    /// A pause longer than this (s) ends an episode.
    pub episode_pause: f64,
    /// Dimensions of the no-model vectors.
    pub lexical_dims: usize,
    /// Segments with fewer words show their text instead of a title.
    pub title_words: usize,
}

impl Params {
    /// 2: full confidence in chats with one lane.
    pub const VERSION: u32 = 2;
}

impl Default for Params {
    fn default() -> Params {
        Params {
            block: 6,
            smooth: 1,
            min_words: 6.0,
            t_lo: 120.0,
            t_hi: 6.0 * 3600.0,
            time_weight: 1.0,
            threshold: 1.5,
            min_gap: 4,
            force_pause: 3.0 * 86400.0,
            min_messages: 3,
            max_specific: 60,
            max_broad: 15,
            episode_gap: 10,
            episode_pause: 3.0 * 86400.0,
            lexical_dims: 128,
            title_words: 8,
        }
    }
}

/// Per message: `clip(words / min_words, 0.1, 1)`, so "ok" and "+1" don't steer topics.
pub fn weights(messages: &[Message], p: &Params) -> Vec<f64> {
    messages
        .iter()
        .map(|m| (crate::text::word_count(&m.text) as f64 / p.min_words).clamp(0.1, 1.0))
        .collect()
}

/// `sim[i]` = cosine of the weighted means of the `block` messages before gap `i` and the
/// `block` from `i` on; `sim[0]` = 1.
pub fn block_similarity(vectors: &Rows, weights: &[f64], p: &Params) -> Vec<f64> {
    let n = vectors.len();
    let dim = vectors.dim;
    // cum[i] = sum of the weighted vectors before message i.
    let mut cum = vec![0.0f64; (n + 1) * dim];
    for i in 0..n {
        let w = weights[i];
        for (k, &v) in vectors.row(i).iter().enumerate() {
            cum[(i + 1) * dim + k] = cum[i * dim + k] + w * f64::from(v);
        }
    }
    let mut sim = vec![1.0; n];
    for (i, s) in sim.iter_mut().enumerate().skip(1) {
        let (a, b) = (i.saturating_sub(p.block), (i + p.block).min(n));
        let (mut dot, mut left, mut right) = (0.0, 0.0, 0.0);
        for k in 0..dim {
            let l = cum[i * dim + k] - cum[a * dim + k];
            let r = cum[b * dim + k] - cum[i * dim + k];
            dot += l * r;
            left += l * l;
            right += r * r;
        }
        *s = dot / (left.sqrt() * right.sqrt()).max(1e-12);
    }
    sim
}

/// Moving average with half-width `half`, averaging over the values inside the series at
/// the ends (`np.convolve(…, "same")` divided by the window's count).
pub fn moving_average(x: &[f64], half: usize) -> Vec<f64> {
    let n = x.len();
    (0..n)
        .map(|i| {
            let (a, b) = (i.saturating_sub(half), (i + half + 1).min(n));
            x[a..b].iter().sum::<f64>() / (b - a) as f64
        })
        .collect()
}

/// Hearst's depth score: how far `sim[i]` lies below the peaks on either side of it.
/// `depth[0]` = 0.
pub fn depth(sim: &[f64]) -> Vec<f64> {
    let n = sim.len();
    let mut d = vec![0.0; n];
    for i in 1..n {
        let mut left = sim[i];
        let mut j = i - 1;
        while j >= 1 && sim[j] >= left {
            left = sim[j];
            j -= 1;
        }
        let mut right = sim[i];
        let mut j = i + 1;
        while j < n && sim[j] >= right {
            right = sim[j];
            j += 1;
        }
        d[i] = (left - sim[i]) + (right - sim[i]);
    }
    d
}

/// Per gap: `log(gap / t_lo) / log(t_hi / t_lo)`, clipped to [0, 1]; 0 before the first.
pub fn time_evidence(messages: &[Message], p: &Params) -> Vec<f64> {
    let mut out = vec![0.0; messages.len()];
    for i in 1..messages.len() {
        let gap = ((messages[i].at - messages[i - 1].at) as f64 / 1000.0).max(1.0);
        out[i] = ((gap / p.t_lo).ln() / (p.t_hi / p.t_lo).ln()).clamp(0.0, 1.0);
    }
    out
}

fn mean_std(x: &[f64]) -> (f64, f64) {
    if x.is_empty() {
        return (0.0, 0.0);
    }
    let mean = x.iter().sum::<f64>() / x.len() as f64;
    let var = x.iter().map(|v| (v - mean) * (v - mean)).sum::<f64>() / x.len() as f64;
    (mean, var.sqrt())
}

/// What scoring a gap takes from the whole chat, fixed between full analyses so an update
/// scores new gaps as the last full analysis did (MatterLite-Sense.md §11.1).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Stats {
    pub depth_mean: f64,
    pub depth_std: f64,
    pub time_std: f64,
    /// Gaps scoring above this are boundary candidates: mean + threshold · std of the scores.
    pub threshold: f64,
}

impl Stats {
    fn score(&self, depth: f64, time: f64, p: &Params) -> f64 {
        (depth - self.depth_mean) / (self.depth_std + 1e-12)
            + p.time_weight * time / (self.time_std + 1e-12)
    }
}

/// The boundary score of each gap: z(depth) + time_weight · time / std(time).
pub fn scores(vectors: &Rows, messages: &[Message], p: &Params) -> Vec<f64> {
    scores_and_stats(vectors, messages, p).0
}

/// [`scores`] and the chat's [`Stats`].
pub fn scores_and_stats(vectors: &Rows, messages: &[Message], p: &Params) -> (Vec<f64>, Stats) {
    if messages.len() < 2 {
        return (vec![0.0; messages.len()], Stats::default());
    }
    let w = weights(messages, p);
    let sim = moving_average(&block_similarity(vectors, &w, p), p.smooth);
    let mut d = depth(&sim);
    d[0] = 0.0;
    let (depth_mean, depth_std) = mean_std(&d[1..]);
    let t = time_evidence(messages, p);
    let (_, time_std) = mean_std(&t[1..]);
    let mut stats = Stats {
        depth_mean,
        depth_std,
        time_std,
        threshold: 0.0,
    };
    let s: Vec<f64> = d
        .iter()
        .zip(&t)
        .map(|(&d, &t)| stats.score(d, t, p))
        .collect();
    let (mean, std) = mean_std(&s[1..]);
    stats.threshold = mean + p.threshold * std;
    (s, stats)
}

/// Greedy non-maximum suppression: the highest-scoring gaps over the threshold, skipping any
/// within `min_gap` messages of one already taken, and gaps where `eligible` is false.
pub fn pick_peaks(s: &[f64], eligible: &[bool], p: &Params) -> Vec<bool> {
    let (mean, std) = mean_std(&s[1..]);
    pick_peaks_above(s, eligible, mean + p.threshold * std, p)
}

fn pick_peaks_above(s: &[f64], eligible: &[bool], threshold: f64, p: &Params) -> Vec<bool> {
    let n = s.len();
    let mut order: Vec<usize> = (0..n).collect();
    // Highest first; ties by position, as a stable sort of `-s`.
    order.sort_by(|&a, &b| s[b].total_cmp(&s[a]));
    let mut taken = vec![false; n];
    let mut blocked = vec![false; n];
    for i in order {
        if i == 0 || s[i] <= threshold || blocked[i] || !eligible[i] {
            continue;
        }
        taken[i] = true;
        let (a, b) = ((i + 1).saturating_sub(p.min_gap), (i + p.min_gap).min(n));
        blocked[a..b].iter_mut().for_each(|x| *x = true);
    }
    taken[0] = true;
    taken
}

/// Whether each message starts a segment. Replies never do (MatterLite-Sense.md §9.1).
pub fn segment(vectors: &Rows, messages: &[Message], p: &Params) -> Vec<bool> {
    segment_and_stats(vectors, messages, p).0
}

/// [`segment`] and the chat's [`Stats`].
pub fn segment_and_stats(vectors: &Rows, messages: &[Message], p: &Params) -> (Vec<bool>, Stats) {
    let n = messages.len();
    if n == 0 {
        return (Vec::new(), Stats::default());
    }
    let eligible: Vec<bool> = messages.iter().map(|m| m.root.is_none()).collect();
    let mut stats = Stats::default();
    let mut bounds = if n < 2 * p.min_gap {
        short_chat(messages, p)
    } else {
        // In slow chats the score of a long pause does not stand out; days of silence end a
        // conversation regardless.
        let (scores, s) = scores_and_stats(vectors, messages, p);
        stats = s;
        let mut b = pick_peaks_above(&scores, &eligible, stats.threshold, p);
        for (b, long) in b.iter_mut().zip(pauses_over(messages, p.force_pause)) {
            *b |= long;
        }
        b
    };
    for (b, &ok) in bounds.iter_mut().zip(&eligible) {
        *b &= ok;
    }
    bounds[0] = true;
    (bounds, stats)
}

/// Too few messages for block statistics: split only at long pauses (6 h+).
fn short_chat(messages: &[Message], p: &Params) -> Vec<bool> {
    time_evidence(messages, p)
        .iter()
        .map(|&t| t >= 1.0)
        .collect()
}

/// Gaps on each side of a re-scored range that its similarity, smoothing and depth see.
const CONTEXT: usize = 40;

/// Boundaries in `from..to` found again after messages there changed, with the last full
/// analysis's `stats`; boundaries outside stay, and new ones keep `min_gap` from them.
/// `bounds` has one flag per message.
pub fn rescore(
    vectors: &Rows,
    messages: &[Message],
    p: &Params,
    stats: &Stats,
    bounds: &mut [bool],
    from: usize,
    to: usize,
) {
    let n = messages.len();
    if n == 0 {
        return;
    }
    let eligible = |i: usize| messages[i].root.is_none();
    if n < 2 * p.min_gap || stats.depth_std == 0.0 {
        let short = short_chat(messages, p);
        for i in 0..n {
            bounds[i] = short[i] && eligible(i);
        }
        bounds[0] = true;
        return;
    }
    let (from, to) = (from.max(1), to.min(n));
    if from >= to {
        return;
    }
    // Similarity, smoothing and depth over the range with context on both sides. `sim[k]`
    // is gap `lo + k`.
    let (lo, hi) = (from.saturating_sub(CONTEXT).max(1), (to + CONTEXT).min(n));
    let sim: Vec<f64> = (lo..hi)
        .map(|i| gap_similarity(vectors, messages, p, i))
        .collect();
    let sim = moving_average(&sim, p.smooth);
    let d = depth_in(&sim);
    let t = time_evidence(messages, p);
    let score = |i: usize| stats.score(d[i - lo], t[i], p);

    bounds[from..to].iter_mut().for_each(|b| *b = false);
    let mut order: Vec<usize> = (from..to).collect();
    order.sort_by(|&x, &y| score(y).total_cmp(&score(x)));
    for i in order {
        if !eligible(i) || score(i) <= stats.threshold {
            continue;
        }
        let (x, y) = (
            (i + 1).saturating_sub(p.min_gap).max(1),
            (i + p.min_gap).min(n),
        );
        if bounds[x..y].iter().any(|&b| b) {
            continue;
        }
        bounds[i] = true;
    }
    let long = pauses_over(messages, p.force_pause);
    for i in from..to {
        bounds[i] |= long[i] && eligible(i);
    }
    bounds[0] = true;
}

/// The block similarity at gap `i` (see [`block_similarity`]).
fn gap_similarity(vectors: &Rows, messages: &[Message], p: &Params, i: usize) -> f64 {
    let n = messages.len();
    let (a, b) = (i.saturating_sub(p.block), (i + p.block).min(n));
    let w = weights(&messages[a..b], p);
    let mut left = vec![0.0f64; vectors.dim];
    let mut right = vec![0.0f64; vectors.dim];
    for (k, &w) in w.iter().enumerate() {
        let side = if a + k < i { &mut left } else { &mut right };
        for (s, &v) in side.iter_mut().zip(vectors.row(a + k)) {
            *s += w * f64::from(v);
        }
    }
    let dot: f64 = left.iter().zip(&right).map(|(l, r)| l * r).sum();
    let norm = |v: &[f64]| v.iter().map(|x| x * x).sum::<f64>().sqrt();
    dot / (norm(&left) * norm(&right)).max(1e-12)
}

/// [`depth`] over a stretch of gaps that doesn't start at gap 0.
fn depth_in(sim: &[f64]) -> Vec<f64> {
    let n = sim.len();
    (0..n)
        .map(|i| {
            let mut left = sim[i];
            let mut j = i;
            while j > 0 && sim[j - 1] >= left {
                left = sim[j - 1];
                j -= 1;
            }
            let mut right = sim[i];
            let mut j = i + 1;
            while j < n && sim[j] >= right {
                right = sim[j];
                j += 1;
            }
            (left - sim[i]) + (right - sim[i])
        })
        .collect()
}

/// Whether the pause before each message is longer than `seconds` (true for the first).
pub fn pauses_over(messages: &[Message], seconds: f64) -> Vec<bool> {
    (0..messages.len())
        .map(|i| i == 0 || (messages[i].at - messages[i - 1].at) as f64 / 1000.0 > seconds)
        .collect()
}

#[cfg(test)]
#[path = "segment_tests.rs"]
mod tests;
