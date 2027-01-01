//! Matrices of numbers.

#[derive(Clone, Debug, PartialEq)]
pub struct Matrix<T> {
    pub rows: usize,
    pub cols: usize,
    pub data: Vec<T>,
}

impl<T: Copy> Matrix<T> {
    pub fn new(rows: usize, cols: usize, mut at: impl FnMut(usize, usize) -> T) -> Self {
        let mut data = Vec::with_capacity(rows * cols);
        for row in 0..rows {
            for col in 0..cols {
                data.push(at(row, col));
            }
        }
        Self { rows, cols, data }
    }
    pub fn at(&self, row: usize, col: usize) -> T {
        self.data[row * self.cols + col]
    }
    pub fn set(&mut self, row: usize, col: usize, value: T) {
        self.data[row * self.cols + col] = value;
    }
    pub fn is_square(&self) -> bool {
        self.rows == self.cols
    }
    pub fn transposed(&self) -> Self {
        Self::new(self.cols, self.rows, |r, c| self.at(c, r))
    }
    pub fn row(&self, row: usize) -> Vec<T> {
        (0..self.cols).map(|c| self.at(row, c)).collect()
    }
    pub fn column(&self, col: usize) -> Vec<T> {
        (0..self.rows).map(|r| self.at(r, col)).collect()
    }
}

pub type Real = Matrix<f64>;

impl Real {
    pub fn identity(size: usize) -> Self {
        Self::new(size, size, |r, c| f64::from(u8::from(r == c)))
    }
    pub fn times(&self, other: &Self) -> Self {
        Self::new(self.rows, other.cols, |r, c| {
            (0..self.cols).map(|k| self.at(r, k) * other.at(k, c)).sum()
        })
    }
    pub fn apply(&self, v: &[f64]) -> Vec<f64> {
        (0..self.rows)
            .map(|r| (0..self.cols).map(|c| self.at(r, c) * v[c]).sum())
            .collect()
    }
    /// The largest entry, which decides what counts as zero.
    fn scale(&self) -> f64 {
        self.data.iter().fold(0.0, |most, v| most.max(v.abs()))
    }
    fn swap_rows(&mut self, a: usize, b: usize) {
        for col in 0..self.cols {
            let kept = self.at(a, col);
            self.set(a, col, self.at(b, col));
            self.set(b, col, kept);
        }
    }

    /// Row reduction, with the pivot columns.
    pub fn reduced(&self) -> (Self, Vec<usize>) {
        let mut m = self.clone();
        let tiny = 1e-10 * self.scale().max(f64::MIN_POSITIVE);
        let mut pivots = vec![];
        for col in 0..m.cols {
            let row = pivots.len();
            if row == m.rows {
                break;
            }
            let best = (row..m.rows)
                .max_by(|a, b| m.at(*a, col).abs().total_cmp(&m.at(*b, col).abs()))
                .unwrap_or(row);
            if m.at(best, col).abs() <= tiny {
                for r in row..m.rows {
                    m.set(r, col, 0.0);
                }
                continue;
            }
            m.swap_rows(row, best);
            let pivot = m.at(row, col);
            for c in 0..m.cols {
                m.set(row, c, m.at(row, c) / pivot);
            }
            for r in 0..m.rows {
                let factor = m.at(r, col);
                if r != row && factor != 0.0 {
                    for c in 0..m.cols {
                        m.set(r, c, m.at(r, c) - factor * m.at(row, c));
                    }
                    m.set(r, col, 0.0);
                }
            }
            pivots.push(col);
        }
        m.data.iter_mut().for_each(|v| *v = tidy(*v));
        (m, pivots)
    }

    pub fn rank(&self) -> usize {
        self.reduced().1.len()
    }

    /// A lower and an upper factor whose product is this matrix with its rows reordered.
    pub fn lu(&self) -> (Self, Self, Self, f64) {
        let n = self.rows;
        let (mut p, mut l, mut u) = (Self::identity(n), Self::identity(n), self.clone());
        let mut sign = 1.0;
        for k in 0..n.min(u.cols) {
            let best = (k..n)
                .max_by(|a, b| u.at(*a, k).abs().total_cmp(&u.at(*b, k).abs()))
                .unwrap_or(k);
            if u.at(best, k) == 0.0 {
                continue;
            }
            if best != k {
                u.swap_rows(k, best);
                p.swap_rows(k, best);
                for c in 0..k {
                    let kept = l.at(k, c);
                    l.set(k, c, l.at(best, c));
                    l.set(best, c, kept);
                }
                sign = -sign;
            }
            for r in k + 1..n {
                let factor = u.at(r, k) / u.at(k, k);
                l.set(r, k, factor);
                for c in k..u.cols {
                    u.set(r, c, u.at(r, c) - factor * u.at(k, c));
                }
                u.set(r, k, 0.0);
            }
        }
        (p, l, u, sign)
    }

    pub fn determinant(&self) -> f64 {
        let (_, _, u, sign) = self.lu();
        tidy((0..self.rows).fold(sign, |product, i| product * u.at(i, i)))
    }

    pub fn inverse(&self) -> Option<Self> {
        let n = self.rows;
        let wide = Self::new(n, 2 * n, |r, c| {
            if c < n {
                self.at(r, c)
            } else {
                f64::from(u8::from(c - n == r))
            }
        });
        let (reduced, pivots) = wide.reduced();
        (pivots == (0..n).collect::<Vec<_>>()).then(|| Self::new(n, n, |r, c| reduced.at(r, c + n)))
    }

    /// An orthogonal and an upper triangular factor.
    pub fn qr(&self) -> (Self, Self) {
        let mut q = Self::new(self.rows, self.cols, |_, _| 0.0);
        let mut r = Self::new(self.cols, self.cols, |_, _| 0.0);
        for k in 0..self.cols {
            let mut v = self.column(k);
            // Twice is enough to stay orthogonal.
            for _ in 0..2 {
                for j in 0..k {
                    let along: f64 = (0..self.rows).map(|i| q.at(i, j) * v[i]).sum();
                    r.set(j, k, r.at(j, k) + along);
                    v.iter_mut()
                        .enumerate()
                        .for_each(|(i, v)| *v -= along * q.at(i, j));
                }
            }
            let length = norm(&v);
            r.set(k, k, length);
            if length > 1e-12 * self.scale() {
                for (i, v) in v.iter().enumerate() {
                    q.set(i, k, v / length);
                }
            }
        }
        q.data
            .iter_mut()
            .chain(&mut r.data)
            .for_each(|v| *v = tidy(*v));
        (q, r)
    }

    /// Singular values from large to small, with their left and right directions as columns.
    pub fn svd(&self) -> (Self, Vec<f64>, Self) {
        if self.rows < self.cols {
            let (u, s, v) = self.transposed().svd();
            return (v, s, u);
        }
        let mut u = self.clone();
        let mut v = Self::identity(self.cols);
        for _ in 0..60 {
            let mut turned = false;
            for p in 0..self.cols {
                for q in p + 1..self.cols {
                    let (a, b) = (u.column(p), u.column(q));
                    let (alpha, beta, gamma) = (dot(&a, &a), dot(&b, &b), dot(&a, &b));
                    if gamma == 0.0 || gamma.abs() <= 1e-15 * (alpha * beta).sqrt() {
                        continue;
                    }
                    turned = true;
                    let zeta = (beta - alpha) / (2.0 * gamma);
                    let t = if zeta >= 0.0 { 1.0 } else { -1.0 } / (zeta.abs() + zeta.hypot(1.0));
                    let cosine = 1.0 / t.hypot(1.0);
                    let sine = cosine * t;
                    for m in [&mut u, &mut v] {
                        for r in 0..m.rows {
                            let (x, y) = (m.at(r, p), m.at(r, q));
                            m.set(r, p, cosine * x - sine * y);
                            m.set(r, q, sine * x + cosine * y);
                        }
                    }
                }
            }
            if !turned {
                break;
            }
        }
        let sizes: Vec<f64> = (0..self.cols).map(|c| norm(&u.column(c))).collect();
        let mut order: Vec<usize> = (0..self.cols).collect();
        order.sort_by(|a, b| sizes[*b].total_cmp(&sizes[*a]));
        let left = Self::new(self.rows, self.cols, |r, c| {
            let size = sizes[order[c]];
            if size > 0.0 {
                tidy(u.at(r, order[c]) / size)
            } else {
                0.0
            }
        });
        let right = Self::new(self.cols, self.cols, |r, c| tidy(v.at(r, order[c])));
        (left, order.iter().map(|i| tidy(sizes[*i])).collect(), right)
    }

    /// Directions that the matrix sends to zero.
    pub fn null_space(&self) -> Vec<Vec<f64>> {
        let (reduced, pivots) = self.reduced();
        (0..self.cols)
            .filter(|c| !pivots.contains(c))
            .map(|free| {
                let mut v = vec![0.0; self.cols];
                v[free] = 1.0;
                for (row, pivot) in pivots.iter().enumerate() {
                    v[*pivot] = -reduced.at(row, free);
                }
                neat(v)
            })
            .collect()
    }

    /// The solution, or the closest one when the equations have no exact solution.
    pub fn solve(&self, b: &[f64]) -> Option<Vec<f64>> {
        let (m, b) = if self.is_square() {
            (self.clone(), b.to_vec())
        } else {
            let t = self.transposed();
            (t.times(self), t.apply(b))
        };
        let n = m.cols;
        let wide = Self::new(m.rows, n + 1, |r, c| if c < n { m.at(r, c) } else { b[r] });
        let (reduced, pivots) = wide.reduced();
        (pivots == (0..n).collect::<Vec<_>>()).then(|| reduced.column(n)[..n].to_vec())
    }

    /// Eigenvalues as real and imaginary parts, largest first.
    pub fn eigenvalues(&self) -> Vec<(f64, f64)> {
        let n = self.rows;
        let below = |m: &Self| (0..n).all(|r| (0..r).all(|c| m.at(r, c) == 0.0));
        let mut values = if below(self) || below(&self.transposed()) {
            (0..n).map(|i| (self.at(i, i), 0.0)).collect()
        } else if (0..n).all(|r| (0..r).all(|c| self.at(r, c) == self.at(c, r))) {
            self.symmetric().into_iter().map(|v| (v, 0.0)).collect()
        } else {
            self.hessenberg().unsymmetric()
        };
        let size = self.scale().max(f64::MIN_POSITIVE);
        for (re, im) in &mut values {
            // Repeated values split by rounding noise. Join them again.
            if im.abs() < 1e-8 * size {
                *im = 0.0;
            }
            *re = tidy(*re);
            *im = tidy(*im);
        }
        values.sort_by(|a, b| b.0.total_cmp(&a.0).then(b.1.total_cmp(&a.1)));
        values
    }

    /// Jacobi's method.
    fn symmetric(&self) -> Vec<f64> {
        let mut m = self.clone();
        let n = m.rows;
        for _ in 0..80 {
            let off: f64 = (0..n)
                .flat_map(|r| (0..r).map(move |c| (r, c)))
                .map(|(r, c)| m.at(r, c).abs())
                .sum();
            if off <= 1e-16 * m.scale() {
                break;
            }
            for p in 0..n {
                for q in p + 1..n {
                    if m.at(p, q) == 0.0 {
                        continue;
                    }
                    let theta = (m.at(q, q) - m.at(p, p)) / (2.0 * m.at(p, q));
                    let t =
                        if theta >= 0.0 { 1.0 } else { -1.0 } / (theta.abs() + theta.hypot(1.0));
                    let c = 1.0 / t.hypot(1.0);
                    let s = t * c;
                    for k in 0..n {
                        let (a, b) = (m.at(k, p), m.at(k, q));
                        m.set(k, p, c * a - s * b);
                        m.set(k, q, s * a + c * b);
                    }
                    for k in 0..n {
                        let (a, b) = (m.at(p, k), m.at(q, k));
                        m.set(p, k, c * a - s * b);
                        m.set(q, k, s * a + c * b);
                    }
                }
            }
        }
        (0..n).map(|i| m.at(i, i)).collect()
    }

    /// An equal-valued matrix that is zero below its first subdiagonal.
    fn hessenberg(&self) -> Self {
        let mut a = self.clone();
        let n = a.rows;
        for m in 1..n.saturating_sub(1) {
            let best = (m..n)
                .max_by(|x, y| a.at(*x, m - 1).abs().total_cmp(&a.at(*y, m - 1).abs()))
                .unwrap_or(m);
            let pivot = a.at(best, m - 1);
            if pivot == 0.0 {
                continue;
            }
            a.swap_rows(best, m);
            for r in 0..n {
                let kept = a.at(r, best);
                a.set(r, best, a.at(r, m));
                a.set(r, m, kept);
            }
            for i in m + 1..n {
                let y = a.at(i, m - 1) / pivot;
                if y == 0.0 {
                    continue;
                }
                for j in 0..n {
                    a.set(i, j, a.at(i, j) - y * a.at(m, j));
                }
                for j in 0..n {
                    a.set(j, m, a.at(j, m) + y * a.at(j, i));
                }
            }
        }
        a
    }

    /// The shifted QR iteration on a Hessenberg matrix.
    fn unsymmetric(mut self) -> Vec<(f64, f64)> {
        let mut values = vec![];
        let mut n = self.rows;
        let size: f64 = self.data.iter().map(|v| v.abs()).sum();
        let mut rounds = 0;
        while n > 0 {
            let hi = n - 1;
            // Find a small subdiagonal entry that splits the matrix.
            let mut lo = hi;
            while lo > 0 {
                let around = self.at(lo - 1, lo - 1).abs() + self.at(lo, lo).abs();
                let around = if around == 0.0 { size } else { around };
                if self.at(lo, lo - 1).abs() <= f64::EPSILON * around {
                    self.set(lo, lo - 1, 0.0);
                    break;
                }
                lo -= 1;
            }
            if lo == hi {
                values.push((self.at(hi, hi), 0.0));
                n -= 1;
                rounds = 0;
                continue;
            }
            if lo + 1 == hi || rounds > 300 {
                values.extend(pair(
                    self.at(hi - 1, hi - 1),
                    self.at(hi - 1, hi),
                    self.at(hi, hi - 1),
                    self.at(hi, hi),
                ));
                n -= 2;
                rounds = 0;
                continue;
            }
            rounds += 1;
            // A double step with both eigenvalues of the last block keeps the numbers real.
            let (mut trace, mut product) = (
                self.at(hi - 1, hi - 1) + self.at(hi, hi),
                self.at(hi - 1, hi - 1) * self.at(hi, hi)
                    - self.at(hi - 1, hi) * self.at(hi, hi - 1),
            );
            if rounds % 10 == 0 {
                // An unusual shift gets a stalled iteration moving.
                let s = self.at(hi, hi - 1).abs() + self.at(hi - 1, hi - 2).abs();
                (trace, product) = (1.5 * s, s * s);
            }
            let (h00, h10) = (self.at(lo, lo), self.at(lo + 1, lo));
            let mut x = h00 * h00 + self.at(lo, lo + 1) * h10 - trace * h00 + product;
            let mut y = h10 * (h00 + self.at(lo + 1, lo + 1) - trace);
            let mut z = h10 * self.at(lo + 2, lo + 1);
            for k in lo..hi {
                let last = k + 2 > hi;
                let v = if last { vec![x, y] } else { vec![x, y, z] };
                let length = norm(&v);
                if length > 0.0 {
                    let mut v = v;
                    v[0] += if v[0] >= 0.0 { length } else { -length };
                    let square = dot(&v, &v);
                    for col in k.saturating_sub(1).max(lo)..self.cols {
                        let along: f64 = v
                            .iter()
                            .enumerate()
                            .map(|(i, v)| v * self.at(k + i, col))
                            .sum();
                        for (i, v) in v.iter().enumerate() {
                            self.set(k + i, col, self.at(k + i, col) - 2.0 * along * v / square);
                        }
                    }
                    for row in 0..=(k + 3).min(hi) {
                        let along: f64 = v
                            .iter()
                            .enumerate()
                            .map(|(i, v)| v * self.at(row, k + i))
                            .sum();
                        for (i, v) in v.iter().enumerate() {
                            self.set(row, k + i, self.at(row, k + i) - 2.0 * along * v / square);
                        }
                    }
                }
                if k + 1 < hi {
                    x = self.at(k + 1, k);
                    y = self.at(k + 2, k);
                    z = if k + 3 <= hi { self.at(k + 3, k) } else { 0.0 };
                }
            }
        }
        values
    }

    /// Each real eigenvalue with its independent directions.
    pub fn eigenvectors(&self) -> Vec<(f64, Vec<Vec<f64>>)> {
        let mut found: Vec<(f64, Vec<Vec<f64>>)> = vec![];
        let size = self.scale().max(f64::MIN_POSITIVE);
        for (value, imaginary) in self.eigenvalues() {
            let known = found.iter().any(|(v, _)| (v - value).abs() < 1e-6 * size);
            if imaginary != 0.0 || known {
                continue;
            }
            let shifted = Self::new(self.rows, self.cols, |r, c| {
                self.at(r, c) - if r == c { value } else { 0.0 }
            });
            let (_, sizes, v) = shifted.svd();
            let mut directions: Vec<_> = (0..self.cols)
                .filter(|c| sizes[*c] <= 1e-7 * size)
                .map(|c| neat(v.column(c)))
                .collect();
            if directions.is_empty() {
                directions.push(neat(v.column(self.cols - 1)));
            }
            found.push((value, directions));
        }
        found
    }
}

/// The eigenvalues of a 2 × 2 block.
fn pair(a: f64, b: f64, c: f64, d: f64) -> [(f64, f64); 2] {
    let half = 0.5 * (a - d);
    let middle = 0.5 * (a + d);
    let inside = half * half + b * c;
    if inside >= 0.0 {
        let root = inside.sqrt();
        [(middle + root, 0.0), (middle - root, 0.0)]
    } else {
        let root = (-inside).sqrt();
        [(middle, root), (middle, -root)]
    }
}

pub fn dot(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}
pub fn norm(v: &[f64]) -> f64 {
    dot(v, v).sqrt()
}

/// Remove the last digits' noise from values that are nearly whole.
pub fn tidy(value: f64) -> f64 {
    let near = value.round();
    if (value - near).abs() < 1e-11 * value.abs().max(1.0) {
        near + 0.0
    } else {
        value
    }
}

/// Scale a direction to small whole numbers when it has them, and otherwise to length 1.
pub fn neat(v: Vec<f64>) -> Vec<f64> {
    let most = v.iter().fold(0.0f64, |m, x| m.max(x.abs()));
    if most == 0.0 {
        return v;
    }
    let v: Vec<f64> = v
        .iter()
        .map(|x| if x.abs() < 1e-9 * most { 0.0 } else { *x })
        .collect();
    let least = v
        .iter()
        .filter(|x| **x != 0.0)
        .fold(f64::INFINITY, |m, x| m.min(x.abs()));
    // Point it so that the last coordinate that is not zero is positive.
    let sign = v
        .iter()
        .rev()
        .find(|x| **x != 0.0)
        .map_or(1.0, |x| x.signum());
    for factor in 1..=12 {
        let scaled: Vec<f64> = v
            .iter()
            .map(|x| sign * x * f64::from(factor) / least)
            .collect();
        if scaled
            .iter()
            .all(|x| (x - x.round()).abs() < 1e-6 && x.abs() < 100.0)
        {
            return scaled.iter().map(|x| x.round() + 0.0).collect();
        }
    }
    let length = norm(&v);
    v.iter().map(|x| sign * x / length + 0.0).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn matrix(rows: usize, data: &[f64]) -> Real {
        Matrix {
            rows,
            cols: data.len() / rows,
            data: data.to_vec(),
        }
    }
    fn close(a: &[f64], b: &[f64]) -> bool {
        a.len() == b.len() && a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-8)
    }

    #[test]
    fn determinants_inverses_and_ranks() {
        let m = matrix(2, &[1.0, 2.0, 3.0, 4.0]);
        assert_eq!(m.determinant(), -2.0);
        assert!(close(&m.inverse().unwrap().data, &[-2.0, 1.0, 1.5, -0.5]));
        let singular = matrix(3, &[1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0]);
        assert_eq!(singular.rank(), 2);
        assert!(singular.inverse().is_none());
        assert_eq!(singular.null_space(), vec![vec![1.0, -2.0, 1.0]]);
    }

    #[test]
    fn factorizations_multiply_back() {
        let m = matrix(3, &[2.0, -1.0, 0.0, 1.0, 3.0, 5.0, 4.0, 1.0, -2.0]);
        let (p, l, u, _) = m.lu();
        assert!(close(&l.times(&u).data, &p.times(&m).data));
        let (q, r) = m.qr();
        assert!(close(&q.times(&r).data, &m.data));
        assert!(close(
            &q.transposed().times(&q).data,
            &Real::identity(3).data
        ));
        let tall = matrix(3, &[1.0, 2.0, 0.0, 1.0, -1.0, 3.0]);
        for m in [m, tall.clone(), tall.transposed()] {
            let (u, s, v) = m.svd();
            let middle = Real::new(s.len(), s.len(), |r, c| if r == c { s[r] } else { 0.0 });
            assert!(close(
                &u.times(&middle).times(&v.transposed()).data,
                &m.data
            ));
        }
    }

    #[test]
    fn eigenvalues_of_symmetric_rotating_and_general_matrices() {
        let values = |rows, data: &[f64]| matrix(rows, data).eigenvalues();
        assert_eq!(values(2, &[2.0, 1.0, 1.0, 2.0]), [(3.0, 0.0), (1.0, 0.0)]);
        assert_eq!(values(2, &[0.0, -1.0, 1.0, 0.0]), [(0.0, 1.0), (0.0, -1.0)]);
        assert_eq!(values(3, &Real::identity(3).data), [(1.0, 0.0); 3]);
        // Built from known eigenvalues: S · diag(5, 2, −1, 0.5) · S⁻¹
        let s = matrix(
            4,
            &[
                1.0, 2.0, 0.0, 1.0, 0.0, 1.0, 3.0, 1.0, 2.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0, 0.0,
            ],
        );
        let d = Real::new(4, 4, |r, c| {
            if r == c {
                [5.0, 2.0, -1.0, 0.5][r]
            } else {
                0.0
            }
        });
        let m = s.times(&d).times(&s.inverse().unwrap());
        let found: Vec<f64> = m.eigenvalues().iter().map(|v| v.0).collect();
        assert!(close(&found, &[5.0, 2.0, 0.5, -1.0]), "{found:?}");
        // A cyclic shift has the complex cube roots of one.
        let cycle = values(3, &[0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0]);
        assert!((cycle[0].0 - 1.0).abs() < 1e-9 && (cycle[1].1 - 0.75f64.sqrt()).abs() < 1e-9);
    }

    #[test]
    fn eigenvectors_use_small_whole_numbers() {
        let m = matrix(2, &[2.0, 0.0, 1.0, 3.0]);
        assert_eq!(
            m.eigenvectors(),
            [(3.0, vec![vec![0.0, 1.0]]), (2.0, vec![vec![-1.0, 1.0]])]
        );
        assert_eq!(Real::identity(2).eigenvectors()[0].1.len(), 2);
    }

    #[test]
    fn overdetermined_systems_give_the_closest_solution() {
        let m = matrix(3, &[1.0, 0.0, 1.0, 1.0, 1.0, 2.0]);
        assert!(close(&m.solve(&[1.0, 3.0, 5.0]).unwrap(), &[1.0, 2.0]));
        assert!(
            matrix(2, &[1.0, 2.0, 2.0, 4.0])
                .solve(&[1.0, 1.0])
                .is_none()
        );
    }
}
