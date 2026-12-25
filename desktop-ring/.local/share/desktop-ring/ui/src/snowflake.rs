//! The NixOS logo in the center of the ring: six lambdas that point at the sectors.
//! The logo is by Tim Cuthbertson and licensed under CC BY 4.0
//! (<https://github.com/NixOS/nixos-artwork>). Here it takes the desktop's colors.
use super::{
    geometry::turn,
    motion::{Eased, ease, lerp},
    paint::{Rgb, rgb},
};
use gtk::cairo;
use std::f64::consts::TAU;

/// One lambda, relative to the logo's center. The others are turned by a sixth each.
const LAMBDA: [(f64, f64); 9] = [
    (-97.56, 5.4),
    (24.63, 217.07),
    (-31.52, 217.6),
    (-64.15, 160.73),
    (-97.0, 217.3),
    (-124.91, 217.29),
    (-139.2, 192.6),
    (-92.39, 112.11),
    (-125.62, 54.28),
];
/// From the center to the outermost corner.
const REACH: f64 = 250.7;
const SIXTH: f64 = TAU / 6.0;
/// The direction of the first lambda.
const FIRST: f64 = 116.0 * TAU / 360.0;

/// The smallest rotation that points a lambda in a direction, and which one that is.
fn aim(direction: f64) -> (f64, usize) {
    let sixths = turn(FIRST, direction) / SIXTH;
    let nearest = sixths.round();
    ((sixths - nearest) * SIXTH, nearest.rem_euclid(6.0) as usize)
}

/// Trace one lambda, `size` being the logo's radius.
fn trace(cr: &cairo::Context, size: f64) {
    let scale = size / REACH;
    cr.new_path();
    for (x, y) in LAMBDA {
        cr.line_to(x * scale, y * scale);
    }
    cr.close_path();
}

/// A small, plain logo. The two colors alternate.
pub fn draw(
    cr: &cairo::Context,
    (x, y): (f64, f64),
    size: f64,
    turned: f64,
    tones: [Rgb; 2],
    alpha: f64,
) {
    let _ = cr.save();
    cr.translate(x, y);
    cr.rotate(turned);
    for i in 0..6 {
        trace(cr, size);
        rgb(cr, tones[i % 2], alpha);
        let _ = cr.fill();
        cr.rotate(SIXTH);
    }
    let _ = cr.restore();
}

#[derive(Default)]
pub struct Snowflake {
    pub shown: Eased,
    rotation: Eased,
    lit: [Eased; 6],
    /// How far the lambdas have come together since the ring opened.
    assembled: f64,
    /// Turns while the system is being rebuilt, from 0 to 1.
    pub spin: f64,
    pub spinning: bool,
}
impl Snowflake {
    /// Point a lambda somewhere and light it up, or return to the logo's own orientation.
    pub fn point(&mut self, direction: Option<f64>) {
        // A turning logo cannot point anywhere.
        let aimed = direction.filter(|_| !self.spinning).map(aim);
        self.rotation.target = aimed.map_or(0.0, |(rotation, _)| rotation);
        for (i, lit) in self.lit.iter_mut().enumerate() {
            lit.target = f64::from(aimed.is_some_and(|(_, lambda)| lambda == i));
        }
    }
    pub fn values(&mut self) -> impl Iterator<Item = &mut Eased> {
        let others = [&mut self.shown, &mut self.rotation];
        self.lit.iter_mut().chain(others)
    }
    /// Move on by milliseconds. `duration` is how long the lambdas take to come together.
    pub fn advance(&mut self, elapsed: f64, duration: f64) -> bool {
        let assembling = self.assembled < 1.0;
        self.assembled = if duration > 0.0 {
            (self.assembled + elapsed / duration).min(1.0)
        } else {
            1.0
        };
        if self.spinning {
            self.spin = (self.spin + elapsed / 6000.0).fract();
        }
        assembling || self.spinning
    }
    /// How much of what stands next to the logo may show, now that no lambda passes there.
    pub fn settled(&self) -> f64 {
        ((self.assembled - 0.5) / 0.5).clamp(0.0, 1.0)
    }

    pub fn paint(&self, cr: &cairo::Context, size: f64, tones: [Rgb; 2], shown: f64) {
        if shown <= 0.0 {
            return;
        }
        let size = size * lerp(0.8, 1.0, shown);
        let brightest = self.lit.iter().map(|lit| lit.value).fold(0.0, f64::max);
        let _ = cr.save();
        cr.rotate(self.rotation.value + self.spin * TAU);
        for (i, lit) in self.lit.iter().enumerate() {
            // Almost together, like the blades of a closing shutter.
            let start = i as f64 * 0.04;
            let closed = ease(((self.assembled - start) / 0.8).clamp(0.0, 1.0));
            let open = 1.0 - closed;
            let _ = cr.save();
            cr.rotate(i as f64 * SIXTH - 1.1 * open);
            let away = 0.25 * size * open + 0.05 * size * lit.value;
            cr.translate(away * FIRST.cos(), away * FIRST.sin());
            trace(cr, size);
            let dimmed = lerp(1.0, 0.34, brightest * (1.0 - lit.value));
            rgb(cr, tones[i % 2], shown * closed * dimmed);
            let _ = cr.fill();
            let _ = cr.restore();
        }
        let _ = cr.restore();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::middle;

    #[test]
    fn six_sectors_light_six_different_lambdas_at_one_rotation() {
        let aimed: Vec<_> = (0..6).map(|i| aim(middle(i, 6))).collect();
        let mut lambdas: Vec<_> = aimed.iter().map(|(_, lambda)| *lambda).collect();
        lambdas.sort_unstable();
        assert_eq!(lambdas, [0, 1, 2, 3, 4, 5]);
        for (rotation, _) in &aimed {
            assert!((rotation - aimed[0].0).abs() < 1e-9, "{aimed:?}");
        }
    }

    #[test]
    fn the_logo_comes_together_and_then_rests() {
        let mut logo = Snowflake::default();
        assert!(logo.advance(100.0, 300.0));
        assert_eq!(logo.settled(), 0.0);
        while logo.advance(16.0, 300.0) {}
        assert_eq!((logo.assembled, logo.settled()), (1.0, 1.0));
        let mut still = Snowflake::default();
        still.advance(0.0, 0.0);
        assert_eq!(still.settled(), 1.0);
    }

    #[test]
    fn any_direction_is_reached_with_at_most_half_a_step() {
        for degrees in -180..180 {
            let direction = f64::from(degrees).to_radians();
            let (rotation, lambda) = aim(direction);
            assert!(rotation.abs() <= SIXTH / 2.0 + 1e-9);
            let points = FIRST + lambda as f64 * SIXTH + rotation;
            assert!(turn(points, direction).abs() < 1e-9, "{degrees}");
        }
    }
}
