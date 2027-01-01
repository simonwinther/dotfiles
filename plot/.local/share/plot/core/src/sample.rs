//! Paths of functions and moving points, as fine as the screen needs.
use crate::{
    program::{Machine, Program, stopped},
    view::{Spot, View, clipped},
};
use std::sync::Arc;

const MOST_POINTS: usize = 60_000;
/// How often the distance between two samples may be halved.
const DEEPEST: u8 = 14;
/// How far, in pixels, a path may be from its true position.
const PRECISION: f64 = 0.2;

pub type Path = Vec<Spot>;

/// Samples along a parameter, refined together so that each pass fills whole batches.
struct Trace<'a> {
    machine: Machine,
    /// Turns the outputs at a parameter into a position on the screen.
    place: &'a dyn Fn(f64, &[f64]) -> Spot,
    size: Spot,
    /// Parameter, position on the screen, and how fine the part after it is. `DONE` needs no work.
    points: Vec<(f64, Spot, u8)>,
}
const DONE: u8 = u8::MAX;

fn defined(p: Spot) -> bool {
    p[0].is_finite() && p[1].is_finite()
}
fn distance(a: Spot, b: Spot) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

impl Trace<'_> {
    fn evaluate(&mut self, at: &[f64]) -> Vec<Spot> {
        let count = self.machine.program().outputs();
        let mut columns = vec![vec![0.0; at.len()]; count];
        let mut outputs: Vec<&mut [f64]> = columns.iter_mut().map(Vec::as_mut_slice).collect();
        self.machine.run(&[at], &mut outputs);
        let mut one = vec![0.0; count];
        at.iter()
            .enumerate()
            .map(|(i, t)| {
                columns.iter().zip(&mut one).for_each(|(c, o)| *o = c[i]);
                (self.place)(*t, &one)
            })
            .collect()
    }

    /// Both ends lie beyond the same edge, so nothing between them can be seen.
    fn hidden(&self, a: Spot, b: Spot) -> bool {
        (0..2).any(|axis| {
            let far = self.size[axis] + 4.0;
            a[axis] < -4.0 && b[axis] < -4.0 || a[axis] > far && b[axis] > far
        })
    }

    fn refine(&mut self) {
        // Parts whose neighbors continue in the same direction are straight already.
        for i in 0..self.points.len() - 1 {
            let (a, b) = (self.points[i].1, self.points[i + 1].1);
            let straight = |before: Spot, a: Spot, after: Spot| {
                (0..2).all(|k| (before[k] - 2.0 * a[k] + after[k]).abs() < 4.0 * PRECISION)
            };
            let done = if defined(a) != defined(b) {
                false
            } else if !defined(a) || self.hidden(a, b) {
                true
            } else {
                i > 0
                    && i + 2 < self.points.len()
                    && straight(self.points[i - 1].1, a, b)
                    && straight(a, b, self.points[i + 2].1)
            };
            self.points[i].2 = if done { DONE } else { 0 };
        }
        for _ in 0..DEEPEST {
            let open: Vec<usize> = (0..self.points.len() - 1)
                .filter(|i| self.points[*i].2 != DONE)
                .collect();
            if open.is_empty() || self.points.len() + open.len() > MOST_POINTS || stopped() {
                return;
            }
            let middles: Vec<f64> = open
                .iter()
                .map(|i| 0.5 * (self.points[*i].0 + self.points[*i + 1].0))
                .collect();
            let places = self.evaluate(&middles);
            let mut next = Vec::with_capacity(self.points.len() + open.len());
            let mut new = open.iter().zip(middles).zip(places).peekable();
            for (i, point) in self.points.iter().enumerate() {
                let Some(((_, t), p)) = new.next_if(|((at, _), _)| **at == i) else {
                    next.push(*point);
                    continue;
                };
                let (a, b, level) = (point.1, self.points[i + 1].1, point.2 + 1);
                let part = |a: Spot, b: Spot| match (defined(a), defined(b)) {
                    (false, false) => DONE,
                    (true, true) if self.hidden(a, b) => DONE,
                    _ => level,
                };
                let middle = [0.5 * (a[0] + b[0]), 0.5 * (a[1] + b[1])];
                let settled = defined(a)
                    && defined(b)
                    && defined(p)
                    && distance(middle, p) < PRECISION
                    && level > 1;
                next.push((point.0, a, if settled { DONE } else { part(a, p) }));
                next.push((t, p, if settled { DONE } else { part(p, b) }));
            }
            self.points = next;
        }
    }

    /// Cut the samples where the path is undefined or jumps, in plane coordinates.
    fn paths(self, view: &View) -> Vec<Path> {
        let mut out = vec![];
        let mut current: Path = vec![];
        let margin = 8.0;
        let (low, high) = (
            [-margin, -margin],
            [self.size[0] + margin, self.size[1] + margin],
        );
        let mut finish = |current: &mut Path| {
            if current.len() > 1 {
                clipped(current, low, high, &mut out);
            }
            current.clear();
        };
        for (i, (_, p, level)) in self.points.iter().enumerate() {
            if !defined(*p) {
                finish(&mut current);
                continue;
            }
            current.push(*p);
            // Still far apart at the finest level: a jump or a pole.
            if let Some((_, next, _)) = self.points.get(i + 1)
                && *level != DONE
                && *level >= DEEPEST
                && defined(*next)
                && distance(*p, *next) > 1.5
            {
                finish(&mut current);
            }
        }
        finish(&mut current);
        for path in &mut out {
            thin(path, 0.06);
            path.iter_mut().for_each(|p| *p = view.to_plane(*p));
        }
        out
    }
}

/// Drop points that lie on the way between their neighbors.
pub fn thin(path: &mut Path, tolerance: f64) {
    if path.len() < 3 {
        return;
    }
    let mut kept = vec![path[0]];
    let mut start = 0;
    // The directions that pass every skipped point closely enough.
    let mut cone: Option<(f64, f64)> = None;
    for i in 1..path.len() {
        let (a, p) = (path[start], path[i]);
        let away = distance(a, p);
        let direction = (p[1] - a[1]).atan2(p[0] - a[0]);
        let spread = if away > tolerance {
            (tolerance / away).asin()
        } else {
            std::f64::consts::PI
        };
        let turn = |angle: f64, from: f64| {
            let turned = angle - from;
            turned - std::f64::consts::TAU * (turned / std::f64::consts::TAU).round()
        };
        match cone {
            None if spread < 3.0 => cone = Some((direction - spread, direction + spread)),
            None => {}
            Some((low, high)) => {
                let middle = 0.5 * (low + high);
                let offset = turn(direction, middle);
                let half = 0.5 * (high - low);
                // A path may also come back towards where it started.
                let back = distance(a, path[i - 1]) > away;
                if offset.abs() > half || back {
                    kept.push(path[i - 1]);
                    start = i - 1;
                    let (a, p) = (path[start], path[i]);
                    let away = distance(a, p).max(tolerance);
                    let direction = (p[1] - a[1]).atan2(p[0] - a[0]);
                    let spread = (tolerance / away).asin();
                    cone = Some((direction - spread, direction + spread));
                } else {
                    let (a, b) = (
                        (middle + offset - spread).max(low),
                        (middle + offset + spread).min(high),
                    );
                    cone = Some((a, b));
                }
            }
        }
    }
    kept.push(path[path.len() - 1]);
    *path = kept;
}

/// The graph of y = f(x), or of x = f(y) when it is sideways.
pub fn function(f: &Arc<Program>, sideways: bool, view: &View) -> Vec<Path> {
    let axis = usize::from(sideways);
    let count = view.size[axis].ceil().max(2.0) as usize + 8;
    let (from, _) = view.range(axis);
    // A slight shift keeps poles such as the one of 1/x between two samples.
    let at: Vec<f64> = (0..count)
        .map(|i| from + (i as f64 - 3.957) / view.unit[axis])
        .collect();
    let place =
        |t: f64, out: &[f64]| view.to_screen(if sideways { [out[0], t] } else { [t, out[0]] });
    trace(f, &at, &place, view)
}

/// The path of a moving point.
pub fn curve(f: &Arc<Program>, from: f64, to: f64, view: &View) -> Vec<Path> {
    const START: usize = 640;
    let at: Vec<f64> = (0..=START)
        .map(|i| from + (to - from) * i as f64 / START as f64)
        .collect();
    let place = |_: f64, out: &[f64]| view.to_screen([out[0], out[1]]);
    trace(f, &at, &place, view)
}

fn trace(
    f: &Arc<Program>,
    at: &[f64],
    place: &dyn Fn(f64, &[f64]) -> Spot,
    view: &View,
) -> Vec<Path> {
    let mut trace = Trace {
        machine: Machine::new(f.clone()),
        place,
        size: view.size,
        points: vec![],
    };
    let places = trace.evaluate(at);
    trace.points = at
        .iter()
        .copied()
        .zip(places)
        .map(|(t, p)| (t, p, DONE))
        .collect();
    trace.refine();
    trace.paths(view)
}

/// The path of a point in space, with details down to a share of the space it crosses.
pub fn space_curve(f: &Arc<Program>, from: f64, to: f64, detail: f64) -> Vec<Vec<[f64; 3]>> {
    let mut machine = Machine::new(f.clone());
    let mut evaluate = |at: &[f64]| {
        let mut columns = [
            vec![0.0; at.len()],
            vec![0.0; at.len()],
            vec![0.0; at.len()],
        ];
        let [x, y, z] = &mut columns;
        machine.run(&[at], &mut [x, y, z]);
        (0..at.len())
            .map(|i| [columns[0][i], columns[1][i], columns[2][i]])
            .collect::<Vec<_>>()
    };
    let mut at: Vec<f64> = (0..=400)
        .map(|i| from + (to - from) * f64::from(i) / 400.0)
        .collect();
    let mut places = evaluate(&at);
    let fine = |p: [f64; 3]| p.iter().all(|v| v.is_finite());
    let apart =
        |a: [f64; 3], b: [f64; 3]| (0..3).map(|k| (a[k] - b[k]).powi(2)).sum::<f64>().sqrt();
    for _ in 0..8 {
        let split: Vec<usize> = (1..at.len())
            .filter(|i| {
                let (a, b) = (places[i - 1], places[*i]);
                let bend = |before: [f64; 3], a: [f64; 3], b: [f64; 3]| {
                    let middle = [0, 1, 2].map(|k| 0.5 * (before[k] + b[k]));
                    apart(middle, a) > detail
                };
                fine(a) != fine(b)
                    || fine(a)
                        && (*i > 1 && fine(places[i - 2]) && bend(places[i - 2], a, b)
                            || i + 1 < at.len() && fine(places[i + 1]) && bend(a, b, places[i + 1]))
            })
            .collect();
        if split.is_empty() || at.len() + split.len() > 12_000 || stopped() {
            break;
        }
        let middles: Vec<f64> = split.iter().map(|i| 0.5 * (at[i - 1] + at[*i])).collect();
        let new = evaluate(&middles);
        let mut merged = (
            Vec::with_capacity(at.len() + split.len()),
            Vec::with_capacity(at.len() + split.len()),
        );
        let mut next = split.iter().zip(middles).zip(new).peekable();
        for i in 0..at.len() {
            if let Some(((_, t), p)) = next.next_if(|((s, _), _)| **s == i) {
                merged.0.push(t);
                merged.1.push(p);
            }
            merged.0.push(at[i]);
            merged.1.push(places[i]);
        }
        (at, places) = merged;
    }
    let mut out = vec![vec![]];
    for p in places {
        if fine(p) {
            out.last_mut().expect("one path").push(p);
        } else if !out.last().is_some_and(Vec::is_empty) {
            out.push(vec![]);
        }
    }
    out.retain(|path| path.len() > 1);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sheet::{Object, evaluate};

    fn paths(text: &str, view: &View) -> Vec<Path> {
        let line = evaluate(
            &[text.into()],
            [view.range(0), view.range(1), (-5.0, 5.0)],
            false,
        )
        .remove(0);
        assert_eq!(line.problem, None, "{text}");
        match &line.objects[0] {
            Object::Function { f, sideways } => function(f, *sideways, view),
            Object::Curve { f, from, to } => curve(f, *from, *to, view),
            other => panic!("{other:?}"),
        }
    }
    fn view() -> View {
        View::new((-10.0, 10.0), (-6.0, 6.0), [1000.0, 600.0])
    }

    #[test]
    fn smooth_functions_need_few_points_and_stay_exact() {
        let view = view();
        let found = paths("sin(x)", &view);
        assert_eq!(found.len(), 1);
        assert!(found[0].len() < 400, "{}", found[0].len());
        for pair in found[0].windows(2) {
            let x = 0.5 * (pair[0][0] + pair[1][0]);
            let y = 0.5 * (pair[0][1] + pair[1][1]);
            assert!((y - x.sin()).abs() * view.unit[1] < 0.3);
        }
    }

    #[test]
    fn poles_and_jumps_break_the_path() {
        let view = view();
        assert_eq!(paths("1/x", &view).len(), 2);
        assert_eq!(paths("tan(x)", &view).len(), 7);
        assert_eq!(paths("floor(x/4)", &view).len(), 6);
        assert_eq!(paths("sign(x)", &view).len(), 2);
        // Steep but unbroken functions stay in one piece.
        assert_eq!(paths("1000x", &view).len(), 1);
        assert_eq!(paths("tanh(10000 x)", &view).len(), 1);
        assert_eq!(paths("1/x^2", &view).len(), 2);
    }

    #[test]
    fn paths_reach_the_edge_of_where_they_are_defined() {
        let view = view();
        let start = paths("sqrt(x - 1)", &view)[0][0];
        assert!(
            (start[0] - 1.0).abs() < 1e-4 && start[1].abs() < 0.01,
            "{start:?}"
        );
        let half = &paths("sqrt(4 - x^2)", &view)[0];
        assert!((half[0][0] + 2.0).abs() < 1e-4 && (half[half.len() - 1][0] - 2.0).abs() < 1e-4);
        let bounded = &paths("x^2 {0 < x < 2}", &view)[0];
        assert!(bounded[0][0].abs() < 1e-3 && (bounded[bounded.len() - 1][0] - 2.0).abs() < 1e-3);
    }

    #[test]
    fn moving_points_close_their_path() {
        let view = view();
        let circle = &paths("(3cos t, 3sin t)", &view)[0];
        assert!(distance(circle[0], circle[circle.len() - 1]) < 1e-9);
        assert!(circle.iter().all(|p| (p[0].hypot(p[1]) - 3.0).abs() < 1e-9));
        // A polar rose turns sharply in the middle.
        assert_eq!(paths("r = 4cos(3θ)", &view).len(), 1);
    }

    #[test]
    fn difficult_functions_stay_within_their_budget() {
        let start = std::time::Instant::now();
        for text in [
            "sin(1/x)",
            "sin(1000x)",
            "x sin(1/x^2)",
            "tan(100x)",
            "gamma(x)",
            "mod(x, 0.01)",
        ] {
            let points: usize = paths(text, &view()).iter().map(Vec::len).sum();
            assert!(points <= MOST_POINTS * 2, "{text} took {points} points");
        }
        assert!(start.elapsed().as_millis() < 2_000, "{:?}", start.elapsed());
    }
}
