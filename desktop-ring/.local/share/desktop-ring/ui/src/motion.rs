//! Movement: curves, and values that glide to their targets.

pub fn ease(t: f64) -> f64 {
    1.0 - (1.0 - t).powi(3)
}
pub fn lerp(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}

#[derive(Clone, Copy, Default)]
pub struct Eased {
    pub value: f64,
    pub target: f64,
}
impl Eased {
    pub fn at(value: f64) -> Self {
        Self {
            value,
            target: value,
        }
    }
    /// Go a share of the remaining way. Returns false once it has arrived.
    pub fn step(&mut self, fraction: f64) -> bool {
        let distance = self.target - self.value;
        if distance.abs() < 0.002 {
            self.value = self.target;
            return false;
        }
        self.value += distance * fraction;
        true
    }
}
