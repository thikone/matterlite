// SPDX-License-Identifier: AGPL-3.0-only

//! Message vectors without a model: TF-IDF over terms reduced by truncated SVD fitted on the
//! chat (`sense/embed.py`, `lexical`; MatterLite-Sense.md §9.2).
//!
//! The TF-IDF matrix is scikit-learn's `TfidfVectorizer(sublinear_tf=True, min_df=2)`: smooth
//! idf, l2-normalised rows. The SVD is randomised (Halko et al.), as scikit-learn's
//! `TruncatedSVD`: Gaussian test matrix with 10 extra columns, 5 power iterations, each
//! orthonormalised; the small problem is solved by Jacobi on `B Bᵀ`.

use std::collections::HashMap;

/// Vectors of equal length, one per row. A chat with too few words has vectors of length 0,
/// so the rows are counted, not derived from the data.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Rows {
    pub dim: usize,
    pub data: Vec<f32>,
    count: usize,
}

impl Rows {
    pub fn new(dim: usize) -> Rows {
        Rows {
            dim,
            data: Vec::new(),
            count: 0,
        }
    }

    /// `count` rows of zeros.
    pub fn zeros(count: usize, dim: usize) -> Rows {
        Rows {
            dim,
            data: vec![0.0; count * dim],
            count,
        }
    }

    pub fn from_rows(rows: &[Vec<f32>]) -> Rows {
        let dim = rows.first().map_or(0, Vec::len);
        let mut out = Rows::new(dim);
        for row in rows {
            out.push(row);
        }
        out
    }

    pub fn len(&self) -> usize {
        self.count
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn row(&self, i: usize) -> &[f32] {
        &self.data[i * self.dim..(i + 1) * self.dim]
    }

    pub fn push(&mut self, row: &[f32]) {
        assert_eq!(row.len(), self.dim, "row length");
        self.data.extend_from_slice(row);
        self.count += 1;
    }
}

/// Sparse rows (CSR) over a vocabulary.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sparse {
    /// Terms by column, sorted.
    pub vocabulary: Vec<String>,
    pub indptr: Vec<usize>,
    pub indices: Vec<usize>,
    pub values: Vec<f64>,
}

impl Sparse {
    pub fn rows(&self) -> usize {
        self.indptr.len() - 1
    }

    pub fn row(&self, i: usize) -> impl Iterator<Item = (usize, f64)> + '_ {
        let range = self.indptr[i]..self.indptr[i + 1];
        self.indices[range.clone()]
            .iter()
            .copied()
            .zip(self.values[range].iter().copied())
    }
}

/// TF-IDF rows of `docs` (the terms of each message), keeping terms in at least `min_df` docs.
pub fn tfidf(docs: &[Vec<String>], min_df: usize) -> Sparse {
    let mut df: HashMap<&str, usize> = HashMap::new();
    for doc in docs {
        let mut seen: Vec<&str> = doc.iter().map(String::as_str).collect();
        seen.sort_unstable();
        seen.dedup();
        for term in seen {
            *df.entry(term).or_default() += 1;
        }
    }
    let mut vocabulary: Vec<&str> = df
        .iter()
        .filter(|&(_, &n)| n >= min_df)
        .map(|(&term, _)| term)
        .collect();
    vocabulary.sort_unstable();
    let column: HashMap<&str, usize> = vocabulary
        .iter()
        .enumerate()
        .map(|(j, &t)| (t, j))
        .collect();
    let n = docs.len() as f64;
    let idf: Vec<f64> = vocabulary
        .iter()
        .map(|term| ((1.0 + n) / (1.0 + df[term] as f64)).ln() + 1.0)
        .collect();

    let mut out = Sparse {
        vocabulary: vocabulary.iter().map(|&t| t.to_owned()).collect(),
        indptr: vec![0],
        ..Sparse::default()
    };
    for doc in docs {
        let mut counts: HashMap<usize, usize> = HashMap::new();
        for term in doc {
            if let Some(&j) = column.get(term.as_str()) {
                *counts.entry(j).or_default() += 1;
            }
        }
        let mut row: Vec<(usize, f64)> = counts
            .into_iter()
            .map(|(j, count)| (j, (1.0 + (count as f64).ln()) * idf[j]))
            .collect();
        row.sort_unstable_by_key(|&(j, _)| j);
        let norm = row.iter().map(|(_, v)| v * v).sum::<f64>().sqrt();
        for (j, v) in row {
            out.indices.push(j);
            out.values.push(if norm > 0.0 { v / norm } else { v });
        }
        out.indptr.push(out.indices.len());
    }
    out
}

/// The no-model message vectors: TF-IDF of `docs`, reduced to at most `dims` dimensions,
/// l2-normalised.
pub fn lexical(docs: &[Vec<String>], dims: usize) -> Rows {
    fit_lexical(docs, dims).0
}

/// [`lexical`] and the fitted model, which gives new messages vectors in the same space
/// until the next fit (MatterLite-Sense.md §9.2).
pub fn fit_lexical(docs: &[Vec<String>], dims: usize) -> (Rows, LexicalModel) {
    let x = tfidf(docs, 2);
    let k = dims.min(x.vocabulary.len().saturating_sub(1));
    let Svd { mut rows, basis } = truncated_svd(&x, k, 0);
    normalise_rows(&mut rows);
    let n = x.rows() as f64;
    let mut df = vec![0usize; x.vocabulary.len()];
    x.indices.iter().for_each(|&j| df[j] += 1);
    let model = LexicalModel {
        idf: df
            .iter()
            .map(|&df| ((1.0 + n) / (1.0 + df as f64)).ln() + 1.0)
            .collect(),
        columns: x
            .vocabulary
            .into_iter()
            .enumerate()
            .map(|(j, term)| (term, j))
            .collect(),
        basis,
        dim: k,
    };
    (rows, model)
}

/// A fitted TF-IDF vocabulary and SVD basis.
#[derive(Clone, Debug, Default)]
pub struct LexicalModel {
    columns: HashMap<String, usize>,
    idf: Vec<f64>,
    /// V (d×k, row-major): `X·V = U·Σ`.
    basis: Vec<f64>,
    dim: usize,
}

impl LexicalModel {
    /// The vector of a message with `terms`, as if it had been in the fit (terms the fit
    /// didn't keep are left out). Zero when none is known.
    pub fn fold(&self, terms: &[String]) -> Vec<f32> {
        let mut counts: HashMap<usize, usize> = HashMap::new();
        for term in terms {
            if let Some(&j) = self.columns.get(term) {
                *counts.entry(j).or_default() += 1;
            }
        }
        let row: Vec<(usize, f64)> = counts
            .into_iter()
            .map(|(j, count)| (j, (1.0 + (count as f64).ln()) * self.idf[j]))
            .collect();
        let norm = row
            .iter()
            .map(|(_, v)| v * v)
            .sum::<f64>()
            .sqrt()
            .max(1e-12);
        let mut out = vec![0.0f64; self.dim];
        for (j, v) in row {
            for (o, b) in out
                .iter_mut()
                .zip(&self.basis[j * self.dim..(j + 1) * self.dim])
            {
                *o += v / norm * b;
            }
        }
        let length = out.iter().map(|v| v * v).sum::<f64>().sqrt().max(1e-12);
        out.iter().map(|v| (v / length) as f32).collect()
    }

    pub fn dim(&self) -> usize {
        self.dim
    }
}

/// A truncated SVD: `U·Σ` per row and the basis V.
pub struct Svd {
    pub rows: Rows,
    /// V (d×k, row-major).
    pub basis: Vec<f64>,
}

/// `U·Σ` of the best rank-`k` approximation of `x`, and V, by randomised SVD.
pub fn truncated_svd(x: &Sparse, k: usize, seed: u64) -> Svd {
    let n = x.rows();
    let d = x.vocabulary.len();
    if k == 0 || n == 0 {
        return Svd {
            rows: Rows::zeros(n, k),
            basis: vec![0.0; d * k],
        };
    }
    let l = (k + 10).min(d).min(n);
    let mut rng = Gaussian::new(seed);
    // Column-major dense matrices: column c of an m×l matrix is `m[c * rows..]`.
    let omega: Vec<f64> = (0..d * l).map(|_| rng.next()).collect();
    let mut q = times(x, &omega, l);
    orthonormalise(&mut q, n, l, 1);
    for step in 0..5 {
        let mut z = transposed_times(x, &q, l);
        orthonormalise(&mut z, d, l, 1);
        q = times(x, &z, l);
        // Twice at the end, so Q is orthonormal to rounding.
        orthonormalise(&mut q, n, l, if step == 4 { 2 } else { 1 });
    }
    // B = Qᵀ X, kept as Bᵀ = Xᵀ Q (d×l); the eigenvectors of B Bᵀ give U = Q W.
    let bt = transposed_times(x, &q, l);
    let mut gram = vec![0.0; l * l];
    for a in 0..l {
        for b in a..l {
            let v = dot(&bt[a * d..(a + 1) * d], &bt[b * d..(b + 1) * d]);
            gram[a * l + b] = v;
            gram[b * l + a] = v;
        }
    }
    let (values, vectors) = symmetric_eigen(gram, l);
    let mut order: Vec<usize> = (0..l).collect();
    order.sort_by(|&a, &b| values[b].total_cmp(&values[a]));
    let mut out = Rows::zeros(n, k);
    let mut column = vec![0.0; n];
    // V = Bᵀ · W_k · Σ⁻¹, row by row: scale[a * k + c] = w_ec[a] / σ_c.
    let mut scale = vec![0.0; l * k];
    for (c, &e) in order.iter().take(k).enumerate() {
        let sigma = values[e].max(0.0).sqrt();
        if sigma > 1e-12 {
            for a in 0..l {
                scale[a * k + c] = vectors[a * l + e] / sigma;
            }
        }
    }
    let mut basis = vec![0.0; d * k];
    for (j, row) in basis.chunks_exact_mut(k).enumerate() {
        for a in 0..l {
            let b = bt[a * d + j];
            for (v, s) in row.iter_mut().zip(&scale[a * k..(a + 1) * k]) {
                *v += b * s;
            }
        }
    }
    for (c, &e) in order.iter().take(k).enumerate() {
        let sigma = values[e].max(0.0).sqrt();
        // Column c of U·Σ = Q · w_e · σ.
        column.iter_mut().for_each(|v| *v = 0.0);
        for a in 0..l {
            let w = vectors[a * l + e] * sigma;
            for (v, q) in column.iter_mut().zip(&q[a * n..(a + 1) * n]) {
                *v += w * q;
            }
        }
        for (i, v) in column.iter().enumerate() {
            out.data[i * k + c] = *v as f32;
        }
    }
    Svd { rows: out, basis }
}

/// Each row scaled to unit length (zero rows stay zero).
pub fn normalise_rows(rows: &mut Rows) {
    let dim = rows.dim;
    if dim == 0 {
        return;
    }
    for row in rows.data.chunks_mut(dim) {
        let norm = row
            .iter()
            .map(|&v| f64::from(v) * f64::from(v))
            .sum::<f64>()
            .sqrt();
        let norm = norm.max(1e-12);
        for v in row {
            *v = (f64::from(*v) / norm) as f32;
        }
    }
}

/// A dot product in eight lanes, so it vectorises.
fn dot(a: &[f64], b: &[f64]) -> f64 {
    let mut lanes = [0.0f64; 8];
    let (a8, a_tail) = a.as_chunks::<8>();
    let (b8, b_tail) = b.as_chunks::<8>();
    for (x, y) in a8.iter().zip(b8) {
        for k in 0..8 {
            lanes[k] += x[k] * y[k];
        }
    }
    let tail: f64 = a_tail.iter().zip(b_tail).map(|(x, y)| x * y).sum();
    lanes.iter().sum::<f64>() + tail
}

/// The rows×cols matrix `m` from column-major to row-major (or a cols×rows one back).
fn transpose(m: &[f64], rows: usize, cols: usize) -> Vec<f64> {
    let mut out = vec![0.0; rows * cols];
    for c in 0..cols {
        for r in 0..rows {
            out[r * cols + c] = m[c * rows + r];
        }
    }
    out
}

/// `X · M` for a column-major d×l `m`; the result is column-major n×l.
fn times(x: &Sparse, m: &[f64], l: usize) -> Vec<f64> {
    let n = x.rows();
    let d = x.vocabulary.len();
    let m = transpose(m, d, l);
    let mut out = vec![0.0; n * l];
    for (i, row) in out.chunks_exact_mut(l).enumerate() {
        for (j, v) in x.row(i) {
            for (o, a) in row.iter_mut().zip(&m[j * l..(j + 1) * l]) {
                *o += v * a;
            }
        }
    }
    transpose(&out, l, n)
}

/// `Xᵀ · M` for a column-major n×l `m`; the result is column-major d×l.
fn transposed_times(x: &Sparse, m: &[f64], l: usize) -> Vec<f64> {
    let n = x.rows();
    let d = x.vocabulary.len();
    let m = transpose(m, n, l);
    let mut out = vec![0.0; d * l];
    for i in 0..n {
        let row = &m[i * l..(i + 1) * l];
        for (j, v) in x.row(i) {
            for (o, a) in out[j * l..(j + 1) * l].iter_mut().zip(row) {
                *o += v * a;
            }
        }
    }
    transpose(&out, l, d)
}

/// Orthonormal columns spanning those of the column-major rows×cols `m` (modified
/// Gram-Schmidt, `passes` times). A column that vanishes is replaced by zeros.
fn orthonormalise(m: &mut [f64], rows: usize, cols: usize, passes: usize) {
    for _pass in 0..passes {
        for c in 0..cols {
            let (done, rest) = m.split_at_mut(c * rows);
            let column = &mut rest[..rows];
            for p in 0..c {
                let previous = &done[p * rows..(p + 1) * rows];
                let r = dot(previous, column);
                for (v, q) in column.iter_mut().zip(previous) {
                    *v -= r * q;
                }
            }
            let norm = dot(column, column).sqrt();
            if norm > 1e-10 {
                column.iter_mut().for_each(|v| *v /= norm);
            } else {
                column.iter_mut().for_each(|v| *v = 0.0);
            }
        }
    }
}

/// Eigenvalues and eigenvectors (columns of the row-major result) of a symmetric matrix, by
/// cyclic Jacobi rotations.
fn symmetric_eigen(mut a: Vec<f64>, n: usize) -> (Vec<f64>, Vec<f64>) {
    let mut v = vec![0.0; n * n];
    for i in 0..n {
        v[i * n + i] = 1.0;
    }
    let scale: f64 = a.iter().map(|x| x * x).sum::<f64>().sqrt().max(1e-300);
    for _sweep in 0..60 {
        let off: f64 = (0..n)
            .flat_map(|i| (0..n).filter(move |&j| j != i).map(move |j| (i, j)))
            .map(|(i, j)| a[i * n + j] * a[i * n + j])
            .sum::<f64>()
            .sqrt();
        if off <= 1e-14 * scale {
            break;
        }
        for p in 0..n {
            for q in p + 1..n {
                let apq = a[p * n + q];
                if apq.abs() <= 1e-300 {
                    continue;
                }
                let theta = (a[q * n + q] - a[p * n + p]) / (2.0 * apq);
                let t = theta.signum() / (theta.abs() + (theta * theta + 1.0).sqrt());
                let t = if theta == 0.0 { 1.0 } else { t };
                let c = 1.0 / (t * t + 1.0).sqrt();
                let s = t * c;
                for k in 0..n {
                    let akp = a[k * n + p];
                    let akq = a[k * n + q];
                    a[k * n + p] = c * akp - s * akq;
                    a[k * n + q] = s * akp + c * akq;
                }
                for k in 0..n {
                    let apk = a[p * n + k];
                    let aqk = a[q * n + k];
                    a[p * n + k] = c * apk - s * aqk;
                    a[q * n + k] = s * apk + c * aqk;
                }
                for k in 0..n {
                    let vkp = v[k * n + p];
                    let vkq = v[k * n + q];
                    v[k * n + p] = c * vkp - s * vkq;
                    v[k * n + q] = s * vkp + c * vkq;
                }
            }
        }
    }
    ((0..n).map(|i| a[i * n + i]).collect(), v)
}

/// Standard normal numbers from a fixed seed (xorshift64* and Box-Muller), so an analysis
/// gives the same vectors every time.
struct Gaussian {
    state: u64,
    spare: Option<f64>,
}

impl Gaussian {
    fn new(seed: u64) -> Gaussian {
        Gaussian {
            state: seed ^ 0x9E37_79B9_7F4A_7C15,
            spare: None,
        }
    }

    fn uniform(&mut self) -> f64 {
        self.state ^= self.state >> 12;
        self.state ^= self.state << 25;
        self.state ^= self.state >> 27;
        let bits = self.state.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 11;
        (bits as f64 + 0.5) / (1u64 << 53) as f64
    }

    fn next(&mut self) -> f64 {
        if let Some(spare) = self.spare.take() {
            return spare;
        }
        let r = (-2.0 * self.uniform().ln()).sqrt();
        let theta = std::f64::consts::TAU * self.uniform();
        self.spare = Some(r * theta.sin());
        r * theta.cos()
    }
}

#[cfg(test)]
#[path = "vectors_tests.rs"]
mod tests;
