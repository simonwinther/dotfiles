//! Movement: curves, and values that glide to their targets.
/// How long most changes take, in seconds.
pub const GLIDE: f64 = 0.14;

pub fn ease(t: f64) -> f64 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Eased {
    pub value: f64,
    pub target: f64,
}
impl Eased {
    /// Go on for some seconds. Returns false once it has arrived.
    pub fn step(&mut self, elapsed: f64) -> bool {
        let distance = self.target - self.value;
        if distance.abs() < 0.002 {
            self.value = self.target;
            return false;
        }
        self.value += distance * (1.0 - (-3.5 * elapsed / GLIDE).exp());
        true
    }
}
