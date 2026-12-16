//! `motion-kernels` (API 0.4, docs/design/code-mods-0.4-animation.md §7, §15):
//! feature matrices held by the host and an exact weighted nearest-row search
//! over them.
//!
//! The mod uploads a matrix (its motion database's features, row-major), may
//! build an index, and asks for the `k` rows nearest to a query under
//! per-column weights, skipping row ranges it names. The index is a two-level
//! bounding-box hierarchy: rows are grouped in blocks of [`SMALL_BLOCK`], blocks
//! in groups of [`LARGE_BLOCK`], each with its per-column minimum and maximum.
//! A group or block whose nearest possible point is farther than the current
//! `k`-th best is skipped. Pruning never changes the answer: with or without
//! an index the result is the brute-force one [design; the bounding-box
//! acceleration motion-matching implementations use, §12].
//!
//! Matrices belong to the instance that uploaded them and go with it.

use std::collections::BTreeMap;

/// Rows per small block of the bounding-box index.
pub const SMALL_BLOCK: usize = 16;
/// Rows per large block (a whole number of small blocks).
pub const LARGE_BLOCK: usize = 128;
/// Columns (features) per matrix.
pub const MAX_COLS: u32 = 256;
/// Values per matrix: 16 Mi f32, 64 MiB.
pub const MAX_MATRIX_VALUES: usize = 16 * 1024 * 1024;
/// Matrix values one instance may hold in all: 32 Mi f32, 128 MiB.
pub const MAX_INSTANCE_VALUES: usize = 32 * 1024 * 1024;
/// Matrices one instance may hold.
pub const MAX_MATRICES: usize = 64;
/// Results per search.
pub const MAX_K: u8 = 32;
/// Excluded ranges per search.
pub const MAX_EXCLUDE: usize = 64;

/// Index kinds `build-index` takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IndexKind {
    /// No index: every search is brute force.
    None,
    /// The two-level bounding-box hierarchy.
    AabbTree,
}

/// A half-open range of rows, `start..end`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RowRange {
    pub start: u32,
    pub end: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KernelError {
    /// The arguments are wrong (sizes, non-finite values, unknown handle).
    Invalid(String),
    /// A cap was reached.
    Limit(String),
}

impl std::fmt::Display for KernelError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Invalid(m) | Self::Limit(m) => f.write_str(m),
        }
    }
}

fn invalid(m: impl Into<String>) -> KernelError {
    KernelError::Invalid(m.into())
}

/// Per-column bounds of a run of rows.
#[derive(Debug, Clone)]
struct Bounds {
    min: Vec<f32>,
    max: Vec<f32>,
}

impl Bounds {
    fn of(data: &[f32], cols: usize, rows: std::ops::Range<usize>) -> Self {
        let mut min = vec![f32::INFINITY; cols];
        let mut max = vec![f32::NEG_INFINITY; cols];
        for r in rows {
            let row = &data[r * cols..(r + 1) * cols];
            for c in 0..cols {
                min[c] = min[c].min(row[c]);
                max[c] = max[c].max(row[c]);
            }
        }
        Self { min, max }
    }

    /// The smallest weighted squared distance from `query` to any point in the box.
    fn lower_bound(&self, query: &[f32], weights: &[f32]) -> f32 {
        let mut d = 0.0;
        for c in 0..query.len() {
            let q = query[c];
            let e = if q < self.min[c] {
                self.min[c] - q
            } else if q > self.max[c] {
                q - self.max[c]
            } else {
                0.0
            };
            d += weights[c] * e * e;
        }
        d
    }
}

#[derive(Debug, Clone)]
struct AabbIndex {
    small: Vec<Bounds>,
    large: Vec<Bounds>,
}

/// A feature matrix, row-major.
#[derive(Debug, Clone)]
pub struct Matrix {
    rows: usize,
    cols: usize,
    data: Vec<f32>,
    index: Option<AabbIndex>,
}

impl Matrix {
    pub fn new(rows: u32, cols: u32, data: Vec<f32>) -> Result<Self, KernelError> {
        if rows == 0 || cols == 0 || cols > MAX_COLS {
            return Err(invalid(format!(
                "a matrix needs at least one row and 1..={MAX_COLS} columns"
            )));
        }
        let (rows, cols) = (rows as usize, cols as usize);
        let values = rows
            .checked_mul(cols)
            .filter(|&v| v <= MAX_MATRIX_VALUES)
            .ok_or_else(|| {
                KernelError::Limit(format!("a matrix holds at most {MAX_MATRIX_VALUES} values"))
            })?;
        if data.len() != values {
            return Err(invalid(format!(
                "{rows} x {cols} needs {values} values, got {}",
                data.len()
            )));
        }
        if data.iter().any(|v| !v.is_finite()) {
            return Err(invalid("matrix values must be finite"));
        }
        Ok(Self {
            rows,
            cols,
            data,
            index: None,
        })
    }

    pub fn rows(&self) -> usize {
        self.rows
    }

    pub fn values(&self) -> usize {
        self.data.len()
    }

    pub fn build_index(&mut self, kind: IndexKind) {
        self.index = match kind {
            IndexKind::None => None,
            IndexKind::AabbTree => {
                let block = |size: usize| {
                    (0..self.rows.div_ceil(size))
                        .map(|b| {
                            Bounds::of(
                                &self.data,
                                self.cols,
                                b * size..((b + 1) * size).min(self.rows),
                            )
                        })
                        .collect()
                };
                Some(AabbIndex {
                    small: block(SMALL_BLOCK),
                    large: block(LARGE_BLOCK),
                })
            }
        };
    }

    /// The `k` rows nearest to `query` (weighted squared distance), nearest
    /// first; ties go to the lower row. Empty `weights` weighs every column 1.
    pub fn nearest(
        &self,
        query: &[f32],
        weights: &[f32],
        exclude: &[RowRange],
        k: u8,
    ) -> Result<Vec<(u32, f32)>, KernelError> {
        if query.len() != self.cols {
            return Err(invalid(format!(
                "the query has {} values, the matrix {} columns",
                query.len(),
                self.cols
            )));
        }
        if query.iter().any(|v| !v.is_finite()) {
            return Err(invalid("query values must be finite"));
        }
        let ones;
        let weights = if weights.is_empty() {
            ones = vec![1.0; self.cols];
            &ones[..]
        } else if weights.len() != self.cols {
            return Err(invalid(format!(
                "{} weights for {} columns",
                weights.len(),
                self.cols
            )));
        } else {
            weights
        };
        if weights.iter().any(|w| !w.is_finite() || *w < 0.0) {
            return Err(invalid("weights must be finite and not negative"));
        }
        if k == 0 || k > MAX_K {
            return Err(invalid(format!("k must be 1..={MAX_K}")));
        }
        if exclude.len() > MAX_EXCLUDE {
            return Err(KernelError::Limit(format!(
                "at most {MAX_EXCLUDE} excluded ranges"
            )));
        }
        let mut best = Best::new(k as usize);
        match &self.index {
            None => self.scan(0..self.rows, query, weights, exclude, &mut best),
            Some(index) => {
                let per_large = LARGE_BLOCK / SMALL_BLOCK;
                for (g, large) in index.large.iter().enumerate() {
                    let rows = g * LARGE_BLOCK..((g + 1) * LARGE_BLOCK).min(self.rows);
                    if covered(exclude, &rows) || large.lower_bound(query, weights) > best.bound() {
                        continue;
                    }
                    let first = g * per_large;
                    let last = (first + per_large).min(index.small.len());
                    for (b, small) in index.small[first..last].iter().enumerate() {
                        let b = first + b;
                        let rows = b * SMALL_BLOCK..((b + 1) * SMALL_BLOCK).min(self.rows);
                        if covered(exclude, &rows)
                            || small.lower_bound(query, weights) > best.bound()
                        {
                            continue;
                        }
                        self.scan(rows, query, weights, exclude, &mut best);
                    }
                }
            }
        }
        Ok(best.into_sorted())
    }

    fn scan(
        &self,
        rows: std::ops::Range<usize>,
        query: &[f32],
        weights: &[f32],
        exclude: &[RowRange],
        best: &mut Best,
    ) {
        for r in rows {
            if excluded(exclude, r) {
                continue;
            }
            let row = &self.data[r * self.cols..(r + 1) * self.cols];
            let bound = best.bound();
            let mut d = 0.0;
            for c in 0..self.cols {
                let e = row[c] - query[c];
                d += weights[c] * e * e;
                if d > bound {
                    break;
                }
            }
            best.offer(r as u32, d);
        }
    }
}

fn excluded(exclude: &[RowRange], row: usize) -> bool {
    exclude
        .iter()
        .any(|x| (x.start as usize) <= row && row < x.end as usize)
}

/// Whether one excluded range covers all of `rows`.
fn covered(exclude: &[RowRange], rows: &std::ops::Range<usize>) -> bool {
    exclude
        .iter()
        .any(|x| (x.start as usize) <= rows.start && rows.end <= x.end as usize)
}

/// The best `k` so far, kept sorted (k is small).
struct Best {
    k: usize,
    items: Vec<(u32, f32)>,
}

impl Best {
    fn new(k: usize) -> Self {
        Self {
            k,
            items: Vec::with_capacity(k + 1),
        }
    }

    fn bound(&self) -> f32 {
        if self.items.len() < self.k {
            f32::INFINITY
        } else {
            self.items[self.k - 1].1
        }
    }

    fn offer(&mut self, row: u32, d: f32) {
        if self.items.len() == self.k && d >= self.bound() {
            return;
        }
        let at = self
            .items
            .partition_point(|&(r, e)| e < d || (e == d && r < row));
        self.items.insert(at, (row, d));
        self.items.truncate(self.k);
    }

    fn into_sorted(self) -> Vec<(u32, f32)> {
        self.items
    }
}

/// One instance's matrices, by token.
#[derive(Debug, Default)]
pub struct Matrices {
    next: u64,
    values: usize,
    matrices: BTreeMap<u64, Matrix>,
}

impl Matrices {
    pub fn upload(&mut self, rows: u32, cols: u32, data: Vec<f32>) -> Result<u64, KernelError> {
        if self.matrices.len() >= MAX_MATRICES {
            return Err(KernelError::Limit(format!(
                "at most {MAX_MATRICES} matrices per instance"
            )));
        }
        let matrix = Matrix::new(rows, cols, data)?;
        if self.values + matrix.values() > MAX_INSTANCE_VALUES {
            return Err(KernelError::Limit(format!(
                "matrices of one instance hold at most {MAX_INSTANCE_VALUES} values"
            )));
        }
        self.next += 1;
        self.values += matrix.values();
        self.matrices.insert(self.next, matrix);
        Ok(self.next)
    }

    pub fn get(&self, token: u64) -> Result<&Matrix, KernelError> {
        self.matrices
            .get(&token)
            .ok_or_else(|| invalid("no such matrix"))
    }

    pub fn get_mut(&mut self, token: u64) -> Result<&mut Matrix, KernelError> {
        self.matrices
            .get_mut(&token)
            .ok_or_else(|| invalid("no such matrix"))
    }

    pub fn release(&mut self, token: u64) -> Result<(), KernelError> {
        let m = self
            .matrices
            .remove(&token)
            .ok_or_else(|| invalid("no such matrix"))?;
        self.values -= m.values();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data(rows: usize, cols: usize, seed: u64) -> Vec<f32> {
        let mut s = seed;
        (0..rows * cols)
            .map(|_| {
                s = s
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                ((s >> 40) as f32) / ((1u64 << 24) as f32) * 2.0 - 1.0
            })
            .collect()
    }

    #[test]
    fn the_index_gives_the_brute_force_answer() {
        let (rows, cols) = (3001, 9);
        let mut plain = Matrix::new(rows as u32, cols as u32, data(rows, cols, 5)).unwrap();
        let mut indexed = plain.clone();
        indexed.build_index(IndexKind::AabbTree);
        plain.build_index(IndexKind::None);
        let weights: Vec<f32> = (0..cols).map(|c| 0.5 + c as f32 * 0.25).collect();
        let exclude = [
            RowRange { start: 0, end: 300 },
            RowRange {
                start: 1500,
                end: 1517,
            },
        ];
        for (i, query) in data(40, cols, 9).chunks(cols).enumerate() {
            let k = 1 + (i % 8) as u8;
            let ex: &[RowRange] = if i % 2 == 0 { &exclude } else { &[] };
            let w: &[f32] = if i % 3 == 0 { &[] } else { &weights };
            let a = plain.nearest(query, w, ex, k).unwrap();
            let b = indexed.nearest(query, w, ex, k).unwrap();
            assert_eq!(a, b, "query {i}");
            assert_eq!(a.len(), k as usize);
            assert!(a.windows(2).all(|p| p[0].1 <= p[1].1));
            for (row, _) in &a {
                assert!(!excluded(ex, *row as usize));
            }
        }
    }

    #[test]
    fn nearest_finds_an_exact_row() {
        let rows = 500;
        let d = data(rows, 4, 1);
        let mut m = Matrix::new(rows as u32, 4, d.clone()).unwrap();
        m.build_index(IndexKind::AabbTree);
        let got = m.nearest(&d[4 * 321..4 * 322], &[], &[], 1).unwrap();
        assert_eq!(got, [(321, 0.0)]);
        // Excluding it finds another.
        let ex = [RowRange {
            start: 321,
            end: 322,
        }];
        assert_ne!(
            m.nearest(&d[4 * 321..4 * 322], &[], &ex, 1).unwrap()[0].0,
            321
        );
    }

    #[test]
    fn bad_arguments_and_caps_are_refused() {
        assert!(Matrix::new(2, 2, vec![0.0; 3]).is_err());
        assert!(Matrix::new(1, 1, vec![f32::NAN]).is_err());
        assert!(Matrix::new(1, MAX_COLS + 1, vec![0.0; MAX_COLS as usize + 1]).is_err());
        let m = Matrix::new(2, 2, vec![0.0; 4]).unwrap();
        assert!(m.nearest(&[0.0], &[], &[], 1).is_err());
        assert!(m.nearest(&[0.0, 0.0], &[1.0], &[], 1).is_err());
        assert!(m.nearest(&[0.0, 0.0], &[-1.0, 1.0], &[], 1).is_err());
        assert!(m.nearest(&[0.0, 0.0], &[], &[], 0).is_err());
        assert!(m.nearest(&[0.0, 0.0], &[], &[], MAX_K + 1).is_err());
        // k larger than the rows left gives what there is.
        assert_eq!(m.nearest(&[0.0, 0.0], &[], &[], 5).unwrap().len(), 2);
        let mut all = Matrices::default();
        let t = all.upload(2, 2, vec![0.0; 4]).unwrap();
        assert!(all.get(t).is_ok());
        all.release(t).unwrap();
        assert!(all.get(t).is_err());
        assert!(all.release(t).is_err());
        for _ in 0..MAX_MATRICES {
            all.upload(1, 1, vec![0.0]).unwrap();
        }
        assert!(matches!(
            all.upload(1, 1, vec![0.0]),
            Err(KernelError::Limit(_))
        ));
    }
}
