use std::f64::consts::{PI, TAU};

/// The hub's share of the ring's radius.
pub const HUB: f64 = 0.39;
/// Space around the ring for its shadow and the lines above and below it, in ring units.
pub const MARGIN: f64 = 64.0;

/// The middle angle of a sector. The first is at the top and the rest follow clockwise.
pub fn middle(index: usize, count: usize) -> f64 {
    index as f64 * TAU / count as f64 - PI / 2.0
}

/// The shortest signed turn from one angle to another.
pub fn turn(from: f64, to: f64) -> f64 {
    (to - from + PI).rem_euclid(TAU) - PI
}

/// The sector under a point relative to the ring's center.
pub fn sector_at(x: f64, y: f64, inner: f64, outer: f64, count: usize) -> Option<usize> {
    if count == 0 || !(inner..=outer).contains(&x.hypot(y)) {
        return None;
    }
    let step = TAU / count as f64;
    let angle = (y.atan2(x) + PI / 2.0 + step / 2.0).rem_euclid(TAU);
    Some(((angle / step) as usize).min(count - 1))
}

/// Move one sector towards a direction, or stay when neither neighbor is closer to it.
pub fn toward(selected: Option<usize>, count: usize, direction: f64) -> Option<usize> {
    // Whole microradians, so that ties go to the first candidate instead of to rounding.
    let distance = |i: &usize| (turn(direction, middle(*i, count)).abs() * 1e6).round() as i64;
    match selected {
        _ if count == 0 => None,
        None => (0..count).min_by_key(distance),
        Some(i) => [i, (i + 1) % count, (i + count - 1) % count]
            .into_iter()
            .min_by_key(distance),
    }
}

/// Keep the ring at the pointer unless a screen edge would cut it off.
pub fn center(width: f64, height: f64, radius: f64, pointer: (f64, f64)) -> (f64, f64, f64) {
    let r = radius
        .min(width / 2.0 - 16.0)
        .min(height / (2.0 + 2.0 * MARGIN / 214.0))
        .max(80.0);
    let (across, down) = (r + 12.0, r * (1.0 + MARGIN / 214.0));
    (
        pointer.0.clamp(across, (width - across).max(across)),
        pointer.1.clamp(down, (height - down).max(down)),
        r,
    )
}

#[derive(Clone, Copy, Debug)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}
impl Rect {
    pub fn centered(x: f64, y: f64, width: f64, height: f64) -> Self {
        Self {
            x: x - width / 2.0,
            y: y - height / 2.0,
            width,
            height,
        }
    }
    pub fn moved(self, x: f64, y: f64) -> Self {
        Self {
            x: self.x + x,
            y: self.y + y,
            ..self
        }
    }
}

/// The room inside one sector after its padding.
#[derive(Clone, Copy)]
pub struct Room {
    pub inner: f64,
    pub outer: f64,
    pub angle: f64,
    pub step: f64,
    pub padding: f64,
}
impl Room {
    fn fits(self, rect: Rect) -> bool {
        let nearest = (
            0.0_f64.clamp(rect.x, rect.x + rect.width),
            0.0_f64.clamp(rect.y, rect.y + rect.height),
        );
        if nearest.0.hypot(nearest.1) < self.inner + self.padding {
            return false;
        }
        [rect.x, rect.x + rect.width].into_iter().all(|x| {
            [rect.y, rect.y + rect.height].into_iter().all(|y| {
                let distance = x.hypot(y);
                let edge = self.step / 2.0 - (self.padding / distance).asin();
                distance <= self.outer - self.padding
                    && (self.step > TAU - 0.001 || turn(self.angle, y.atan2(x)).abs() <= edge)
            })
        })
    }

    fn widest(self, x: f64, y: f64, wanted: f64, height: f64) -> f64 {
        if self.fits(Rect::centered(x, y, wanted, height)) {
            return wanted;
        }
        let (mut low, mut high) = (0.0, wanted);
        for _ in 0..12 {
            let width = (low + high) / 2.0;
            if self.fits(Rect::centered(x, y, width, height)) {
                low = width;
            } else {
                high = width;
            }
        }
        low
    }

    /// Stack centered rows of a wanted width and height where they keep the most width.
    /// The first row is an icon and never shrinks.
    pub fn stack(self, rows: &[(f64, f64)]) -> Vec<Rect> {
        let height: f64 = rows.iter().map(|r| r.1).sum();
        let preferred = self.inner + (self.outer - self.inner) * 0.52;
        let mut best: Option<(f64, Vec<Rect>)> = None;
        for i in 0..=40 {
            let radius = self.inner + (self.outer - self.inner) * (0.25 + i as f64 / 80.0);
            let (x, mut y) = (
                self.angle.cos() * radius,
                self.angle.sin() * radius - height / 2.0,
            );
            let mut score = -(radius - preferred).abs() / self.outer;
            let mut stacked = vec![];
            for &(wanted, height) in rows {
                let width = self.widest(x, y + height / 2.0, wanted, height);
                stacked.push(Rect::centered(x, y + height / 2.0, width, height));
                score += 4.0 * width / wanted;
                y += height;
            }
            if stacked[0].width >= rows[0].0 && best.as_ref().is_none_or(|(b, _)| score > *b) {
                best = Some((score, stacked));
            }
        }
        best.map(|(_, stacked)| stacked).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_and_label_fits_its_sector() {
        for outer in [80.0, 214.0, 400.0] {
            let unit = outer / 214.0_f64;
            for count in 1..=8 {
                for index in 0..count {
                    let room = Room {
                        inner: outer * HUB,
                        outer,
                        angle: middle(index, count),
                        step: TAU / count as f64,
                        padding: 9.0 * unit,
                    };
                    let rows = [(28.0, 36.0), (120.0, 34.0), (104.0, 16.0)];
                    let stacked = room.stack(&rows.map(|(w, h)| (w * unit, h * unit)));
                    assert_eq!(stacked.len(), 3, "sector {index} of {count}");
                    assert!(stacked.iter().all(|r| room.fits(*r)));
                    assert!(stacked[1].width > 44.0 * unit, "{index}/{count}");
                }
            }
        }
    }

    #[test]
    fn hit_testing_matches_top_clockwise_sectors() {
        assert_eq!(sector_at(0.0, -100.0, 50.0, 200.0, 4), Some(0));
        assert_eq!(sector_at(100.0, 0.0, 50.0, 200.0, 4), Some(1));
        assert_eq!(sector_at(0.0, 0.0, 50.0, 200.0, 4), None);
        assert_eq!(sector_at(400.0, 0.0, 50.0, 200.0, 4), None);
    }

    #[test]
    fn arrows_walk_towards_their_direction_and_stop_there() {
        let (right, down, left) = (0.0, PI / 2.0, PI);
        assert_eq!(toward(None, 5, down), Some(2));
        assert_eq!(toward(None, 4, left), Some(3));
        // Around five sectors: top, upper right, lower right, lower left, upper left.
        assert_eq!(toward(Some(0), 5, right), Some(1));
        assert_eq!(toward(Some(1), 5, down), Some(2));
        assert_eq!(toward(Some(2), 5, left), Some(3));
        assert_eq!(toward(Some(3), 5, left), Some(4));
        assert_eq!(toward(Some(4), 5, left), Some(4));
        // Two sectors have no left or right, so sideways keys stay put.
        assert_eq!(toward(Some(0), 2, right), Some(0));
        assert_eq!(toward(None, 0, right), None);
    }

    #[test]
    fn ring_stays_inside_scaled_display_edges() {
        let (x, y, r) = center(800.0, 600.0, 235.0, (0.0, 599.0));
        let lines = r * (1.0 + MARGIN / 214.0);
        assert!(x - r >= 0.0 && x + r <= 800.0, "{x} {r}");
        assert!(y - lines >= -0.001 && y + lines <= 600.001, "{y} {r}");
        let (_, y, r) = center(1600.0, 1000.0, 214.0, (800.0, 0.0));
        assert!(
            (y - r - MARGIN).abs() < 0.001,
            "the line above stays visible"
        );
    }
}
