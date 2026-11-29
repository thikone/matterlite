// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

/// Ward by brute force: merge the pair with the smallest increase in variance each step.
fn brute_ward(points: &[Vec<f64>]) -> Vec<f64> {
    let mut clusters: Vec<Vec<usize>> = (0..points.len()).map(|i| vec![i]).collect();
    let centroid = |c: &[usize]| -> Vec<f64> {
        let mut m = vec![0.0; points[0].len()];
        for &i in c {
            m.iter_mut()
                .zip(&points[i])
                .for_each(|(m, x)| *m += x / c.len() as f64);
        }
        m
    };
    let mut heights = Vec::new();
    while clusters.len() > 1 {
        let mut best = (0, 1, f64::INFINITY);
        for a in 0..clusters.len() {
            for b in a + 1..clusters.len() {
                let (ca, cb) = (centroid(&clusters[a]), centroid(&clusters[b]));
                let (na, nb) = (clusters[a].len() as f64, clusters[b].len() as f64);
                let d2: f64 = ca.iter().zip(&cb).map(|(x, y)| (x - y) * (x - y)).sum();
                // Ward's distance: sqrt(2 na nb / (na + nb)) · |ca − cb|.
                let d = (2.0 * na * nb / (na + nb) * d2).sqrt();
                if d < best.2 {
                    best = (a, b, d);
                }
            }
        }
        let merged = clusters.remove(best.1);
        clusters[best.0].extend(merged);
        heights.push(best.2);
    }
    heights.sort_by(f64::total_cmp);
    heights
}

fn points() -> Vec<Vec<f64>> {
    // A fixed scatter around three centres.
    let mut state = 12345u64;
    let mut next = || {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((state >> 33) as f64 / (1u64 << 31) as f64) - 0.5
    };
    (0..24)
        .map(|i| {
            let centre = [(0.0, 0.0), (3.0, 0.0), (0.0, 4.0)][i % 3];
            vec![centre.0 + next(), centre.1 + next(), next()]
        })
        .collect()
}

#[test]
fn ward_matches_brute_force_and_cuts_into_its_groups() {
    let points = points();
    let tree = ward(&points);
    let heights: Vec<f64> = tree.iter().map(|m| m.height).collect();
    for (got, want) in heights.iter().zip(brute_ward(&points)) {
        assert!((got - want).abs() < 1e-9, "{got} vs {want}");
    }
    let three = cut(&tree, points.len(), 3);
    for i in 0..points.len() {
        assert_eq!(three[i], three[i % 3], "point {i}");
    }
    assert_eq!(&three[..3], [0, 1, 2]);
    assert!(cut(&tree, points.len(), 1).iter().all(|&c| c == 0));
    assert_eq!(cut(&tree, points.len(), 100), (0..24).collect::<Vec<_>>());
}

#[test]
fn topic_counts_scale_with_the_chat() {
    assert_eq!(topic_counts(2, 60, 15), (1, 1));
    assert_eq!(topic_counts(9, 60, 15), (3, 3));
    assert_eq!(topic_counts(100, 60, 15), (20, 7));
    assert_eq!(topic_counts(5000, 60, 15), (60, 15));
}

#[test]
fn episodes_skip_short_interruptions_but_not_long_pauses() {
    let topic = [0, 0, 1, 0, 2, 2, 2, 0];
    let sizes = [5, 5, 3, 5, 6, 6, 6, 5];
    let pause = [0.0; 8];
    let got = episodes(&topic, &sizes, &pause, 10, 3.0 * 86400.0);
    let rows: Vec<(usize, usize, usize)> = got.iter().map(|e| (e.first, e.last, e.topic)).collect();
    assert_eq!(rows, [(0, 3, 0), (4, 6, 2), (7, 7, 0)]);
    let mut pause = pause;
    pause[1] = 4.0 * 86400.0;
    let got = episodes(&topic, &sizes, &pause, 10, 3.0 * 86400.0);
    assert_eq!((got[0].first, got[0].last), (0, 0));
}

#[test]
fn thirds_rank_within_the_chat() {
    assert_eq!(thirds(&[0.3, 0.1, 0.9, 0.5, 0.2, 0.7]), [1, 0, 2, 1, 0, 2]);
    assert_eq!(thirds(&[0.5]), [0]);
    assert_eq!(thirds(&[0.5, 0.5]), [0, 1]);
}

#[test]
fn matched_clusters_keep_their_numbers() {
    let old = [Some(0), Some(0), Some(1), Some(1), Some(2), None];
    // The new run calls them 1, 1, 0, 0 and finds a new one.
    let new = [1, 1, 0, 0, 2, 3];
    assert_eq!(match_clusters(&old, &new, 3), [1, 0, 2, 3]);
    assert_eq!(match_clusters(&[None, None], &[0, 1], 0), [0, 1]);
    // Topics 0 and 1 are gone; the new one takes the smallest free number.
    assert_eq!(match_clusters(&[Some(2), Some(2)], &[0, 1], 3), [2, 0]);
}

#[test]
fn topic_confidence_is_closeness_to_the_rest_of_the_topic() {
    let v = vec![
        vec![1.0, 0.1],
        vec![1.0, -0.1],
        vec![-1.0, 0.0],
        vec![-1.0, 0.2],
        vec![1.0, 0.0],
        vec![-1.0, -0.1],
    ];
    let c = topic_confidence(&v, &[0, 0, 1, 1, 1, 1]);
    assert!(c[0] > 0.9 && c[2] > 0.0);
    // The odd one out in topic 1 is the least confident.
    assert!(c[4] < 0.0);
}
