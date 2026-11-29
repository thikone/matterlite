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
