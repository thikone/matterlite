// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

fn docs(texts: &[&str]) -> Vec<Vec<String>> {
    texts
        .iter()
        .map(|t| t.split_whitespace().map(str::to_owned).collect())
        .collect()
}

#[test]
fn tfidf_is_smooth_sublinear_and_normalised() {
    let x = tfidf(&docs(&["pump pump valve", "pump tank", "valve once"]), 2);
    assert_eq!(x.vocabulary, ["pump", "valve"]);
    let row: Vec<(usize, f64)> = x.row(0).collect();
    // idf(pump) = ln(4/3) + 1, idf(valve) the same; tf(pump) = 1 + ln 2.
    let idf = (4.0f64 / 3.0).ln() + 1.0;
    let (a, b) = ((1.0 + 2f64.ln()) * idf, idf);
    let norm = (a * a + b * b).sqrt();
    assert!((row[0].1 - a / norm).abs() < 1e-12 && (row[1].1 - b / norm).abs() < 1e-12);
    assert_eq!(x.row(2).collect::<Vec<_>>(), [(1, 1.0)]);
}

#[test]
fn the_svd_of_a_low_rank_matrix_keeps_its_geometry() {
    // Three groups of documents over disjoint words: rank 3.
    let texts: Vec<String> = (0..30)
        .map(|i| match i % 3 {
            0 => "alpha beta gamma alpha",
            1 => "delta epsilon delta",
            _ => "zeta eta theta theta eta",
        })
        .map(str::to_owned)
        .collect();
    let refs: Vec<&str> = texts.iter().map(String::as_str).collect();
    let rows = lexical(&docs(&refs), 3);
    assert_eq!(rows.dim, 3);
    let cos = |a: usize, b: usize| -> f32 {
        rows.row(a)
            .iter()
            .zip(rows.row(b))
            .map(|(x, y)| x * y)
            .sum()
    };
    assert!((cos(0, 3) - 1.0).abs() < 1e-5);
    assert!(cos(0, 1).abs() < 1e-5 && cos(1, 2).abs() < 1e-5);
}

#[test]
fn jacobi_finds_the_eigenvalues() {
    let (values, vectors) = symmetric_eigen(vec![2.0, 1.0, 0.0, 1.0, 2.0, 0.0, 0.0, 0.0, 5.0], 3);
    let mut sorted = values.clone();
    sorted.sort_by(f64::total_cmp);
    for (got, want) in sorted.iter().zip([1.0, 3.0, 5.0]) {
        assert!((got - want).abs() < 1e-12);
    }
    // A v = λ v for each column.
    let a = [2.0, 1.0, 0.0, 1.0, 2.0, 0.0, 0.0, 0.0, 5.0];
    for e in 0..3 {
        for i in 0..3 {
            let av: f64 = (0..3).map(|j| a[i * 3 + j] * vectors[j * 3 + e]).sum();
            assert!((av - values[e] * vectors[i * 3 + e]).abs() < 1e-10);
        }
    }
}

#[test]
fn a_folded_message_lands_where_the_fit_put_it() {
    let texts: Vec<String> = (0..40)
        .map(|i| match i % 4 {
            0 => "pump valve tank pump",
            1 => "pizza cheese menu",
            2 => "garden hedge frost hedge",
            _ => "pump tank leak",
        })
        .map(str::to_owned)
        .collect();
    let refs: Vec<&str> = texts.iter().map(String::as_str).collect();
    let docs = docs(&refs);
    let (rows, model) = fit_lexical(&docs, 128);
    for i in [0, 1, 2, 3] {
        let folded = model.fold(&docs[i]);
        let cos: f32 = folded.iter().zip(rows.row(i)).map(|(a, b)| a * b).sum();
        assert!((cos - 1.0).abs() < 1e-4, "message {i}: {cos}");
    }
    // Unknown words give no direction.
    assert!(model.fold(&["zebra".to_owned()]).iter().all(|&v| v == 0.0));
}
