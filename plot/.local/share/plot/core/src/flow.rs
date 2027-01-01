//! Where everything goes that moves with the velocity of a field: single paths, evenly spaced
//! lines for the plane and for space, and the places where nothing moves.
//!
//! All lengths are in pixels, so that every picture gets the same amount of detail. In space,
//! half of the box counts as 300 pixels.
use crate::{
    format,
    marks::Mark,
    mesh::{self, Body, Space},
    program::{Machine, Program, stopped},
    sample::{Path, thin},
    view::{Spot, View, clipped},
};
use std::{array::from_fn, sync::Arc};

/// The longest step along a path.
const PACE: f64 = 8.0;
/// How much the distance to a neighbor may change within one step: enough for a picture, and
/// enough for a single path that has to come back to its start.
const ROUGH: f64 = 0.5;
const CAREFUL: f64 = 0.125;
/// Half of the box in space.
const HALF: f64 = 300.0;
/// The distance between two arrowheads on the same line, and the shortest path that has one.
const EVERY: f64 = 230.0;
const SHORT: f64 = 27.0;

fn dot<const N: usize>(a: [f64; N], b: [f64; N]) -> f64 {
    (0..N).map(|k| a[k] * b[k]).sum()
}
fn between<const N: usize>(a: [f64; N], b: [f64; N], share: f64) -> [f64; N] {
    from_fn(|k| a[k] + share * (b[k] - a[k]))
}
fn apart<const N: usize>(a: [f64; N], b: [f64; N]) -> f64 {
    let by: [f64; N] = from_fn(|k| a[k] - b[k]);
    dot(by, by).sqrt()
}
/// How far a position is from a straight line between two others.
fn beside<const N: usize>(p: [f64; N], a: [f64; N], b: [f64; N]) -> f64 {
    let along: [f64; N] = from_fn(|k| b[k] - a[k]);
    let by = from_fn(|k| p[k] - a[k]);
    let share = dot(by, along) / dot(along, along).max(1e-300);
    apart(p, between(a, b, share.clamp(0.0, 1.0)))
}
/// The solution of as many linear equations as there are unknowns.
fn solved<const N: usize>(mut m: [[f64; N]; N], mut right: [f64; N]) -> [f64; N] {
    for k in 0..N {
        let largest = |a: &usize, b: &usize| m[*a][k].abs().total_cmp(&m[*b][k].abs());
        let best = (k..N).max_by(largest).unwrap_or(k);
        m.swap(k, best);
        right.swap(k, best);
        for i in (0..N).filter(|i| *i != k) {
            let factor = m[i][k] / m[k][k];
            m[i] = from_fn(|j| m[i][j] - factor * m[k][j]);
            right[i] -= factor * right[k];
        }
    }
    from_fn(|k| right[k] / m[k][k])
}
fn length<const N: usize>(path: &[[f64; N]]) -> f64 {
    path.windows(2).map(|pair| apart(pair[0], pair[1])).sum()
}
/// The position at some distance along a path.
fn along<const N: usize>(path: &[[f64; N]], mut at: f64) -> [f64; N] {
    for pair in path.windows(2) {
        let size = apart(pair[0], pair[1]);
        if at <= size && size > 0.0 {
            return between(pair[0], pair[1], at.max(0.0) / size);
        }
        at -= size;
    }
    path[path.len() - 1]
}

/// How things move around a place where nothing moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rest {
    Saddle,
    StableNode,
    UnstableNode,
    StableSpiral,
    UnstableSpiral,
    Center,
    /// The field is too flat around it to tell.
    Unclear,
}
impl Rest {
    pub fn label(self) -> &'static str {
        match self {
            Rest::Saddle => "Saddle",
            Rest::StableNode => "Stable node",
            Rest::UnstableNode => "Unstable node",
            Rest::StableSpiral => "Stable spiral",
            Rest::UnstableSpiral => "Unstable spiral",
            Rest::Center => "Center",
            Rest::Unclear => "Equilibrium",
        }
    }
}

/// A place of rest on the screen, with how the velocity changes around it.
#[derive(Clone, Copy, Debug)]
struct Still {
    at: Spot,
    slopes: [[f64; 2]; 2],
}
impl Still {
    /// Half of the trace, the determinant, and the largest entry.
    fn measures(&self) -> (f64, f64, f64) {
        let [[a, b], [c, d]] = self.slopes;
        let scale = [a, b, c, d].iter().fold(0.0, |most, v| v.abs().max(most));
        (0.5 * (a + d), a * d - b * c, scale)
    }
    fn is_saddle(&self) -> bool {
        self.measures().1 < 0.0
    }

    /// The directions that never turn, with the rate at which things move along them.
    fn straight(&self) -> Vec<(f64, Spot)> {
        let [[a, b], [c, d]] = self.slopes;
        let (half, whole, scale) = self.measures();
        let spread = half * half - whole;
        if spread < -1e-9 * scale * scale || whole.abs() <= 1e-9 * scale * scale {
            return vec![];
        }
        let spread = spread.max(0.0).sqrt();
        let mut found: Vec<(f64, Spot)> = vec![];
        for value in [half - spread, half + spread] {
            let (first, second) = ([b, value - a], [value - d, c]);
            let (one, other) = (dot(first, first).sqrt(), dot(second, second).sqrt());
            if one.max(other) <= 1e-7 * scale {
                // Everything moves straight in or out.
                return vec![(half, [1.0, 0.0]), (half, [0.0, 1.0])];
            }
            let direction = if one > other {
                first.map(|v| v / one)
            } else {
                second.map(|v| v / other)
            };
            if found.iter().all(|(_, v)| dot(*v, direction).abs() < 0.9999) {
                found.push((value, direction));
            }
        }
        found
    }
}

/// A step along the flow.
struct Stride<const N: usize> {
    middle: [f64; N],
    end: [f64; N],
    /// Where the flow goes at the end.
    direction: [f64; N],
}

/// Where a line leads that the flow runs into.
enum Slide<const N: usize> {
    Along(Stride<N>),
    Rest,
    /// There is no such line, or it bends too much.
    Nowhere,
}

/// Notices when a path does not get anywhere for some steps. The more there are, the closer to
/// a saddle it can turn.
struct Patience<const N: usize> {
    most: usize,
    at: [f64; N],
    steps: usize,
}
impl<const N: usize> Patience<N> {
    fn new(at: [f64; N], care: f64) -> Self {
        let most = (50.0 / care) as usize;
        Self { most, at, steps: 0 }
    }
    fn ends(&mut self, p: [f64; N]) -> bool {
        const TINY: f64 = 0.05;
        self.steps += 1;
        if apart(p, self.at) > TINY {
            (self.at, self.steps) = (p, 0);
        }
        self.steps > self.most
    }
}

/// Why a path ends.
#[derive(Clone, Copy, PartialEq, Eq)]
enum End {
    /// It is back where it started.
    Start,
    /// It goes around where it has been before.
    Itself,
    /// It comes to a place of rest.
    Rest,
    /// It leaves for good.
    Away,
    Elsewhere,
}

/// Moves positions along a field as it looks on the screen.
struct Drift<const N: usize> {
    machine: Machine,
    /// Where the screen begins, and how far one pixel reaches along each axis.
    zero: [f64; N],
    pixel: [f64; N],
    /// The corners of what can be seen.
    low: [f64; N],
    high: [f64; N],
    /// `ROUGH` or `CAREFUL`.
    care: f64,
}

impl<const N: usize> Drift<N> {
    fn position(&self, p: [f64; N]) -> [f64; N] {
        from_fn(|k| self.zero[k] + p[k] * self.pixel[k])
    }
    fn on_screen(&self, position: &[f64]) -> [f64; N] {
        from_fn(|k| (position[k] - self.zero[k]) / self.pixel[k])
    }
    /// How far a position is outside of what can be seen.
    fn outside(&self, p: [f64; N]) -> f64 {
        let beyond = (0..N).map(|k| (self.low[k] - p[k]).max(p[k] - self.high[k]));
        beyond.fold(0.0, f64::max)
    }
    /// The longest side of what can be seen.
    fn side(&self) -> f64 {
        let sides = (0..N).map(|k| self.high[k] - self.low[k]);
        sides.fold(0.0, f64::max)
    }

    /// In pixels per unit of time.
    fn velocity(&mut self, p: [f64; N]) -> [f64; N] {
        let mut v = [0.0; N];
        let position = self.position(p);
        self.machine.point(&position, &mut v);
        from_fn(|k| v[k] / self.pixel[k])
    }
    fn direction(&mut self, p: [f64; N]) -> Option<[f64; N]> {
        let v = self.velocity(p);
        let most = v.iter().fold(0.0f64, |most, v| most.max(v.abs()));
        if most == 0.0 || most.is_infinite() {
            return None;
        }
        let v = v.map(|v| v / most);
        let size = dot(v, v).sqrt();
        (size > 0.0).then(|| v.map(|v| v / size))
    }
    /// How each part of the velocity changes along each axis.
    fn slopes(&mut self, p: [f64; N]) -> [[f64; N]; N] {
        const SIDE: f64 = 1e-3;
        let mut slopes = [[0.0; N]; N];
        for k in 0..N {
            let (mut before, mut after) = (p, p);
            before[k] -= SIDE;
            after[k] += SIDE;
            let (before, after) = (self.velocity(before), self.velocity(after));
            for i in 0..N {
                slopes[i][k] = (after[i] - before[i]) / (2.0 * SIDE);
            }
        }
        slopes
    }

    /// Go along the flow from a position with a known direction, or against it when `by` is
    /// negative. The step gets shorter in sharp bends, and there is none where everything rests.
    fn step(&mut self, p: [f64; N], direction: [f64; N], by: f64) -> Option<Stride<N>> {
        const SHORT: f64 = 0.25;
        const LEAST: f64 = 1e-9;
        let stride = self.shorter(p, direction, by, SHORT);
        if stride.is_some() {
            return stride;
        }
        match self.slide(p, by.signum()) {
            Slide::Along(stride) => Some(stride),
            Slide::Rest => None,
            Slide::Nowhere => self.shorter(p, direction, by.clamp(-SHORT, SHORT), LEAST),
        }
    }
    fn shorter(
        &mut self,
        p: [f64; N],
        direction: [f64; N],
        mut by: f64,
        least: f64,
    ) -> Option<Stride<N>> {
        while by.abs() > least {
            let stride = self.stride(p, direction, by);
            if stride.is_some() {
                return stride;
            }
            by *= 0.5;
        }
        None
    }
    fn stride(&mut self, p: [f64; N], a: [f64; N], by: f64) -> Option<Stride<N>> {
        const SHARP: f64 = 0.93;
        const EXACT: f64 = 0.1;
        const NOISE: f64 = 1e-12;
        let ahead = |v: [f64; N], by: f64| from_fn(|k| p[k] + v[k] * by);
        let b = self.direction(ahead(a, 0.5 * by))?;
        let c = self.direction(ahead(b, 0.5 * by))?;
        // Where neighbors come together or part quickly, only short steps keep their distances in
        // proportion. A path that almost touches an axis would come back somewhere else.
        if dot(a, b) < SHARP || apart(b, c) > self.care * apart(a, b) + NOISE {
            return None;
        }
        let d = self.direction(ahead(c, by))?;
        let end = ahead(from_fn(|k| (a[k] + 2.0 * (b[k] + c[k]) + d[k]) / 6.0), by);
        let direction = self.direction(end)?;
        // How far a method of a lower order would end from here.
        let error = 0.1 * by.abs() * apart(d, direction);
        // Hermite interpolation between both ends.
        let middle = from_fn(|k| 0.5 * (p[k] + end[k]) + 0.125 * by * (a[k] - direction[k]));
        (error < EXACT && dot(a, d) >= SHARP && dot(a, direction) >= SHARP).then_some(Stride {
            middle,
            end,
            direction,
        })
    }

    /// A step along a line that the flow runs into from both sides, much faster than it moves on
    /// along that line. `stride` would need very many steps there.
    fn slide(&mut self, p: [f64; N], sign: f64) -> Slide<N> {
        const STEEP: f64 = 2.0;
        const FASTER: f64 = 50.0;
        const LEAST: f64 = 0.2;
        let (v, slopes) = (self.velocity(p), self.slopes(p));
        let speed = dot(v, v).sqrt();
        // The sum of all rates at which neighbors part, and the sum of the products of any two.
        let whole: f64 = (0..N).map(|i| slopes[i][i]).sum();
        let squares: f64 = (0..N)
            .map(|i| dot(slopes[i], from_fn(|k| slopes[k][i])))
            .sum();
        let pairs = 0.5 * (whole * whole - squares);
        if -sign * whole < STEEP * speed || whole * whole < FASTER * pairs.abs() {
            return Slide::Nowhere;
        }
        let (mut time, mut waits) = (sign * PACE / speed, false);
        for _ in 0..6 {
            let Some(stride) = self.slid(p, time) else {
                time *= 0.5;
                continue;
            };
            let size = apart(p, stride.end);
            if size < LEAST {
                if waits {
                    let rests = pairs > 0.0;
                    return if rests { Slide::Rest } else { Slide::Nowhere };
                }
                // The line itself may be much slower than the way to it.
                let v = self.velocity(stride.end);
                (time, waits) = (sign * PACE / dot(v, v).sqrt(), true);
            } else if size < 1.5 * PACE && self.is_exact(p, time, &stride) {
                return Slide::Along(stride);
            } else {
                time *= 0.5;
            }
        }
        Slide::Nowhere
    }
    fn slid(&mut self, p: [f64; N], time: f64) -> Option<Stride<N>> {
        let middle = self.later(p, 0.5 * time)?;
        let end = self.later(middle, 0.5 * time)?;
        self.direction(end).map(|direction| Stride {
            middle,
            end,
            direction,
        })
    }
    /// Whether a step ends in the direction it takes, and leads to the same line in one part
    /// instead of two.
    fn is_exact(&mut self, p: [f64; N], time: f64, stride: &Stride<N>) -> bool {
        const STRAIGHT: f64 = 0.995;
        const EXACT: f64 = 0.1;
        let by: [f64; N] = from_fn(|k| time.signum() * (stride.end[k] - p[k]));
        let size = dot(by, by).sqrt();
        let Some(once) = self.later(p, time) else {
            return false;
        };
        let off: [f64; N] = from_fn(|k| once[k] - stride.end[k]);
        let ahead = dot(off, stride.direction);
        let aside = (dot(off, off) - ahead * ahead).max(0.0).sqrt();
        let straight = dot(by, stride.direction) > STRAIGHT * size;
        straight && aside < EXACT && ahead.abs() < 0.25 * size
    }
    /// Where something is after some time if it moves with the velocity that it has at the end
    /// (Euler's implicit method). However long that takes, it ends close to the line that the
    /// flow runs into.
    fn later(&mut self, p: [f64; N], time: f64) -> Option<[f64; N]> {
        let mut end = p;
        for _ in 0..8 {
            let (v, slopes) = (self.velocity(end), self.slopes(end));
            let one = |i: usize, k: usize| f64::from(u8::from(i == k));
            let equations: [[f64; N]; N] =
                from_fn(|i| from_fn(|k| one(i, k) - time * slopes[i][k]));
            let by = solved(equations, from_fn(|k| p[k] + time * v[k] - end[k]));
            end = from_fn(|k| end[k] + by[k]);
            let size = dot(by, by).sqrt();
            if size < 1e-4 {
                return Some(end);
            }
            if !size.is_finite() {
                break;
            }
        }
        None
    }

    /// Follow the flow from a position until it comes to one of some places of rest, leaves for
    /// good, or only repeats itself.
    fn follow(&mut self, start: [f64; N], sign: f64, rests: &[[f64; N]]) -> (Vec<[f64; N]>, End) {
        const LONG: f64 = 60_000.0;
        const MOST: usize = 40_000;
        // How often a path may come back very close to itself. More would fill whole areas.
        const ROUNDS: usize = 4;
        // A path may leave the view and come back, but not from far away or after a long time.
        const FAR: f64 = 3.0;
        let most_unseen = (150.0 / self.care) as usize;
        let mut unseen = 0;
        let mut path = vec![start];
        let Some(mut direction) = self.direction(start) else {
            return (path, End::Elsewhere);
        };
        let far = FAR * self.side();
        let (mut p, mut reach, mut pace) = (start, 0.0, PACE);
        // A place that the path has passed. It moves on less and less often, so that a path that
        // goes around in circles comes back to it at some time.
        let mut mark = (start, 0.0);
        let mut rounds = 0;
        let mut patience = Patience::new(start, self.care);
        while reach < LONG && path.len() < MOST && !stopped() {
            let away = self.outside(p);
            unseen = if away > 0.0 { unseen + 1 } else { 0 };
            if away > far || unseen > most_unseen {
                return (path, End::Away);
            }
            let by = (2.0 * pace).min(PACE + 0.1 * away);
            let Some(stride) = self.step(p, direction, sign * by) else {
                break;
            };
            pace = apart(p, stride.end);
            if patience.ends(p) {
                break;
            }
            for q in [stride.middle, stride.end] {
                // How close it passes, and how close is still a full turn.
                let passes = |(at, before): ([f64; N], f64)| {
                    let since: f64 = reach - before;
                    (since > 1.5 * PACE).then(|| (beside(at, p, q), since.min(2_000.0)))
                };
                let same = |(gap, turn): (f64, f64)| gap < 0.12 + 1e-4 * turn;
                if passes((start, 0.0)).is_some_and(same) {
                    path.push(start);
                    return (path, End::Start);
                }
                path.push(q);
                if let Some((gap, turn)) = passes(mark)
                    && gap < 1.6e-3 * turn
                {
                    rounds += 1;
                    if same((gap, turn)) || rounds == ROUNDS {
                        return (path, End::Itself);
                    }
                    mark = (q, reach);
                }
                let left = reach > 1.5 * PACE;
                reach += apart(p, q);
                if left && let Some(rest) = rests.iter().find(|rest| beside(**rest, p, q) < 1.5) {
                    path.push(*rest);
                    return (path, End::Rest);
                }
                if reach > 2.0 * mark.1 + 50.0 {
                    mark = (q, reach);
                }
                p = q;
            }
            direction = stride.direction;
        }
        (path, End::Elsewhere)
    }
    /// The whole path through a position.
    fn through(&mut self, start: [f64; N]) -> Vec<[f64; N]> {
        let (ahead, end) = self.follow(start, 1.0, &[]);
        let mut path = match end {
            End::Start => vec![],
            _ => self.follow(start, -1.0, &[]).0,
        };
        path.reverse();
        path.pop();
        path.extend(ahead);
        path
    }
}

impl Drift<3> {
    fn deep(f: &Arc<Program>, space: &Space, care: f64) -> Self {
        Self {
            machine: Machine::new(f.clone()),
            zero: space.center,
            pixel: space.half.map(|half| half / HALF),
            low: [-HALF; 3],
            high: [HALF; 3],
            care,
        }
    }
}

impl Drift<2> {
    fn flat(f: &Arc<Program>, view: &View, care: f64) -> Self {
        Self {
            machine: Machine::new(f.clone()),
            zero: view.to_plane([0.0; 2]),
            pixel: [1.0 / view.unit[0], -1.0 / view.unit[1]],
            low: [0.0; 2],
            high: view.size,
            care,
        }
    }

    /// Every place of rest that can be seen, and those close to the edges.
    fn stills(&mut self, border: f64) -> Vec<Still> {
        const CELL: f64 = 24.0;
        const MOST: usize = 300;
        let (low, high) = (self.low.map(|v| v - border), self.high.map(|v| v + border));
        let count = [0, 1].map(|k| ((high[k] - low[k]) / CELL).ceil().clamp(1.0, 400.0) as usize);
        let cell = [0, 1].map(|k| (high[k] - low[k]) / count[k] as f64);
        let place = |i: usize, j: usize| [low[0] + i as f64 * cell[0], low[1] + j as f64 * cell[1]];
        let wide = count[0] + 1;
        let (x, y): (Vec<f64>, Vec<f64>) = (0..wide * (count[1] + 1))
            .map(|i| self.position(place(i % wide, i / wide)).into())
            .unzip();
        let (mut u, mut v) = (vec![0.0; x.len()], vec![0.0; x.len()]);
        self.machine.run(&[&x, &y], &mut [&mut u, &mut v]);
        // Both parts of the velocity change their sign around a place of rest.
        let turns = |values: &[f64], i: usize| {
            let corners = [i, i + 1, i + wide, i + wide + 1].map(|i| values[i]);
            corners.iter().any(|v| *v <= 0.0) && corners.iter().any(|v| *v >= 0.0)
        };
        let starts: Vec<usize> = (0..wide * count[1])
            .filter(|i| i % wide < count[0] && turns(&u, *i) && turns(&v, *i))
            .collect();
        let mut found: Vec<Still> = vec![];
        for i in starts.into_iter().take(MOST) {
            let middle = place(i % wide, i / wide);
            let middle = [middle[0] + 0.5 * cell[0], middle[1] + 0.5 * cell[1]];
            if let Some(still) = self.still(middle)
                && found.iter().all(|other| apart(other.at, still.at) > 1.0)
            {
                found.push(still);
            }
        }
        found
    }

    /// Newton's method for a velocity of zero, close to a position.
    fn still(&mut self, start: Spot) -> Option<Still> {
        const NEAR: f64 = 40.0;
        let mut at = start;
        for _ in 0..40 {
            let slopes = self.slopes(at);
            let by = solved(slopes, self.velocity(at));
            let size = dot(by, by).sqrt();
            if !size.is_finite() {
                return None;
            }
            let share = (NEAR / size).min(1.0);
            at = [at[0] - share * by[0], at[1] - share * by[1]];
            if apart(at, start) > NEAR {
                return None;
            }
            if size < 1e-8 {
                return Some(Still { at, slopes });
            }
        }
        None
    }

    fn rest(&mut self, still: &Still) -> Rest {
        let (half, whole, scale) = still.measures();
        if whole.abs() <= 1e-9 * scale * scale {
            Rest::Unclear
        } else if whole < 0.0 {
            Rest::Saddle
        } else if half * half - whole >= -1e-9 * scale * scale {
            if half < 0.0 {
                Rest::StableNode
            } else {
                Rest::UnstableNode
            }
        } else if half.abs() <= 1e-7 * scale {
            // Only paths tell whether something draws them in after all.
            const START: f64 = 12.0;
            match self.turn(still.at, START, 1.0) {
                Some(end) if (end - START).abs() < 0.01 => Rest::Center,
                Some(end) if end < START => Rest::StableSpiral,
                Some(_) => Rest::UnstableSpiral,
                None => Rest::Unclear,
            }
        } else if half < 0.0 {
            Rest::StableSpiral
        } else {
            Rest::UnstableSpiral
        }
    }

    /// Follow a path that starts to the right of a place once around it, and tell how far to
    /// the right it comes back.
    fn turn(&mut self, center: Spot, start: f64, sign: f64) -> Option<f64> {
        const MOST: usize = 4_000;
        let mut p = [center[0] + start, center[1]];
        let mut direction = self.direction(p)?;
        let mut behind = false;
        let mut patience = Patience::new(p, self.care);
        let mut last = PACE;
        for _ in 0..MOST {
            let away = self.outside(p);
            if away > self.side() {
                return None;
            }
            // Short steps close to the middle keep the result exact.
            let pace = (0.1 * apart(p, center)).clamp(0.5, PACE + 0.1 * away);
            let pace = pace.min(2.0 * last);
            let stride = self.step(p, direction, sign * pace)?;
            let q = stride.end;
            last = apart(p, q);
            if patience.ends(p) {
                return None;
            }
            behind |= q[0] < center[0];
            let (before, after) = (p[1] - center[1], q[1] - center[1]);
            if behind && before * after <= 0.0 && q[0] > center[0] {
                // The height changes evenly enough over a step to solve for the crossing.
                let (mut low, mut high) = ((0.0, before), (apart(p, q), after));
                let mut x = p[0] + (q[0] - p[0]) * before / (before - after);
                for _ in 0..6 {
                    let by = low.0 - low.1 * (high.0 - low.0) / (high.1 - low.1);
                    if !by.is_finite() || by.abs() < 1e-9 {
                        break;
                    }
                    let Some(Stride { end, .. }) = self.stride(p, direction, sign * by) else {
                        break;
                    };
                    x = end[0];
                    let height = end[1] - center[1];
                    if height.abs() < 1e-9 {
                        break;
                    }
                    if height * low.1 > 0.0 {
                        low = (by, height);
                    } else {
                        high = (by, height);
                    }
                }
                return Some(x - center[0]);
            }
            (p, direction) = (q, stride.direction);
        }
        None
    }
    /// The closed line around a place that paths from its middle approach, in or against the
    /// direction of time.
    fn circle(&mut self, center: Spot, sign: f64) -> Option<Path> {
        const START: f64 = 3.0;
        const EVEN: f64 = 0.125;
        let mut at = START;
        for _ in 0..30 {
            let once = self.turn(center, at, sign)?;
            if (once - at).abs() < EVEN {
                // Around a center, every line is closed.
                let found = at != START && at > START;
                let start = [center[0] + once, center[1]];
                return found.then(|| self.follow(start, sign, &[]).0);
            }
            let twice = self.turn(center, once, sign)?;
            // Go straight to where the sequence leads once it settles.
            let (first, second) = (once - at, twice - once);
            at = if second.abs() < 0.9 * first.abs() {
                twice + second * second / (first - second)
            } else {
                twice
            };
            if at < 1.0 {
                return None;
            }
        }
        None
    }
}

/// Where arrowheads belong on a path, as lengths along it, when both ends are alike.
fn shared(whole: f64) -> Vec<f64> {
    let count = (whole / EVERY).round().clamp(1.0, 100.0);
    let heads = (0..count as usize).map(|i| whole * (i as f64 + 0.5) / count);
    heads.filter(|_| whole > SHORT).collect()
}
/// The same for a path that goes on outside the view, when one of the arrowheads is given.
fn repeated(whole: f64, one: f64) -> Vec<f64> {
    const ROOM: f64 = 9.0;
    let first = one - ((one - ROOM) / EVERY).floor() * EVERY;
    let heads = (0..).map(|i| first + f64::from(i) * EVERY);
    heads.take_while(|at| *at <= whole - ROOM).collect()
}
/// Whether there is hardly any room between the turns of a path.
fn is_dense(parts: &[Path]) -> bool {
    const ROOM: f64 = 7.0;
    let whole: f64 = parts.iter().map(|part| length(part)).sum();
    let side = |k: usize| {
        let along = || parts.iter().flatten().map(|p| p[k]);
        along().fold(f64::MIN, f64::max) - along().fold(f64::MAX, f64::min)
    };
    whole > 1_000.0 && side(0) * side(1) < ROOM * whole
}
/// The arrowheads that no other part of the same path comes close to.
fn clear<const N: usize>(path: &[[f64; N]], mut heads: Vec<f64>) -> Vec<f64> {
    const GAP: f64 = 11.0;
    let places: Vec<(f64, [f64; N])> = heads.iter().map(|at| (*at, along(path, *at))).collect();
    let mut free = vec![true; heads.len()];
    let mut reach = 0.0;
    for pair in path.windows(2) {
        for ((at, place), free) in places.iter().zip(&mut free) {
            *free &= (reach - at).abs() < 3.0 * GAP || apart(*place, pair[0]) > GAP;
        }
        reach += apart(pair[0], pair[1]);
    }
    let mut free = free.into_iter();
    heads.retain(|_| free.next() == Some(true));
    heads
}

/// A position on one of the lines.
#[derive(Clone, Copy)]
struct Stitch<const N: usize> {
    at: [f32; N],
    direction: [f32; N],
    line: u32,
    /// How far along the line it is, counted from the seed.
    reach: f32,
}

struct Line<const N: usize> {
    path: Vec<[f64; N]>,
    /// Where the arrowheads are, as lengths along the path.
    heads: Vec<f64>,
    kind: Thread,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Thread {
    /// It leads through a saddle, and separates what happens on both sides of it.
    Border,
    /// It leads straight into or out of a node.
    Axis,
    Free,
}

enum Near {
    Nothing,
    Itself,
    Another,
}

/// Lines along the flow that keep their distance from each other.
struct Weave<const N: usize> {
    drift: Drift<N>,
    /// The distance between neighboring lines. Half of it will do where the flow narrows.
    apart: f64,
    /// Lines go on for a bit outside the view, so that they do not change while they leave it.
    border: f64,
    counts: [usize; N],
    cells: Vec<Vec<Stitch<N>>>,
    lines: Vec<Line<N>>,
}

impl<const N: usize> Weave<N> {
    fn new(drift: Drift<N>, apart: f64, border: f64) -> Self {
        let sides = from_fn(|k| drift.high[k] - drift.low[k] + 2.0 * border);
        let counts: [usize; N] = sides.map(|side: f64| (side / apart).ceil() as usize + 1);
        Self {
            drift,
            apart,
            border,
            counts,
            cells: vec![vec![]; counts.iter().product()],
            lines: vec![],
        }
    }

    fn contains(&self, p: [f64; N]) -> bool {
        self.drift.outside(p) <= self.border
    }
    fn cell(&self, p: [f64; N]) -> [usize; N] {
        from_fn(|k| {
            let at = (p[k] - self.drift.low[k] + self.border) / self.apart;
            (at.max(0.0) as usize).min(self.counts[k] - 1)
        })
    }
    fn index(&self, cell: [usize; N]) -> usize {
        (0..N).rev().fold(0, |i, k| i * self.counts[k] + cell[k])
    }
    fn put(&mut self, at: [f64; N], direction: [f64; N], line: u32, reach: f64) {
        let index = self.index(self.cell(at));
        self.cells[index].push(Stitch {
            at: at.map(|v| v as f32),
            direction: direction.map(|v| v as f32),
            line,
            reach: reach as f32,
        });
    }
    /// Undo the latest line at one of its positions.
    fn take(&mut self, at: [f64; N]) {
        let index = self.index(self.cell(at));
        self.cells[index].pop();
    }

    /// What lies closer to a position than some distance. A line that is being drawn is near
    /// itself where it comes back in the same direction, like a spiral.
    fn near(&self, p: [f64; N], gap: f64, own: Option<(u32, f64, [f64; N])>) -> Near {
        let low = self.cell(p.map(|v| v - gap));
        let high = self.cell(p.map(|v| v + gap));
        let (p, gap) = (p.map(|v| v as f32), gap as f32);
        let own = own.map(|(line, reach, v)| (line, reach as f32, v.map(|v| v as f32)));
        let mut near = Near::Nothing;
        let mut cell = low;
        loop {
            for stitch in &self.cells[self.index(cell)] {
                let away = (0..N).map(|k| (p[k] - stitch.at[k]) * (p[k] - stitch.at[k]));
                if away.sum::<f32>() >= gap * gap {
                    continue;
                }
                match own {
                    Some((line, reach, v)) if line == stitch.line => {
                        let along = (0..N).map(|k| v[k] * stitch.direction[k]).sum::<f32>();
                        if (reach - stitch.reach).abs() > 2.5 * gap && along > 0.0 {
                            near = Near::Itself;
                        }
                    }
                    _ => return Near::Another,
                }
            }
            let Some(next) = (0..N).find(|k| cell[*k] < high[*k]) else {
                return near;
            };
            cell[next] += 1;
            cell[..next].copy_from_slice(&low[..next]);
        }
    }
    fn is_free(&self, p: [f64; N], gap: f64) -> bool {
        self.contains(p) && matches!(self.near(p, gap, None), Near::Nothing)
    }

    /// Follow the flow from a seed until the view ends or another line is close. Tells whether
    /// the line came back to the seed.
    fn walk(&mut self, seed: [f64; N], sign: f64) -> (Vec<[f64; N]>, bool) {
        const MOST: usize = 3_000;
        let close = 0.5 * self.apart;
        let line = self.lines.len() as u32;
        let mut path = vec![];
        let Some(mut direction) = self.drift.direction(seed) else {
            return (path, false);
        };
        let (mut p, mut reach, mut pace) = (seed, 0.0, PACE);
        let mut patience = Patience::new(seed, self.drift.care);
        let first = direction.map(|v| sign * v);
        // Where it came close to itself, unless it turns out to close.
        let mut cut: Option<(usize, f64)> = None;
        'steps: while path.len() < MOST {
            let by = (2.0 * pace).min(PACE);
            let Some(stride) = self.drift.step(p, direction, sign * by) else {
                break;
            };
            pace = apart(p, stride.end);
            if patience.ends(p) {
                break;
            }
            for q in [stride.middle, stride.end] {
                reach += apart(p, q);
                if reach > 2.0 * PACE && beside(seed, p, q) < 0.6 {
                    path.push(seed);
                    return (path, true);
                }
                match self.near(q, close, Some((line, sign * reach, stride.direction))) {
                    Near::Another => break 'steps,
                    Near::Itself if cut.is_none() => cut = Some((path.len(), reach)),
                    _ => {}
                }
                // A full turn that hardly spirals goes on until it is beside its start.
                let ahead = dot(from_fn(|k| seed[k] - q[k]), first);
                if ahead > 0.0
                    && apart(seed, q) < 1.5 * close
                    && let Some((count, _)) = &mut cut
                {
                    *count = path.len() + 1;
                }
                if cut.is_some_and(|(_, at)| reach - at > 2.0 * close + PACE) {
                    break 'steps;
                }
                path.push(q);
                self.put(q, stride.direction, line, sign * reach);
                if !self.contains(q) {
                    break 'steps;
                }
                p = q;
            }
            direction = stride.direction;
        }
        if let Some((count, _)) = cut {
            let count = count.min(path.len());
            for p in path.drain(count..).rev().collect::<Vec<_>>() {
                self.take(p);
            }
        }
        (path, false)
    }

    /// Add the line through a seed, unless there is hardly any room for it.
    fn grow(&mut self, seed: [f64; N], least: f64) -> bool {
        let Some(direction) = self.drift.direction(seed) else {
            return false;
        };
        self.put(seed, direction, self.lines.len() as u32, 0.0);
        let (ahead, closed) = self.walk(seed, 1.0);
        let mut path = if closed {
            vec![]
        } else {
            self.walk(seed, -1.0).0
        };
        path.reverse();
        path.push(seed);
        let before = length(&path);
        path.extend(ahead);
        let whole = length(&path);
        // Lines that leave the view are longer than they look.
        let cut = !self.contains(path[0]) || !self.contains(path[path.len() - 1]);
        let least = if cut { 0.5 * least } else { least };
        if !closed && whole < least {
            for p in path.into_iter().rev() {
                self.take(p);
            }
            return false;
        }
        let mut heads = if closed {
            shared(whole)
        } else {
            repeated(whole, before)
        };
        if heads.is_empty() {
            heads = shared(whole);
        }
        self.lines.push(Line {
            path,
            heads,
            kind: Thread::Free,
        });
        true
    }
}

/// Where lines went through before, so that a picture changes smoothly while something moves.
#[derive(Clone, Default)]
pub struct Seeds {
    spots: Vec<Spot>,
    unit: Spot,
}

impl Weave<2> {
    const APART: f64 = 30.0;
    const BORDER: f64 = 24.0;

    /// The lines that tell most about a flow: through saddles, around in circles that others
    /// approach, and straight into or out of nodes.
    fn outline(&mut self, stills: &[Still]) {
        let rests: Vec<Spot> = stills.iter().map(|still| still.at).collect();
        let (saddles, others): (Vec<&Still>, Vec<&Still>) =
            stills.iter().partition(|still| still.is_saddle());
        self.radiate(&saddles, Thread::Border, &rests);
        self.encircle(&others);
        // Nobody can tell them apart from the lines around them when there are many.
        const CROWD: usize = 24;
        if others.len() <= CROWD {
            self.radiate(&others, Thread::Axis, &rests);
        }
    }
    fn radiate(&mut self, stills: &[&Still], kind: Thread, rests: &[Spot]) {
        for still in stills {
            for (value, direction) in still.straight() {
                for side in [1.5, -1.5] {
                    let start = from_fn(|k| still.at[k] + side * direction[k]);
                    let sign = value.signum();
                    let (mut path, end) = self.drift.follow(start, sign, rests);
                    path.insert(0, still.at);
                    if kind == Thread::Axis && !self.fits(&mut path) || self.repeats(&path) {
                        continue;
                    }
                    let whole = length(&path);
                    let mut heads = match end {
                        End::Rest => shared(whole),
                        _ => repeated(whole, 0.5 * EVERY),
                    };
                    if sign < 0.0 {
                        path.reverse();
                        heads.iter_mut().for_each(|at| *at = whole - *at);
                    }
                    self.lay(path, heads, kind);
                }
            }
        }
    }
    fn encircle(&mut self, stills: &[&Still]) {
        for still in stills {
            for sign in [1.0, -1.0] {
                let Some(mut path) = self.drift.circle(still.at, sign) else {
                    continue;
                };
                if !self.repeats(&path) {
                    if sign < 0.0 {
                        path.reverse();
                    }
                    let heads = shared(length(&path));
                    self.lay(path, heads, Thread::Border);
                }
            }
        }
    }
    /// Whether a line has already been drawn from its other end.
    fn repeats(&self, path: &Path) -> bool {
        let middle = along(path, 0.5 * length(path));
        self.contains(middle) && matches!(self.near(middle, 1.5, None), Near::Another)
    }
    /// Cut a path where it comes close to others, away from its start where they all meet.
    fn fits(&self, path: &mut Path) -> bool {
        let start = path[0];
        let away = |p: &Spot| apart(start, *p) > 1.5 * self.apart;
        let Some(first) = path.iter().position(away) else {
            return true;
        };
        let near = |p: &Spot| matches!(self.near(*p, 0.5 * self.apart, None), Near::Another);
        if near(&path[first]) {
            return false;
        }
        if let Some(end) = path.iter().skip(first).position(near) {
            path.truncate(first + end);
        }
        true
    }
    /// Add a finished line.
    fn lay(&mut self, path: Path, heads: Vec<f64>, kind: Thread) {
        let line = self.lines.len() as u32;
        let mut reach = 0.0;
        for pair in path.windows(2) {
            let size = apart(pair[0], pair[1]);
            reach += size;
            if self.contains(pair[1]) && size > 0.0 {
                let direction = from_fn(|k| (pair[1][k] - pair[0][k]) / size);
                self.put(pair[1], direction, line, reach);
            }
        }
        self.lines.push(Line { path, heads, kind });
    }

    /// Put lines beside every line, until there is no more room.
    fn spread(&mut self, from: usize) {
        let mut next = from;
        while next < self.lines.len() && !stopped() {
            let path = std::mem::take(&mut self.lines[next].path);
            for pair in path.windows(2).step_by(2) {
                let scale = self.apart / apart(pair[0], pair[1]);
                let aside = [0, 1].map(|k| (pair[1][k] - pair[0][k]) * scale);
                for side in [1.0, -1.0] {
                    let seed = [pair[0][0] - side * aside[1], pair[0][1] + side * aside[0]];
                    if self.is_free(seed, 0.98 * self.apart) {
                        self.grow(seed, 4.0 * self.apart);
                    }
                }
            }
            self.lines[next].path = path;
            next += 1;
        }
    }
    /// Reach the parts of the view that no line has led to.
    fn fill(&mut self) {
        for i in 0..self.cells.len() {
            if stopped() {
                break;
            }
            let middle = |i: usize| (i as f64 + 0.5) * self.apart - self.border;
            let seed = [middle(i % self.counts[0]), middle(i / self.counts[0])];
            let lines = self.lines.len();
            if self.is_free(seed, self.apart) && self.grow(seed, 2.0 * self.apart) {
                self.spread(lines);
            }
        }
    }

    /// Lines over the whole view.
    fn cover(f: &Arc<Program>, view: &View, seeds: &Seeds, border: f64) -> Self {
        let mut weave = Self::new(Drift::flat(f, view, ROUGH), Self::APART, border);
        let stills = weave.drift.stills(border);
        weave.outline(&stills);
        let first = weave.lines.len();
        // Lines that come closer to each other while zooming out make room for others.
        let shrinks = (0..2).any(|k| view.unit[k] < 0.999 * seeds.unit[k]);
        let room = if shrinks { 0.7 } else { 0.5 } * Self::APART;
        for seed in &seeds.spots {
            let seed = view.to_screen(*seed);
            if weave.is_free(seed, room) {
                weave.grow(seed, Self::APART);
            }
        }
        for still in &stills {
            // Rings around the middle look best when the first one is small.
            let seed = [still.at[0] + 0.6 * Self::APART, still.at[1]];
            if weave.is_free(seed, 0.55 * Self::APART) {
                weave.grow(seed, Self::APART);
            }
        }
        // Rings can only close when they come before the lines that begin elsewhere.
        weave.spread(first);
        weave.spread(0);
        weave.fill();
        weave
    }
    /// Seeds for the same lines with the same arrowheads.
    fn seeds(&self, view: &View) -> Seeds {
        let seen = |p: &Spot| self.drift.outside(*p) == 0.0;
        let seed = |line: &Line<2>| {
            let closed = line.path[0] == line.path[line.path.len() - 1];
            let whole = length(&line.path);
            // The arrowheads of a closed line are halfway between its seeds, and those of others
            // are seeds themselves. In the middle of a line, a seed moves both ends least.
            let (by, best) = if closed {
                (0.5 * whole / line.heads.len().max(1) as f64, 0.0)
            } else {
                (0.0, 0.5 * whole)
            };
            let mut seeds: Vec<f64> = line.heads.iter().map(|at| at - by).collect();
            seeds.sort_by(|a, b| (a - best).abs().total_cmp(&(b - best).abs()));
            let mut seeds = seeds.into_iter().map(|at| along(&line.path, at));
            seeds
                .find(seen)
                .or_else(|| line.path.iter().copied().find(seen))
        };
        let free = self.lines.iter().filter(|line| line.kind == Thread::Free);
        Seeds {
            spots: free.filter_map(seed).map(|p| view.to_plane(p)).collect(),
            unit: view.unit,
        }
    }
}

/// The visible parts of a path on the screen, in plane coordinates.
pub fn visible(path: &Path, view: &View) -> Vec<Path> {
    let mut paths = vec![];
    clipped(
        path,
        [-8.0; 2],
        [view.size[0] + 8.0, view.size[1] + 8.0],
        &mut paths,
    );
    for path in &mut paths {
        thin(path, 0.06);
        path.iter_mut().for_each(|p| *p = view.to_plane(*p));
    }
    paths
}
fn stroke(paths: Vec<Path>, width: f64, alpha: f64) -> Mark {
    Mark::Stroke {
        paths,
        width,
        alpha,
        dashed: false,
    }
}
/// A piece of a path that is just long enough for an arrowhead.
fn head<const N: usize>(path: &[[f64; N]], at: f64, size: f64) -> Option<[[f64; N]; 2]> {
    let ends = [at - 0.5 * size, at + 0.5 * size].map(|at| along(path, at));
    (apart(ends[0], ends[1]) > 0.7 * size).then_some(ends)
}
/// An arrowhead for a line that stands out.
fn large(path: &Path, at: f64, view: &View) -> Option<Mark> {
    head(path, at, 13.0).map(|[from, to]| Mark::Arrow {
        from: view.to_plane(from),
        to: view.to_plane(to),
        alpha: 1.0,
    })
}

/// The path through a position, both ways in time, with arrowheads in the direction of the flow.
pub fn orbit(f: &Arc<Program>, start: Spot, view: &View) -> Vec<Mark> {
    let path = Drift::flat(f, view, CAREFUL).through(view.to_screen(start));
    let mut parts = vec![];
    clipped(&path, [0.0; 2], view.size, &mut parts);
    let width = if is_dense(&parts) { 0.6 } else { 1.0 };
    let mut marks = vec![stroke(visible(&path, view), width, 1.0)];
    for part in &parts {
        let heads = clear(part, shared(length(part)));
        marks.extend(heads.into_iter().filter_map(|at| large(part, at, view)));
    }
    marks
}

/// Two corners around everything that a path comes to, unless it leaves for good.
pub fn reach(f: &Arc<Program>, start: &[f64]) -> Option<[Vec<f64>; 2]> {
    match start {
        [x, y] => extent(f, [*x, *y]),
        [x, y, z] => extent(f, [*x, *y, *z]),
        _ => None,
    }
}
fn extent<const N: usize>(f: &Arc<Program>, start: [f64; N]) -> Option<[Vec<f64>; 2]> {
    let far = start.iter().fold(0.0f64, |far, v| far.max(v.abs()));
    let mut size = if far > 0.0 { 1.5 * far } else { 1.0 };
    for _ in 0..10 {
        let mut drift = Drift {
            machine: Machine::new(f.clone()),
            zero: [0.0; N],
            pixel: [size / HALF; N],
            low: [-HALF; N],
            high: [HALF; N],
            care: CAREFUL,
        };
        let (path, end) = drift.follow(drift.on_screen(&start), 1.0, &[]);
        if end != End::Away && path.iter().all(|p| drift.outside(*p) == 0.0) {
            let side = |pick: fn(f64, f64) -> f64| {
                let corner = |a: [f64; N], b: &[f64; N]| from_fn(|k| pick(a[k], b[k]));
                drift.position(path.iter().fold(path[0], corner)).to_vec()
            };
            return Some([side(f64::min), side(f64::max)]);
        }
        size *= 2.0;
    }
    None
}

/// Lines along a flow, evenly spaced over the whole view.
pub fn portrait(f: &Arc<Program>, view: &View, seeds: &mut Seeds) -> Vec<Mark> {
    let weave = Weave::cover(f, view, seeds, Weave::BORDER);
    *seeds = weave.seeds(view);
    let (mut thin, mut thick) = (vec![], vec![]);
    let (mut small, mut others) = (vec![], vec![]);
    for Line { path, heads, kind } in &weave.lines {
        if *kind == Thread::Border {
            thick.extend(visible(path, view));
            others.extend(heads.iter().filter_map(|at| large(path, *at, view)));
        } else {
            thin.extend(visible(path, view));
            let heads = heads.iter().filter_map(|at| head(path, *at, 9.0));
            small.extend(heads.map(|[from, to]| (view.to_plane(from), view.to_plane(to), 1.0)));
        }
    }
    let mut marks = vec![
        stroke(thin, 0.65, 0.8),
        Mark::Arrows(small),
        stroke(thick, 1.0, 1.0),
    ];
    marks.extend(others);
    marks
}

/// The places of rest in a view, in plane coordinates.
pub fn rests(f: &Arc<Program>, view: &View) -> Vec<(Spot, Rest)> {
    let mut drift = Drift::flat(f, view, CAREFUL);
    let stills = drift.stills(0.0);
    stills
        .iter()
        .map(|still| {
            let at = view.to_plane(still.at);
            // Round numbers stay round, although the search took place in pixels.
            let place = [0, 1].map(|k| format::rounded(at[k], 1e-9 / view.unit[k]));
            (place, drift.rest(still))
        })
        .collect()
}

/// Add a path to a picture of space. Its arrowheads are as large as those of thin vectors.
fn deepen<const N: usize>(
    body: &mut Body,
    path: &[[f64; N]],
    heads: &[f64],
    look: (f32, f32),
    place: &dyn Fn([f64; N]) -> [f32; 3],
) {
    const FLAT: f64 = 0.2;
    const LONG: f64 = 26.0;
    let (width, alpha) = look;
    let mut kept = vec![path[0]];
    let mut last = 0;
    for i in 1..path.len() {
        let next = (i + 1).min(path.len() - 1);
        let straight =
            |k: usize| next > i && k - last < 24 && beside(path[k], path[last], path[next]) < FLAT;
        if !(last + 1..=i).all(straight) {
            kept.push(path[i]);
            last = i;
        }
    }
    body.lines.push(mesh::Line {
        path: kept.into_iter().map(place).collect(),
        width,
        alpha,
        through: 0.3,
    });
    let heads = heads.iter().filter_map(|at| head(path, *at, LONG));
    body.arrows.extend(heads.map(|[from, to]| mesh::Arrow {
        from: place(from),
        to: place(to),
        width,
        alpha,
    }));
}
/// The floor of a box, seen from above.
fn floor(space: &Space, side: f64) -> View {
    View::new(space.range(0), space.range(1), [side; 2])
}

/// Lines along a flow through the box, or on its floor.
pub fn fill(f: &Arc<Program>, space: &Space, body: &mut Body) {
    const APART: f64 = 105.0;
    const SIDE: usize = 7;
    const LOOK: (f32, f32) = (1.6, 0.85);
    if f.outputs() == 2 {
        let view = floor(space, 440.0);
        let place = |p: Spot| {
            let [x, y] = view.to_plane(p);
            space.boxed([x, y, 0.0])
        };
        let weave = Weave::cover(f, &view, &Seeds::default(), 0.0);
        for Line { path, heads, kind } in &weave.lines {
            let look = if *kind == Thread::Border {
                (2.4, 1.0)
            } else {
                LOOK
            };
            deepen(body, path, heads, look, &place);
        }
        return;
    }
    let mut weave = Weave::new(Drift::deep(f, space, ROUGH), APART, 0.0);
    for i in 0..SIDE.pow(3) {
        if stopped() {
            break;
        }
        // Far from each other at first.
        let i = i * 101 % SIDE.pow(3);
        let cell = [i % SIDE, i / SIDE % SIDE, i / SIDE / SIDE];
        let seed = cell.map(|i| HALF * ((i as f64 + 0.5) / SIDE as f64 * 2.0 - 1.0));
        if weave.is_free(seed, APART) {
            weave.grow(seed, 3.0 * APART);
        }
    }
    for Line { path, heads, .. } in &weave.lines {
        deepen(body, path, heads, LOOK, &|p| p.map(|v| (v / HALF) as f32));
    }
}
/// The path through a position in space, or on the floor.
pub fn trace(f: &Arc<Program>, start: &[f64], space: &Space, body: &mut Body) {
    const LOOK: (f32, f32) = (2.4, 1.0);
    const FINE: (f32, f32) = (1.5, 1.0);
    if f.outputs() == 2 {
        let view = floor(space, 900.0);
        let start = view.to_screen([start[0], start[1]]);
        let path = Drift::flat(f, &view, CAREFUL).through(start);
        let place = |p: Spot| {
            let [x, y] = view.to_plane(p);
            space.boxed([x, y, 0.0])
        };
        let heads = clear(&path, shared(length(&path)));
        let look = if is_dense(std::slice::from_ref(&path)) {
            FINE
        } else {
            LOOK
        };
        deepen(body, &path, &heads, look, &place);
        return;
    }
    let mut drift = Drift::deep(f, space, CAREFUL);
    let path = drift.through(drift.on_screen(start));
    let whole = length(&path);
    let look = if whole > 40.0 * HALF { FINE } else { LOOK };
    let heads = clear(&path, shared(whole));
    deepen(body, &path, &heads, look, &|p| p.map(|v| (v / HALF) as f32));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sheet::{Object, evaluate};

    fn flow(text: &str) -> Arc<Program> {
        let line = evaluate(&[text.into()], [(-10.0, 10.0); 3], false).remove(0);
        assert_eq!(line.problem, None, "{text}");
        match &line.objects[0] {
            Object::Flow(f) => f.clone(),
            other => panic!("{text}: {other:?}"),
        }
    }
    fn view() -> View {
        View::new((-10.0, 10.0), (-6.0, 6.0), [1000.0, 600.0])
    }
    fn lines(marks: &[Mark]) -> Vec<&Path> {
        let strokes = marks.iter().filter_map(|mark| match mark {
            Mark::Stroke { paths, .. } => Some(paths),
            _ => None,
        });
        strokes.flatten().collect()
    }

    #[test]
    fn paths_follow_the_flow_and_close() {
        let turning = flow("x' = [-y, x]");
        let marks = orbit(&turning, [2.0, 0.0], &view());
        let paths = lines(&marks);
        assert_eq!(paths.len(), 1);
        let path = paths[0];
        assert!(path.iter().all(|p| (p[0].hypot(p[1]) - 2.0).abs() < 1e-3));
        assert!(apart(path[0], path[path.len() - 1]) < 1e-9);
        // A large circle leaves the view above and below.
        assert_eq!(lines(&orbit(&turning, [8.0, 0.0], &view())).len(), 3);
        // The energy of a pendulum stays the same, even close to where it stands on its head.
        let swinging = flow("x' = [y, -sin(x)]");
        let energy = |p: &Spot| 0.5 * p[1] * p[1] - p[0].cos();
        for start in [[1.0, 0.0], [3.1, 0.0], [0.0, 2.05]] {
            let marks = orbit(&swinging, start, &view());
            for p in lines(&marks).into_iter().flatten() {
                assert!(
                    (energy(p) - energy(&start)).abs() < 2e-3,
                    "{p:?} from {start:?}"
                );
            }
        }
        // Everything ends in the middle, however often it goes around before.
        let marks = orbit(&flow("x' = [y, -x - y/5]"), [5.0, 0.0], &view());
        let away = lines(&marks)
            .into_iter()
            .flatten()
            .map(|p| p[0].hypot(p[1]));
        assert!(away.fold(9.0, f64::min) < 0.02);
    }

    #[test]
    fn paths_close_even_if_they_almost_touch_an_axis() {
        let hunting = flow("x' = [x (2 - y), y (x - 1)]");
        // This stays the same along every path.
        let kept = |p: &Spot| p[0] - p[0].ln() + p[1] - 2.0 * p[1].ln();
        let view = View::new((-2.0, 18.0), (-2.0, 18.0), [800.0, 800.0]);
        for start in [[2.0, 2.0], [1.0, 9.0], [12.0, 2.0]] {
            let path = Drift::flat(&hunting, &view, CAREFUL).through(view.to_screen(start));
            assert_eq!(path[0], path[path.len() - 1], "from {start:?}");
            for p in path.iter().map(|p| view.to_plane(*p)) {
                let steep = (1.0 - 1.0 / p[0]).hypot(1.0 - 2.0 / p[1]);
                let off = (kept(&p) - kept(&start)).abs() / steep;
                assert!(off < 0.02, "{p:?} from {start:?} is {off} away");
            }
        }
    }

    #[test]
    fn paths_go_on_where_the_flow_runs_together() {
        // A fast approach to a circle that has long slow parts.
        for (stiff, widest) in [(3, 2.0233), (10, 2.0143), (100, 2.0015)] {
            let text = format!("x' = [y, {stiff} (1 - x^2) y - x]");
            let high = 2.0 + 1.5 * f64::from(stiff);
            let view = View::new((-4.0, 4.0), (-high, high), [1000.0, 600.0]);
            let marks = portrait(&flow(&text), &view, &mut Seeds::default());
            let Mark::Stroke { paths, .. } = &marks[2] else {
                panic!()
            };
            assert_eq!(paths.len(), 1, "{text}");
            let circle = &paths[0];
            assert_eq!(circle[0], circle[circle.len() - 1], "{text}");
            let wide = circle.iter().map(|p| p[0]).fold(0.0, f64::max);
            assert!((wide - widest).abs() < 0.01, "{text}: {wide}");
            let start = view.to_screen([3.5, 1.0]);
            let path = Drift::flat(&flow(&text), &view, CAREFUL).through(start);
            let far = path.iter().map(|p| view.to_plane(*p)[0]);
            assert!(far.fold(f64::MAX, f64::min) < -1.99, "{text}");
        }
        // One direction is a thousand times slower than the other.
        let marks = orbit(
            &flow("x' = [-1.62, 1.7; 0.92, -0.97] x"),
            [-0.87, -3.73],
            &view(),
        );
        let away = lines(&marks).into_iter().flatten();
        let away = away.map(|p| p[0].hypot(p[1])).fold(9.0, f64::min);
        assert!(away < 0.01, "{away}");
    }

    #[test]
    fn places_of_rest_are_found_and_named() {
        for (text, wanted) in [
            ("x' = [2, 1; 1, -1] x", Rest::Saddle),
            ("x' = [-2, 1; 1, -2] x", Rest::StableNode),
            ("x' = [3, 0; 1, 2] x", Rest::UnstableNode),
            ("x' = -x", Rest::StableNode),
            ("x' = [0, 1; -1, -0.4] x", Rest::StableSpiral),
            ("x' = [1, 2; -2, 0] x", Rest::UnstableSpiral),
            ("x' = [0, 1; -4, 0] x", Rest::Center),
            // The slopes alone cannot tell these from a center.
            ("x' = [y - x^3/9, -x - y^3/9]", Rest::StableSpiral),
            ("x' = [y + x^3/9, -x]", Rest::UnstableSpiral),
            ("x' = [y, -x - x^3]", Rest::Center),
        ] {
            let found = rests(&flow(text), &view());
            assert_eq!(found.len(), 1, "{text}: {found:?}");
            assert!(
                found[0].0.iter().all(|v| v.abs() < 1e-9),
                "{text}: {found:?}"
            );
            assert_eq!(found[0].1, wanted, "{text}");
        }
        let mut found = rests(&flow("x' = [y, -sin(x)]"), &view());
        found.sort_by(|a, b| a.0[0].total_cmp(&b.0[0]));
        let kinds: Vec<_> = found.iter().map(|(_, rest)| *rest).collect();
        use Rest::{Center, Saddle};
        assert_eq!(
            kinds,
            [Saddle, Center, Saddle, Center, Saddle, Center, Saddle]
        );
        assert!((found[4].0[0] - std::f64::consts::PI).abs() < 1e-9);
        assert!(rests(&flow("x' = [1, x]"), &view()).is_empty());
        assert!(rests(&flow("x' = [1/x, y]"), &view()).is_empty());
    }

    /// Positions on every line, a few pixels apart.
    fn dense(marks: &[Mark], view: &View) -> Vec<Spot> {
        let mut spots = vec![];
        for path in lines(marks) {
            let path: Path = path.iter().map(|p| view.to_screen(*p)).collect();
            let whole = length(&path);
            let count = (whole / 4.0).ceil();
            spots.extend((0..=count as usize).map(|i| along(&path, whole * i as f64 / count)));
        }
        spots
    }

    #[test]
    fn lines_cover_the_whole_view_evenly() {
        let view = view();
        for text in [
            "x' = [0, 1; -1, -0.4] x",
            "x' = [2, 1; 1, -1] x",
            "x' = [y, -sin(x)]",
            "x' = [y, (1 - x^2) y - x]",
            "x' = [1, 0]",
            "x' = [sqrt(x), 1]",
        ] {
            let marks = portrait(&flow(text), &view, &mut Seeds::default());
            let spots = dense(&marks, &view);
            let mut empty = 0;
            for i in 0..20 {
                for j in 0..12 {
                    let at = [25.0 + 50.0 * f64::from(i), 25.0 + 50.0 * f64::from(j)];
                    let near = spots.iter().map(|p| apart(*p, at)).fold(f64::MAX, f64::min);
                    let defined = !text.contains("sqrt") || at[0] > 530.0;
                    empty += usize::from(defined && near > 1.4 * Weave::APART);
                }
            }
            assert!(empty < 6, "{text}: {empty} places without lines");
        }
        // The path that all others approach stands out.
        let marks = portrait(
            &flow("x' = [y, (1 - x^2) y - x]"),
            &view,
            &mut Seeds::default(),
        );
        let Mark::Stroke { paths, .. } = &marks[2] else {
            panic!()
        };
        assert_eq!(paths.len(), 1);
        assert_eq!(paths[0][0], paths[0][paths[0].len() - 1]);
        let widest = paths[0].iter().map(|p| p[0]).fold(0.0, f64::max);
        assert!((widest - 2.0086).abs() < 0.01, "{widest}");
    }

    #[test]
    fn lines_stay_in_place_while_something_moves() {
        let still = view();
        let same = |before: &[Spot], after: &[Spot], by: f64| {
            let kept = |p: &&Spot| after.iter().any(|q| apart(**p, *q) < by);
            before.iter().filter(kept).count() as f64 / before.len() as f64
        };
        for text in [
            "x' = [0, 1; -1, -0.4] x",
            "x' = [2, 1; 1, -1] x",
            "x' = [y, -sin(x)]",
        ] {
            let f = flow(text);
            let mut seeds = Seeds::default();
            let before = dense(&portrait(&f, &still, &mut seeds), &still);
            let again = dense(&portrait(&f, &still, &mut seeds.clone()), &still);
            assert!(same(&before, &again, 3.0) > 0.97, "{text} at rest");
            let moved = still.moved([7.0, 4.0]);
            let after = dense(&portrait(&f, &moved, &mut seeds), &still);
            let share = same(&before, &after, 3.0);
            eprintln!("{text}: {share:.3} of the lines stay while the view moves");
            assert!(share > 0.9, "{text}: only {share} stay");
        }
        let mut seeds = Seeds::default();
        let before = dense(
            &portrait(&flow("x' = [0, 1; -1, -0.40] x"), &still, &mut seeds),
            &still,
        );
        let after = dense(
            &portrait(&flow("x' = [0, 1; -1, -0.41] x"), &still, &mut seeds),
            &still,
        );
        let share = same(&before, &after, 6.0);
        eprintln!("{share:.3} of the lines stay while the matrix changes");
        assert!(share > 0.9, "only {share} stay");
    }

    #[test]
    fn a_full_screen_of_lines_is_ready_within_a_frame() {
        let view = View::new((-10.0, 10.0), (-6.0, 6.0), [1600.0, 960.0]);
        for text in [
            "x' = [0, 1; -1, -0.4] x",
            "x' = [y, -sin(x)]",
            "x' = [y, (1 - x^2) y - x]",
            "x' = [2, 1; 1, -1] x",
            "x' = [sin(x) cos(y), cos(x + y)]",
        ] {
            let f = flow(text);
            let mut seeds = Seeds::default();
            portrait(&f, &view, &mut seeds);
            let start = std::time::Instant::now();
            let count = 5;
            for _ in 0..count {
                portrait(&f, &view, &mut seeds);
            }
            let time = start.elapsed() / count;
            eprintln!(
                "{text} on a full screen: {time:?} with {} seeds",
                seeds.spots.len()
            );
            assert!(time.as_millis() < 150, "{text}: {time:?}");
        }
    }

    #[test]
    fn paths_reach_as_far_as_they_go() {
        let reached = |text: &str| {
            let line = evaluate(&[text.into()], [(-10.0, 10.0); 3], false).remove(0);
            assert_eq!(line.problem, None, "{text}");
            match &line.objects[0] {
                Object::Orbit { f, start } => reach(f, start),
                _ => panic!("{text}"),
            }
        };
        let near = |found: Option<[Vec<f64>; 2]>, low: &[f64], high: &[f64], by: f64| {
            let [a, b] = found.unwrap();
            let same = |a: &[f64], b: &[f64]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < by);
            assert!(same(&a, low) && same(&b, high), "{a:?} to {b:?}");
        };
        near(
            reached("ode([-y, x], (30, 40))"),
            &[-50.0; 2],
            &[50.0; 2],
            0.1,
        );
        near(reached("ode(x' = -x, (3, 1))"), &[0.0; 2], &[3.0, 1.0], 0.1);
        let lorenz = "ode([10 (y - x), x (28 - z) - y, x y - 8/3 z], (1, 1, 1))";
        near(
            reached(lorenz),
            &[-18.0, -24.0, 1.0],
            &[19.0, 27.0, 47.0],
            2.5,
        );
        assert_eq!(reached("ode(x' = x, (1, 1))"), None);
    }
}
