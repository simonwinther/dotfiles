//! The visible part of the plane.

pub type Spot = [f64; 2];

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct View {
    /// The position in the middle.
    pub center: Spot,
    /// Pixels per unit along each axis.
    pub unit: Spot,
    /// Width and height in pixels.
    pub size: Spot,
}

/// How far one can zoom before positions run out of precision.
const SMALLEST: f64 = 1e-9;
const LARGEST: f64 = 1e12;

impl View {
    pub fn new(x: (f64, f64), y: (f64, f64), size: Spot) -> Self {
        let mut view = Self {
            center: [0.5 * (x.0 + x.1), 0.5 * (y.0 + y.1)],
            unit: [size[0] / (x.1 - x.0), size[1] / (y.1 - y.0)],
            size,
        };
        view.settle();
        view
    }

    /// The same scale on both axes around the origin.
    pub fn standard(size: Spot) -> Self {
        let unit = (size[0] / 20.0).max(size[1] / 14.0).max(1.0);
        Self {
            center: [0.0, 0.0],
            unit: [unit, unit],
            size,
        }
    }

    pub fn range(&self, axis: usize) -> (f64, f64) {
        let half = 0.5 * self.size[axis] / self.unit[axis];
        (self.center[axis] - half, self.center[axis] + half)
    }
    pub fn to_screen(&self, p: Spot) -> Spot {
        [
            0.5 * self.size[0] + (p[0] - self.center[0]) * self.unit[0],
            0.5 * self.size[1] - (p[1] - self.center[1]) * self.unit[1],
        ]
    }
    pub fn to_plane(&self, p: Spot) -> Spot {
        [
            self.center[0] + (p[0] - 0.5 * self.size[0]) / self.unit[0],
            self.center[1] - (p[1] - 0.5 * self.size[1]) / self.unit[1],
        ]
    }

    /// Zoom around a position on the screen, by its own factor along each axis.
    pub fn zoomed(&self, factor: Spot, at: Spot) -> Self {
        let fixed = self.to_plane(at);
        let mut view = *self;
        view.unit = [self.unit[0] * factor[0], self.unit[1] * factor[1]];
        view.settle();
        let moved = view.to_plane(at);
        view.center = [
            self.center[0] + fixed[0] - moved[0],
            self.center[1] + fixed[1] - moved[1],
        ];
        view.settle();
        view
    }
    pub fn moved(&self, by: Spot) -> Self {
        let mut view = *self;
        view.center = [
            self.center[0] - by[0] / self.unit[0],
            self.center[1] + by[1] / self.unit[1],
        ];
        view.settle();
        view
    }
    /// Keep the scale and the middle while the window changes.
    pub fn resized(&self, size: Spot) -> Self {
        Self { size, ..*self }
    }

    fn settle(&mut self) {
        for axis in 0..2 {
            self.center[axis] = self.center[axis].clamp(-LARGEST, LARGEST);
            let far = self.center[axis].abs().max(1e-3);
            let widest = self.size[axis].max(1.0);
            self.unit[axis] =
                self.unit[axis].clamp(widest / LARGEST, (widest / SMALLEST).min(1e13 / far));
        }
    }

    /// The distance between grid lines, and into how many parts to divide it.
    pub fn step(&self, axis: usize, spacing: f64) -> (f64, u32) {
        step(spacing / self.unit[axis])
    }

    /// Between two views, for smooth changes.
    pub fn between(&self, to: &View, amount: f64) -> Self {
        let mix = |a: f64, b: f64| a + (b - a) * amount;
        let mut view = *to;
        for axis in 0..2 {
            // Zooming feels even when the logarithm of the scale moves evenly.
            let unit = mix(self.unit[axis].ln(), to.unit[axis].ln()).exp();
            // Move so that the common point of both views stays put.
            let (a, b) = (1.0 / self.unit[axis], 1.0 / to.unit[axis]);
            let share = if (a - b).abs() < 1e-9 * a {
                amount
            } else {
                (a - 1.0 / unit) / (a - b)
            };
            view.unit[axis] = unit;
            view.center[axis] = self.center[axis] + (to.center[axis] - self.center[axis]) * share;
        }
        view
    }
}

/// The next larger step of 1, 2 or 5 times a power of ten.
pub fn step(least: f64) -> (f64, u32) {
    if !(least > 0.0 && least.is_finite()) {
        return (1.0, 5);
    }
    let power = 10f64.powf(least.log10().floor());
    let ratio = least / power;
    match ratio {
        r if r <= 1.0 + 1e-9 => (power, 5),
        r if r <= 2.0 + 1e-9 => (2.0 * power, 4),
        r if r <= 5.0 + 1e-9 => (5.0 * power, 5),
        _ => (10.0 * power, 5),
    }
}

/// Every multiple of a step within a range.
pub fn ticks(range: (f64, f64), step: f64) -> impl Iterator<Item = f64> {
    let first = (range.0 / step).ceil();
    let count = ((range.1 / step).floor() - first + 1.0).clamp(0.0, 10_000.0) as usize;
    (0..count).map(move |i| (first + i as f64) * step)
}

/// The parts of a path inside a rectangle, with exact cuts at its edges.
pub fn clipped(path: &[Spot], low: Spot, high: Spot, out: &mut Vec<Vec<Spot>>) {
    let mut current: Vec<Spot> = vec![];
    for pair in path.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let (mut enter, mut leave) = (0.0f64, 1.0f64);
        for axis in 0..2 {
            let change = b[axis] - a[axis];
            if change == 0.0 {
                if a[axis] < low[axis] || a[axis] > high[axis] {
                    leave = -1.0;
                }
                continue;
            }
            let (first, second) = (
                (low[axis] - a[axis]) / change,
                (high[axis] - a[axis]) / change,
            );
            enter = enter.max(first.min(second));
            leave = leave.min(first.max(second));
        }
        if enter > leave {
            if current.len() > 1 {
                out.push(std::mem::take(&mut current));
            }
            current.clear();
            continue;
        }
        let at = |t: f64| [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
        if enter > 0.0 || current.is_empty() {
            if current.len() > 1 {
                out.push(std::mem::take(&mut current));
            }
            current = vec![if enter > 0.0 { at(enter) } else { a }];
        }
        current.push(if leave < 1.0 { at(leave) } else { b });
        if leave < 1.0 {
            out.push(std::mem::take(&mut current));
        }
    }
    if current.len() > 1 {
        out.push(current);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn positions_convert_both_ways_and_zoom_keeps_the_pointer_in_place() {
        let view = View::new((-4.0, 6.0), (-1.0, 2.0), [800.0, 600.0]);
        assert_eq!(view.range(0), (-4.0, 6.0));
        assert_eq!(view.to_screen([-4.0, 2.0]), [0.0, 0.0]);
        let at = [130.0, 470.0];
        let zoomed = view.zoomed([1.5, 1.5], at);
        for axis in 0..2 {
            assert!((zoomed.to_plane(at)[axis] - view.to_plane(at)[axis]).abs() < 1e-12);
        }
        let mut view = view;
        for _ in 0..500 {
            view = view.zoomed([2.0, 2.0], [10.0, 10.0]);
        }
        assert!(view.unit.iter().all(|u| u.is_finite()));
        assert!(view.range(0).0 < view.range(0).1);
    }

    #[test]
    fn views_blend_without_losing_the_shared_point() {
        let from = View::standard([800.0, 600.0]);
        let at = [600.0, 200.0];
        let to = from.zoomed([4.0, 4.0], at);
        for i in 0..=10 {
            let view = from.between(&to, f64::from(i) / 10.0);
            for axis in 0..2 {
                assert!((view.to_plane(at)[axis] - from.to_plane(at)[axis]).abs() < 1e-9);
            }
        }
    }

    #[test]
    fn steps_are_round_and_ticks_cover_the_range() {
        assert_eq!(step(0.7), (1.0, 5));
        assert_eq!(step(1.3), (2.0, 4));
        assert_eq!(step(30.0), (50.0, 5));
        assert_eq!(
            ticks((-1.0, 2.5), 1.0).collect::<Vec<_>>(),
            [-1.0, 0.0, 1.0, 2.0]
        );
    }

    #[test]
    fn paths_are_cut_exactly_at_the_edges() {
        let mut out = vec![];
        clipped(
            &[[-1.0, 0.5], [2.0, 0.5], [0.5, 5.0], [0.5, 0.2]],
            [0.0, 0.0],
            [1.0, 1.0],
            &mut out,
        );
        assert_eq!(out.len(), 2);
        assert_eq!(out[0], [[0.0, 0.5], [1.0, 0.5]]);
        assert_eq!(out[1], [[0.5, 1.0], [0.5, 0.2]]);
    }
}
