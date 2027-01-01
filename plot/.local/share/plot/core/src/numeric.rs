//! Special positions of functions of one variable.
use crate::program::{Machine, Program};
use std::sync::Arc;

pub const SAMPLES: usize = 2_048;

/// Evenly spaced positions, slightly off the usual round numbers so that a
/// root or pole at 0 lies between two samples instead of on one.
fn positions(from: f64, to: f64) -> Vec<f64> {
    let step = (to - from) / SAMPLES as f64;
    (0..=SAMPLES + 2)
        .map(|i| from + (i as f64 - 1.0 + 0.000_137) * step)
        .collect()
}

pub fn values(program: &Arc<Program>, at: &[f64]) -> Vec<f64> {
    let mut out = vec![0.0; at.len()];
    Machine::new(program.clone()).run(&[at], &mut [&mut out]);
    out
}

/// Halve an interval until it holds one position. Returns nothing at poles and jumps.
pub fn refine(f: &mut dyn FnMut(f64) -> f64, mut a: f64, mut b: f64) -> Option<f64> {
    let (mut fa, fb) = (f(a), f(b));
    let limit = fa.abs().max(fb.abs());
    if fa == 0.0 {
        return Some(a);
    }
    if fb == 0.0 {
        return Some(b);
    }
    for _ in 0..200 {
        let middle = 0.5 * (a + b);
        if middle <= a || middle >= b {
            break;
        }
        let value = f(middle);
        if value == 0.0 {
            return Some(middle);
        }
        if (value < 0.0) == (fa < 0.0) {
            (a, fa) = (middle, value);
        } else {
            b = middle;
        }
    }
    let close = f(a).abs().min(f(b).abs());
    (close <= limit * 1e-3).then_some(if f(a).abs() < f(b).abs() { a } else { b })
}

fn snapped(value: f64, width: f64) -> f64 {
    // Rounding noise around whole numbers would show as 0.9999999.
    let near = (value * 1e6).round() / 1e6;
    if (value - near).abs() < 1e-11 * width.max(1.0) {
        near + 0.0
    } else {
        value
    }
}

/// Where the function crosses or touches zero.
pub fn roots(program: &Arc<Program>, from: f64, to: f64) -> Vec<f64> {
    let mut machine = Machine::new(program.clone());
    let at = positions(from, to);
    crossings(
        &at,
        &values(program, &at),
        &mut |x| machine.at(&[x]),
        from,
        to,
    )
}

/// Where two functions have the same value.
pub fn meetings(f: &Arc<Program>, g: &Arc<Program>, from: f64, to: f64) -> Vec<f64> {
    let at = positions(from, to);
    let gaps: Vec<f64> = values(f, &at)
        .iter()
        .zip(values(g, &at))
        .map(|(a, b)| a - b)
        .collect();
    let (mut f, mut g) = (Machine::new(f.clone()), Machine::new(g.clone()));
    crossings(&at, &gaps, &mut |x| f.at(&[x]) - g.at(&[x]), from, to)
}

/// Zeros of `f`, whose values at many positions are already known.
fn crossings(at: &[f64], y: &[f64], f: &mut dyn FnMut(f64) -> f64, from: f64, to: f64) -> Vec<f64> {
    if !(from < to && (to - from).is_finite()) {
        return vec![];
    }
    let mut found: Vec<f64> = vec![];
    let whole = y.iter().filter(|v| **v == 0.0).count();
    if whole > SAMPLES / 4 {
        // Zero along a whole stretch, which has no separate roots to list.
        return vec![];
    }
    let size = {
        let mut sizes: Vec<f64> = y
            .iter()
            .map(|v| v.abs())
            .filter(|v| v.is_finite())
            .collect();
        sizes.sort_by(f64::total_cmp);
        sizes.get(sizes.len() / 2).copied().unwrap_or(1.0)
    };
    for i in 1..at.len() {
        let (a, b) = (y[i - 1], y[i]);
        if a == 0.0 {
            found.push(at[i - 1]);
        } else if a * b < 0.0 {
            found.extend(refine(f, at[i - 1], at[i]));
        } else if a.is_nan() != b.is_nan() {
            // A function may begin exactly at its root, as √x does.
            let edge = edge(f, at[i - 1], at[i]);
            if f(edge).abs() <= 1e-6 * size.max(1e-9) {
                found.push(edge);
            }
        } else if i + 1 < at.len()
            && b.abs() < a.abs()
            && b.abs() <= y[i + 1].abs()
            && y[i + 1] * b > 0.0
        {
            let mut height = |x: f64| f(x).abs();
            let step = at[i] - at[i - 1];
            let mut x = lowest(&mut height, at[i - 1], at[i + 1]);
            if !is_sharp(&mut height, x, step) {
                x = leveled(&mut height, x, step, 1e-14 * size);
            }
            if f(x).abs() <= 1e-12 * size.max(1e-3) {
                found.push(x);
            }
        }
    }
    clean(found, from, to)
}

fn clean(mut found: Vec<f64>, from: f64, to: f64) -> Vec<f64> {
    let width = to - from;
    found.iter_mut().for_each(|x| *x = snapped(*x, width));
    found.retain(|x| *x >= from - 1e-9 * width && *x <= to + 1e-9 * width);
    found.sort_by(f64::total_cmp);
    found.dedup_by(|a, b| (*a - *b).abs() < 1e-7 * width);
    found
}

/// Where a function stops being defined between a defined and an undefined position.
pub fn edge(f: &mut dyn FnMut(f64) -> f64, a: f64, b: f64) -> f64 {
    let (mut inside, mut outside) = if f(a).is_nan() { (b, a) } else { (a, b) };
    for _ in 0..80 {
        let middle = 0.5 * (inside + outside);
        if middle == inside || middle == outside {
            break;
        }
        if f(middle).is_nan() {
            outside = middle;
        } else {
            inside = middle;
        }
    }
    inside
}

/// The lowest position between two bounds.
fn lowest(f: &mut dyn FnMut(f64) -> f64, mut a: f64, mut b: f64) -> f64 {
    const GOLDEN: f64 = 0.618_033_988_749_894_9;
    let (mut c, mut d) = (b - GOLDEN * (b - a), a + GOLDEN * (b - a));
    let (mut fc, mut fd) = (f(c), f(d));
    for _ in 0..90 {
        if fc < fd {
            (b, d, fd) = (d, c, fc);
            c = b - GOLDEN * (b - a);
            fc = f(c);
        } else {
            (a, c, fc) = (c, d, fd);
            d = a + GOLDEN * (b - a);
            fd = f(d);
        }
    }
    0.5 * (a + b)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Turn {
    Highest,
    Lowest,
}

/// Local extremes, from the zeros of the derivative.
pub fn extrema(
    program: &Arc<Program>,
    slope: &Arc<Program>,
    from: f64,
    to: f64,
) -> Vec<(f64, f64, Turn)> {
    let mut machine = Machine::new(program.clone());
    let step = (to - from) / SAMPLES as f64;
    let mut found = vec![];
    let mut candidates = roots(slope, from, to);
    // Corners such as the one of |x| have no zero slope, but the slope changes sign there.
    let at = positions(from, to);
    let slopes = values(slope, &at);
    for i in 1..at.len() {
        if slopes[i - 1] * slopes[i] < 0.0 {
            let (mut a, mut b) = (at[i - 1], at[i]);
            let mut f = Machine::new(slope.clone());
            let left = f.at(&[a]);
            for _ in 0..80 {
                let middle = 0.5 * (a + b);
                if f.at(&[middle]) * left > 0.0 {
                    a = middle
                } else {
                    b = middle
                }
            }
            candidates.push(0.5 * (a + b));
        }
    }
    for x in clean(candidates, from, to) {
        let y = machine.at(&[x]);
        let near = 0.25 * step;
        let (left, right) = (machine.at(&[x - near]), machine.at(&[x + near]));
        if !y.is_finite() || y.abs() > 1e12 {
            continue;
        }
        let slack = 1e-13 * y.abs().max(1.0);
        if left <= y + slack && right <= y + slack && (left < y || right < y) {
            found.push((x, snapped(y, 1.0), Turn::Highest));
        } else if left >= y - slack && right >= y - slack && (left > y || right > y) {
            found.push((x, snapped(y, 1.0), Turn::Lowest));
        }
    }
    found
}

/// Whether even tiny steps to both sides lead up, so that no rounding errors hide the lowest
/// position.
fn is_sharp(f: &mut dyn FnMut(f64) -> f64, x: f64, step: f64) -> bool {
    [-1e-9, 1e-9].iter().all(|share| {
        let heights = [0.0, 1.0, 2.0, 4.0].map(|k| f(x + k * share * step));
        heights.is_sorted_by(|a, b| a < b)
    })
}

/// Heights hardly change around the lowest position, so find where the slope is level instead.
/// Up to `noise`, a greater height is only a rounding error.
fn leveled(f: &mut dyn FnMut(f64) -> f64, x: f64, step: f64, noise: f64) -> f64 {
    let h = 0.1 * step;
    let mut slope = |x: f64| 8.0 * (f(x + h) - f(x - h)) - (f(x + 2.0 * h) - f(x - 2.0 * h));
    let (mut a, mut b) = (x - h, x + h);
    if !(slope(a) < 0.0 && slope(b) > 0.0) {
        return x;
    }
    for _ in 0..60 {
        let middle = 0.5 * (a + b);
        if slope(middle) < 0.0 {
            a = middle
        } else {
            b = middle
        }
    }
    let level = 0.5 * (a + b);
    // At corners, the slopes of both sides mislead.
    if f(level) <= f(x) + noise { level } else { x }
}

/// Local extremes without a derivative.
pub fn turns(program: &Arc<Program>, from: f64, to: f64) -> Vec<(f64, f64, Turn)> {
    let at = positions(from, to);
    let heights = values(program, &at);
    let step = at[1] - at[0];
    let mut machine = Machine::new(program.clone());
    let mut found = vec![];
    for i in 1..at.len() - 1 {
        let [before, here, after] = [heights[i - 1], heights[i], heights[i + 1]];
        let (turn, sign) = if here > before && here >= after {
            (Turn::Highest, -1.0)
        } else if here < before && here <= after {
            (Turn::Lowest, 1.0)
        } else {
            continue;
        };
        let mut depth = |x: f64| sign * machine.at(&[x]);
        let x = lowest(&mut depth, at[i - 1], at[i + 1]);
        let noise = 1e-14 * depth(x).abs();
        let x = snapped(leveled(&mut depth, x, step, noise), to - from);
        let bottom = depth(x);
        // Next to a jump or a pole, a tiny step already goes most of the way. Differences as
        // small as rounding errors are level ground.
        let gentle = [-1.0, 1.0].iter().all(|side| {
            let [near, far] = [1e-3, 1.0].map(|share| depth(x + side * share * step) - bottom);
            far > 1e-12 * bottom.abs() && near <= 0.3 * far
        });
        if bottom.is_finite() && gentle {
            found.push((x, snapped(sign * bottom, 1.0), turn));
        }
    }
    found
}

/// Follow a function towards a position from both sides.
pub fn limit(program: &Arc<Program>, at: f64) -> Option<f64> {
    let mut machine = Machine::new(program.clone());
    let mut side = |sign: f64| {
        // Extrapolate a sequence of shrinking distances to zero.
        let mut row: Vec<f64> = vec![];
        let mut best = (f64::INFINITY, f64::NAN);
        for i in 0..14 {
            let h = 0.1 * 0.5f64.powi(i);
            let x = if at.is_infinite() {
                at.signum() / h.powi(2)
            } else {
                at + sign * h
            };
            let mut value = machine.at(&[x]);
            let mut next = vec![value];
            for (k, old) in row.iter().enumerate() {
                value += (value - old) / (2f64.powi(k as i32 + 1) - 1.0);
                next.push(value);
            }
            if let (Some(old), Some(new)) = (row.last(), next.last()) {
                let change = (new - old).abs();
                if change < best.0 {
                    best = (change, *new);
                }
            }
            row = next;
        }
        (best.0 <= 1e-6 * best.1.abs().max(1.0)).then_some(best.1)
    };
    let (left, right) = (side(-1.0), side(1.0));
    match (left, right) {
        (Some(a), Some(b)) if (a - b).abs() <= 1e-6 * a.abs().max(1.0) => {
            Some(snapped(0.5 * (a + b), 1e4))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sheet::{Object, evaluate};
    use std::f64::consts::PI;

    fn turning(text: &str) -> Vec<(f64, f64)> {
        let line = evaluate(&[text.into()], [(-10.0, 10.0); 3], false).remove(0);
        let Object::Function { f, .. } = &line.objects[0] else {
            panic!("{text}")
        };
        turns(f, -10.0, 10.0)
            .iter()
            .map(|(x, y, _)| (*x, *y))
            .collect()
    }

    #[test]
    fn turning_points_are_found_without_a_derivative() {
        for (text, expected) in [
            ("x^3 - 3x", vec![(-1.0, 2.0), (1.0, -2.0)]),
            ("|x - 2| + 1", vec![(2.0, 1.0)]),
            ("x^2", vec![(0.0, 0.0)]),
            ("1e6 (x - 3)^2 + 1", vec![(3.0, 1.0)]),
        ] {
            let found = turning(text);
            assert_eq!(found.len(), expected.len(), "{text}: {found:?}");
            for (a, b) in found.iter().zip(&expected) {
                assert!(
                    (a.0 - b.0).abs() < 1e-6 && (a.1 - b.1).abs() < 1e-6,
                    "{text}: {found:?}"
                );
            }
        }
        assert_eq!(turning("sin(x)").len(), 6);
    }

    #[test]
    fn turning_points_are_exact_enough_to_recognize() {
        let first = |text: &str| turning(text).into_iter().find(|(x, _)| *x >= 0.0).unwrap();
        for (text, x) in [
            ("sin(x)", PI / 2.0),
            ("x^3 - x", 1.0 / 3f64.sqrt()),
            ("1e6 + cos(x) - x/9", PI + (1.0f64 / 9.0).asin()),
        ] {
            let found = turning(text)
                .iter()
                .map(|(at, _)| (at - x).abs())
                .fold(f64::INFINITY, f64::min);
            assert!(
                found < if text.starts_with("1e6") { 1e-5 } else { 1e-10 },
                "{text}: {found}"
            );
        }
        assert!(
            first("max(-x, 2x)").0.abs() < 1e-9,
            "corners stay where they are"
        );
    }

    #[test]
    fn poles_and_jumps_are_no_turning_points() {
        for text in ["tan(x)", "1/x", "floor(x)", "mod(x, 1)", "2x + 1", "y = 4"] {
            assert_eq!(turning(text), [], "{text}");
        }
    }
}
