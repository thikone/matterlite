// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

const MINUTE: i64 = 60_000;

fn message(n: usize, at: i64, text: &str) -> Message {
    Message {
        id: format!("p{n}").into(),
        at,
        user: "Ann".into(),
        text: text.into(),
        root: None,
    }
}

#[test]
fn depth_measures_the_dip_below_both_peaks() {
    let sim = [1.0, 0.9, 0.5, 0.8, 0.6, 0.7];
    let d = depth(&sim);
    assert_eq!(d[0], 0.0);
    // At 2: left peak 0.9, right peak 0.8.
    assert!((d[2] - (0.4 + 0.3)).abs() < 1e-12);
    // At 4: left peak 0.8 (it doesn't climb past 0.5), right 0.7.
    assert!((d[4] - (0.2 + 0.1)).abs() < 1e-12);
    assert_eq!(moving_average(&[1.0, 2.0, 6.0], 1), [1.5, 3.0, 4.0]);
}

#[test]
fn peaks_keep_their_distance_and_skip_replies() {
    let p = Params::default();
    let mut s = vec![0.0; 20];
    s[5] = 10.0;
    s[7] = 9.0; // within min_gap of 5
    s[12] = 8.0;
    let all = vec![true; 20];
    let taken = pick_peaks(&s, &all, &p);
    let at: Vec<usize> = (0..20).filter(|&i| taken[i]).collect();
    assert_eq!(at, [0, 5, 12]);
    // A reply at 5: the next best gap is taken instead.
    let mut eligible = all.clone();
    eligible[5] = false;
    let taken = pick_peaks(&s, &eligible, &p);
    assert_eq!(
        (0..20).filter(|&i| taken[i]).collect::<Vec<_>>(),
        [0, 7, 12]
    );
}

#[test]
fn a_short_chat_splits_at_long_pauses_only() {
    let p = Params::default();
    let messages = vec![
        message(0, 0, "a b c"),
        message(1, MINUTE, "d e f"),
        message(2, 7 * 60 * MINUTE, "g h"),
    ];
    let vectors = Rows::from_rows(&[vec![1.0, 0.0], vec![0.0, 1.0], vec![1.0, 0.0]]);
    assert_eq!(segment(&vectors, &messages, &p), [true, false, true]);
    assert_eq!(weights(&messages, &p), [0.5, 0.5, 2.0 / 6.0]);
}

/// A chat of `n` messages on four subjects in turn, 30 messages each.
fn long_chat(n: usize) -> (Vec<Message>, Rows) {
    let messages: Vec<Message> = (0..n)
        .map(|i| message(i, i as i64 * MINUTE, "some words for a full weight"))
        .collect();
    let rows: Vec<Vec<f32>> = (0..n)
        .map(|i| {
            let mut row = vec![((i * 7) % 5) as f32 * 0.05; 4];
            row[(i / 30) % 4] = 1.0;
            row
        })
        .collect();
    (messages, Rows::from_rows(&rows))
}

#[test]
fn rescoring_a_range_finds_what_a_full_analysis_finds() {
    let p = Params::default();
    let (messages, vectors) = long_chat(240);
    let (full, stats) = segment_and_stats(&vectors, &messages, &p);
    assert_eq!(
        (0..240).filter(|&i| full[i]).collect::<Vec<_>>(),
        [0, 30, 60, 90, 120, 150, 180, 210]
    );
    // Forget the boundaries of a stretch and score it again.
    let mut bounds = full.clone();
    rescore(&vectors, &messages, &p, &stats, &mut bounds, 100, 170);
    assert_eq!(bounds, full);
    // A boundary next to the range keeps its distance.
    let mut bounds = full.clone();
    bounds[118] = true;
    bounds[120] = false;
    rescore(&vectors, &messages, &p, &stats, &mut bounds, 119, 125);
    assert!(bounds[118] && !bounds[120]);
}
