// SPDX-License-Identifier: AGPL-3.0-only

//! Topics of a chat's segments: centred segment vectors, Ward clustering cut into specific
//! and broad topics, episodes, topic confidence, and matching new clusters to old ones
//! (`sense/label.py`, `sense/fixed_labels.py`; MatterLite-Sense.md §9.4, §11.4).

use std::collections::HashMap;

use crate::vectors::Rows;

/// A run of messages `start..end` (exclusive).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub start: usize,
    pub end: usize,
}

impl Span {
    pub fn len(&self) -> usize {
        self.end - self.start
    }

    pub fn is_empty(&self) -> bool {
        self.start == self.end
    }
}

/// The segments of boundaries `bounds` (true where a segment starts).
pub fn spans(bounds: &[bool]) -> Vec<Span> {
    let mut starts: Vec<usize> = (0..bounds.len()).filter(|&i| bounds[i]).collect();
    if starts.first() != Some(&0) && !bounds.is_empty() {
        starts.insert(0, 0);
    }
    starts
        .iter()
        .enumerate()
        .map(|(k, &start)| Span {
            start,
            end: starts.get(k + 1).copied().unwrap_or(bounds.len()),
        })
        .collect()
}

fn normalise(v: &mut [f64]) {
    let norm = v.iter().map(|x| x * x).sum::<f64>().sqrt().max(1e-12);
    v.iter_mut().for_each(|x| *x /= norm);
}

fn dot(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

/// Per segment, the normalised weighted sum of its message vectors.
pub fn segment_vectors(spans: &[Span], vectors: &Rows, weights: &[f64]) -> Vec<Vec<f64>> {
    spans
        .iter()
        .map(|span| {
            let mut v = vec![0.0; vectors.dim];
            for (i, &w) in weights.iter().enumerate().take(span.end).skip(span.start) {
                for (x, &e) in v.iter_mut().zip(vectors.row(i)) {
                    *x += w * f64::from(e);
                }
            }
            normalise(&mut v);
            v
        })
        .collect()
}

/// Segment vectors after subtracting the chat's weighted mean message vector. Without
/// centring, the shared direction (tone, the two people's style) dominates cosine similarity
/// and topics group by how people talk rather than what about.
pub fn centred_vectors(spans: &[Span], vectors: &Rows, weights: &[f64]) -> Vec<Vec<f64>> {
    let mean = weighted_mean(vectors, weights);
    spans
        .iter()
        .map(|&span| centred_vector(span, vectors, weights, &mean))
        .collect()
}

/// The chat's weighted mean message vector, which [`centred_vector`] subtracts.
pub fn weighted_mean(vectors: &Rows, weights: &[f64]) -> Vec<f64> {
    let mut mean = vec![0.0; vectors.dim];
    for (i, &w) in weights.iter().enumerate() {
        for (m, &e) in mean.iter_mut().zip(vectors.row(i)) {
            *m += w * f64::from(e);
        }
    }
    let total: f64 = weights.iter().sum();
    mean.iter_mut().for_each(|m| *m /= total.max(1e-12));
    mean
}

/// A segment's vector after subtracting the chat's `mean`, normalised.
pub fn centred_vector(span: Span, vectors: &Rows, weights: &[f64], mean: &[f64]) -> Vec<f64> {
    let mut v = vec![0.0; vectors.dim];
    for (i, &w) in weights.iter().enumerate().take(span.end).skip(span.start) {
        for ((x, &e), m) in v.iter_mut().zip(vectors.row(i)).zip(mean) {
            *x += w * (f64::from(e) - m);
        }
    }
    normalise(&mut v);
    v
}

/// The index of the centroid nearest to `v` (cosine), skipping topics without one.
pub fn nearest(v: &[f64], centroids: &[Option<Vec<f64>>]) -> Option<usize> {
    let mut best: Option<(usize, f64)> = None;
    for (t, c) in centroids.iter().enumerate() {
        if let Some(c) = c {
            let sim = dot(v, c);
            if best.is_none_or(|(_, b)| sim > b) {
                best = Some((t, sim));
            }
        }
    }
    best.map(|(t, _)| t)
}

/// A merge of a Ward tree: the two clusters (leaves `0..n`, merge `k` makes cluster `n + k`
/// in the order of [`ward`]'s result) and the merge's height.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Merge {
    pub a: usize,
    pub b: usize,
    pub height: f64,
}

/// Ward's minimum-variance linkage over `points` (Euclidean), by the nearest-neighbour chain;
/// merges sorted by height, like `scipy.cluster.hierarchy.linkage(method="ward")`.
pub fn ward(points: &[Vec<f64>]) -> Vec<Merge> {
    let n = points.len();
    if n < 2 {
        return Vec::new();
    }
    // Squared distances, condensed (i < j); Lance-Williams on squared distances is exact.
    let at = |i: usize, j: usize| -> usize {
        let (i, j) = if i < j { (i, j) } else { (j, i) };
        i * n - i * (i + 1) / 2 + (j - i - 1)
    };
    let mut dist = vec![0.0f64; n * (n - 1) / 2];
    for i in 0..n {
        for j in i + 1..n {
            let d: f64 = points[i]
                .iter()
                .zip(&points[j])
                .map(|(x, y)| (x - y) * (x - y))
                .sum();
            dist[at(i, j)] = d;
        }
    }
    let mut size = vec![1usize; n];
    let mut active = vec![true; n];
    // The cluster id (leaf or merge) that slot i holds now.
    let mut id: Vec<usize> = (0..n).collect();
    let mut merges: Vec<(usize, usize, f64)> = Vec::with_capacity(n - 1);
    let mut chain: Vec<usize> = Vec::new();
    for _ in 0..n - 1 {
        if chain.is_empty() {
            chain.push((0..n).find(|&i| active[i]).expect("an active cluster"));
        }
        let (x, y) = loop {
            let a = *chain.last().expect("chain");
            let previous = chain.len().checked_sub(2).map(|k| chain[k]);
            // The nearest active cluster to a; the previous link wins ties, so the chain ends.
            let mut best = previous;
            let mut best_d = previous.map_or(f64::INFINITY, |p| dist[at(a, p)]);
            for c in 0..n {
                if c != a && active[c] && dist[at(a, c)] < best_d {
                    best = Some(c);
                    best_d = dist[at(a, c)];
                }
            }
            let b = best.expect("another active cluster");
            if Some(b) == previous {
                chain.pop();
                chain.pop();
                break (a, b);
            }
            chain.push(b);
        };
        let d_xy = dist[at(x, y)];
        merges.push((id[x].min(id[y]), id[x].max(id[y]), d_xy.max(0.0).sqrt()));
        // y joins x's slot.
        let (nx, ny) = (size[x] as f64, size[y] as f64);
        for c in 0..n {
            if c == x || c == y || !active[c] {
                continue;
            }
            let nc = size[c] as f64;
            let d = ((nx + nc) * dist[at(c, x)] + (ny + nc) * dist[at(c, y)] - nc * d_xy)
                / (nx + ny + nc);
            dist[at(c, x)] = d;
        }
        active[y] = false;
        size[x] += size[y];
        id[x] = n + merges.len() - 1;
    }
    // Sort by height and renumber the merged clusters to their sorted positions.
    let mut order: Vec<usize> = (0..merges.len()).collect();
    order.sort_by(|&a, &b| merges[a].2.total_cmp(&merges[b].2));
    let mut position = vec![0; merges.len()];
    for (k, &m) in order.iter().enumerate() {
        position[m] = k;
    }
    let renumber = |c: usize| if c < n { c } else { n + position[c - n] };
    order
        .iter()
        .map(|&m| {
            let (a, b, height) = merges[m];
            let (a, b) = (renumber(a), renumber(b));
            Merge {
                a: a.min(b),
                b: a.max(b),
                height,
            }
        })
        .collect()
}

/// Flat clusters of a Ward tree over `n` points: at most `k` (fewer when merges tie at the
/// cut, like `fcluster(…, criterion="maxclust")`), numbered by their first point.
pub fn cut(merges: &[Merge], n: usize, k: usize) -> Vec<usize> {
    let mut parent: Vec<usize> = (0..2 * n).collect();
    fn find(parent: &mut [usize], mut x: usize) -> usize {
        while parent[x] != x {
            parent[x] = parent[parent[x]];
            x = parent[x];
        }
        x
    }
    let applied = n.saturating_sub(k.max(1));
    let limit = applied
        .checked_sub(1)
        .and_then(|last| merges.get(last))
        .map(|m| m.height);
    // Merges are sorted by height: apply them up to the cut's height, ties included.
    for (step, merge) in merges.iter().enumerate() {
        if !limit.is_some_and(|h| step < applied || merge.height <= h) {
            break;
        }
        let made = n + step;
        let (a, b) = (find(&mut parent, merge.a), find(&mut parent, merge.b));
        parent[a] = made;
        parent[b] = made;
    }
    let mut number: HashMap<usize, usize> = HashMap::new();
    (0..n)
        .map(|i| {
            let root = find(&mut parent, i);
            let next = number.len();
            *number.entry(root).or_insert(next)
        })
        .collect()
}

/// How many specific and broad topics a chat with `big` segments of 3+ messages gets:
/// about 2·√big specific ones (at most 60 and a third of the segments), one broad topic per
/// three specific ones (at most 15; as many as specific ones up to 3).
pub fn topic_counts(big: usize, max_specific: usize, max_broad: usize) -> (usize, usize) {
    let specific = ((2.0 * (big as f64).sqrt()).round_ties_even() as usize)
        .min(big / 3)
        .clamp(1, max_specific);
    let broad = if specific <= 3 {
        specific
    } else {
        ((specific as f64 / 3.0).round_ties_even() as usize).clamp(2, max_broad)
    };
    (specific, broad)
}

/// Broad and specific topic per segment from one Ward tree over the centred vectors of the
/// segments with at least `min_messages`; smaller segments join the nearest specific topic.
/// Every specific topic lies inside one broad topic. With fewer than two big segments,
/// everything is topic 0.
pub fn topic_levels(
    spans: &[Span],
    centred: &[Vec<f64>],
    broad: usize,
    specific: usize,
    min_messages: usize,
) -> (Vec<usize>, Vec<usize>) {
    let big: Vec<usize> = (0..spans.len())
        .filter(|&i| spans[i].len() >= min_messages)
        .collect();
    if big.len() < 2 {
        return (vec![0; spans.len()], vec![0; spans.len()]);
    }
    let points: Vec<Vec<f64>> = big.iter().map(|&i| centred[i].clone()).collect();
    let tree = ward(&points);
    let spec_big = cut(&tree, big.len(), specific);
    let broad_big = cut(&tree, big.len(), broad);
    let n_spec = spec_big.iter().max().map_or(0, |m| m + 1);
    let mut spec = vec![usize::MAX; spans.len()];
    let mut parent = vec![0; n_spec];
    let dim = centred[0].len();
    let mut centroids = vec![vec![0.0; dim]; n_spec];
    for (k, &i) in big.iter().enumerate() {
        spec[i] = spec_big[k];
        parent[spec_big[k]] = broad_big[k];
        for (c, x) in centroids[spec_big[k]].iter_mut().zip(&centred[i]) {
            *c += x;
        }
    }
    centroids.iter_mut().for_each(|c| normalise(c));
    for i in 0..spans.len() {
        if spec[i] == usize::MAX {
            spec[i] = argmax(centroids.iter().map(|c| dot(&centred[i], c)));
        }
    }
    let broad = spec.iter().map(|&t| parent[t]).collect();
    (broad, spec)
}

/// Specific topics inside each label of a chat with a label set (MatterLite-Sense.md §9.4):
/// per label, a Ward tree over its segments with at least `min_messages`, cut into about
/// 2·√ of them ([`topic_counts`]); its smaller segments join the nearest of its topics, and a
/// label with fewer than two big segments is one topic. Numbers go label by label. Returns
/// each segment's topic and each topic's label.
pub fn label_topics(
    spans: &[Span],
    centred: &[Vec<f64>],
    labels: &[usize],
    max_specific: usize,
    min_messages: usize,
) -> (Vec<usize>, Vec<usize>) {
    let mut specific = vec![0; spans.len()];
    let mut parent: Vec<usize> = Vec::new();
    let count = labels.iter().max().map_or(0, |m| m + 1);
    for label in 0..count {
        let members: Vec<usize> = (0..spans.len()).filter(|&i| labels[i] == label).collect();
        if members.is_empty() {
            continue;
        }
        let big: Vec<usize> = members
            .iter()
            .copied()
            .filter(|&i| spans[i].len() >= min_messages)
            .collect();
        let first = parent.len();
        if big.len() < 2 {
            members.iter().for_each(|&i| specific[i] = first);
            parent.push(label);
            continue;
        }
        let (n, _) = topic_counts(big.len(), max_specific, max_specific);
        let points: Vec<Vec<f64>> = big.iter().map(|&i| centred[i].clone()).collect();
        let cuts = cut(&ward(&points), big.len(), n.max(1));
        let topics = cuts.iter().max().map_or(0, |m| m + 1);
        let dim = centred[0].len();
        let mut centroids = vec![vec![0.0; dim]; topics];
        for (k, &i) in big.iter().enumerate() {
            specific[i] = first + cuts[k];
            centroids[cuts[k]]
                .iter_mut()
                .zip(&centred[i])
                .for_each(|(c, x)| *c += x);
        }
        centroids.iter_mut().for_each(|c| normalise(c));
        for &i in &members {
            if spans[i].len() < min_messages {
                specific[i] = first + argmax(centroids.iter().map(|c| dot(&centred[i], c)));
            }
        }
        parent.extend(std::iter::repeat_n(label, topics));
    }
    (specific, parent)
}

fn argmax(values: impl Iterator<Item = f64>) -> usize {
    let mut best = (0, f64::NEG_INFINITY);
    for (i, v) in values.enumerate() {
        if v > best.1 {
            best = (i, v);
        }
    }
    best.0
}

/// A run of consecutive segments on one topic: the rows of the Outline.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Episode {
    pub first: usize,
    /// Inclusive.
    pub last: usize,
    pub topic: usize,
}

/// Episodes of `topic` (per segment): interruptions of up to `max_gap` messages don't end a
/// run if the topic resumes right after; a pause of more than `max_pause` seconds before a
/// segment (`pause_before`) does, so a small chat with one topic still splits into its
/// separate conversations.
pub fn episodes(
    topic: &[usize],
    sizes: &[usize],
    pause_before: &[f64],
    max_gap: usize,
    max_pause: f64,
) -> Vec<Episode> {
    let n = topic.len();
    let mut out = Vec::new();
    let mut i = 0;
    while i < n {
        let mut j = i;
        let mut k = i + 1;
        while k < n {
            if topic[k] == topic[i] && pause_before[k] <= max_pause {
                j = k;
                k += 1;
                continue;
            }
            // Skip a short interruption if the topic resumes right after it.
            let (mut gap, mut m) = (0, k);
            while m < n
                && topic[m] != topic[i]
                && gap + sizes[m] <= max_gap
                && pause_before[m] <= max_pause
            {
                gap += sizes[m];
                m += 1;
            }
            if m < n && topic[m] == topic[i] && m > k && pause_before[m] <= max_pause {
                k = m;
                continue;
            }
            break;
        }
        out.push(Episode {
            first: i,
            last: j,
            topic: topic[i],
        });
        i = j + 1;
    }
    out
}

/// Per segment, the similarity of its vector (centred on the segments' mean) to the centre of
/// the other segments of its topic (`fixed_labels.topic_confidence`).
pub fn topic_confidence(vectors: &[Vec<f64>], topic: &[usize]) -> Vec<f64> {
    let n = vectors.len();
    if n == 0 {
        return Vec::new();
    }
    let dim = vectors[0].len();
    let mut mean = vec![0.0; dim];
    for v in vectors {
        mean.iter_mut().zip(v).for_each(|(m, x)| *m += x / n as f64);
    }
    let centred: Vec<Vec<f64>> = vectors
        .iter()
        .map(|v| {
            let mut c: Vec<f64> = v.iter().zip(&mean).map(|(x, m)| x - m).collect();
            normalise(&mut c);
            c
        })
        .collect();
    let topics = topic.iter().max().map_or(0, |m| m + 1);
    let mut totals = vec![vec![0.0; dim]; topics];
    for (v, &t) in centred.iter().zip(topic) {
        totals[t].iter_mut().zip(v).for_each(|(s, x)| *s += x);
    }
    centred
        .iter()
        .zip(topic)
        .map(|(v, &t)| {
            let others: Vec<f64> = totals[t].iter().zip(v).map(|(s, x)| s - x).collect();
            let norm = others.iter().map(|x| x * x).sum::<f64>().sqrt().max(1e-12);
            dot(v, &others) / norm
        })
        .collect()
}

/// 0, 1, 2 for the chat's low, middle and high third of `score` (ties by position). Raw
/// scores differ between chats and methods; ranks within the chat don't.
pub fn thirds(score: &[f64]) -> Vec<u8> {
    let n = score.len();
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by(|&a, &b| score[a].total_cmp(&score[b]));
    let mut out = vec![0; n];
    for (rank, &i) in order.iter().enumerate() {
        out[i] = (rank * 3 / n.max(1)).min(2) as u8;
    }
    out
}

/// New cluster numbers mapped to old ones by message overlap, largest overlap first, so lanes,
/// colours and names stay put (MatterLite-Sense.md §11.4). `old` and `new` give each message's
/// cluster (`None` where it had none). Clusters without a match take the smallest numbers
/// left free, in order of their first message.
pub fn match_clusters(old: &[Option<usize>], new: &[usize], old_count: usize) -> Vec<usize> {
    let new_count = new.iter().max().map_or(0, |m| m + 1);
    let mut overlap: HashMap<(usize, usize), usize> = HashMap::new();
    for (o, &c) in old.iter().zip(new) {
        if let Some(o) = *o {
            *overlap.entry((c, o)).or_default() += 1;
        }
    }
    let mut pairs: Vec<((usize, usize), usize)> = overlap.into_iter().collect();
    pairs.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    let old_count = old
        .iter()
        .flatten()
        .map(|o| o + 1)
        .fold(old_count, usize::max);
    let mut map = vec![usize::MAX; new_count];
    let mut used = vec![false; old_count];
    for ((c, o), _) in pairs {
        if map[c] == usize::MAX && !used[o] {
            map[c] = o;
            used[o] = true;
        }
    }
    let mut taken: Vec<bool> = vec![false; old_count.max(new_count) + new_count];
    map.iter()
        .filter(|&&o| o != usize::MAX)
        .for_each(|&o| taken[o] = true);
    for &c in new {
        if map[c] == usize::MAX {
            let free = taken.iter().position(|&t| !t).expect("a free number");
            map[c] = free;
            taken[free] = true;
        }
    }
    map
}

#[cfg(test)]
#[path = "topics_tests.rs"]
mod tests;
