//! The scalar operations that formulas are made of.
use std::f64::consts::{LN_2, LN_10};

#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub enum One {
    Neg,
    Abs,
    Sign,
    Sqrt,
    Cbrt,
    Exp,
    Ln,
    Log2,
    Log10,
    Sin,
    Cos,
    Tan,
    Asin,
    Acos,
    Atan,
    Sinh,
    Cosh,
    Tanh,
    Asinh,
    Acosh,
    Atanh,
    Floor,
    Ceil,
    Round,
    Trunc,
    Gamma,
    LnGamma,
    Digamma,
    Erf,
    Not,
    IsNan,
    IsInfinite,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub enum Two {
    Add,
    Sub,
    Mul,
    Div,
    Pow,
    /// The remainder with the divisor's sign.
    Mod,
    /// The remainder with the dividend's sign.
    Rem,
    Min,
    Max,
    Atan2,
    Hypot,
    Gcd,
    Less,
    LessEqual,
    Equal,
    Unequal,
    And,
    Or,
}

impl Two {
    pub fn is_condition(self) -> bool {
        matches!(
            self,
            Two::Less | Two::LessEqual | Two::Equal | Two::Unequal | Two::And | Two::Or
        )
    }
}

fn truth(value: bool) -> f64 {
    f64::from(u8::from(value))
}

#[inline]
pub fn one(op: One, a: f64) -> f64 {
    match op {
        One::Neg => -a,
        One::Abs => a.abs(),
        One::Sign if a == 0.0 => 0.0,
        One::Sign if a.is_nan() => f64::NAN,
        One::Sign => a.signum(),
        One::Sqrt => a.sqrt(),
        One::Cbrt => a.cbrt(),
        One::Exp => a.exp(),
        One::Ln => a.ln(),
        One::Log2 => a.log2(),
        One::Log10 => a.log10(),
        One::Sin => a.sin(),
        One::Cos => a.cos(),
        One::Tan => a.tan(),
        One::Asin => a.asin(),
        One::Acos => a.acos(),
        One::Atan => a.atan(),
        One::Sinh => a.sinh(),
        One::Cosh => a.cosh(),
        One::Tanh => a.tanh(),
        One::Asinh => a.asinh(),
        One::Acosh => a.acosh(),
        One::Atanh => a.atanh(),
        One::Floor => a.floor(),
        One::Ceil => a.ceil(),
        One::Round => a.round_ties_even(),
        One::Trunc => a.trunc(),
        One::Gamma => gamma(a),
        One::LnGamma => libm::lgamma(a),
        One::Digamma => digamma(a),
        One::Erf => libm::erf(a),
        One::Not => truth(a == 0.0),
        One::IsNan => truth(a.is_nan()),
        One::IsInfinite => truth(a.is_infinite()),
    }
}

#[inline]
pub fn two(op: Two, a: f64, b: f64) -> f64 {
    match op {
        Two::Add => a + b,
        Two::Sub => a - b,
        Two::Mul => a * b,
        Two::Div => a / b,
        Two::Pow => power(a, b),
        Two::Mod => a - b * (a / b).floor(),
        Two::Rem => a % b,
        Two::Min if a.is_nan() || b.is_nan() => f64::NAN,
        Two::Min => a.min(b),
        Two::Max if a.is_nan() || b.is_nan() => f64::NAN,
        Two::Max => a.max(b),
        Two::Atan2 => a.atan2(b),
        Two::Hypot => a.hypot(b),
        Two::Gcd => gcd(a, b),
        Two::Less => truth(a < b),
        Two::LessEqual => truth(a <= b),
        Two::Equal => truth(a == b),
        Two::Unequal => truth(a != b),
        Two::And => truth(a != 0.0 && b != 0.0),
        Two::Or => truth(a != 0.0 || b != 0.0),
    }
}

/// The numerator when the value is a fraction with a small odd denominator above 1.
fn odd_root(value: f64) -> Option<i64> {
    [3.0, 5.0, 7.0, 9.0, 11.0, 13.0, 15.0]
        .into_iter()
        .map(|denominator| value * denominator)
        .find(|n| (n - n.round()).abs() < 1e-12 * n.abs().max(1.0) && n.abs() < 1e6)
        .map(|n| n.round() as i64)
}

/// A real power. Odd roots of negative numbers are real, so x^(1/3) covers the whole axis.
pub fn power(base: f64, exponent: f64) -> f64 {
    if exponent == exponent.trunc() && exponent.abs() <= 64.0 {
        return base.powi(exponent as i32);
    }
    if base < 0.0
        && exponent != exponent.trunc()
        && let Some(numerator) = odd_root(exponent)
    {
        let size = (-base).powf(exponent);
        return if numerator % 2 == 0 { size } else { -size };
    }
    base.powf(exponent)
}

pub fn gamma(a: f64) -> f64 {
    if a <= 0.0 && a == a.trunc() {
        f64::NAN
    } else {
        libm::tgamma(a)
    }
}

fn digamma(a: f64) -> f64 {
    if a <= 0.0 && a == a.trunc() {
        return f64::NAN;
    }
    if a < 0.0 {
        let turn = std::f64::consts::PI;
        return digamma(1.0 - a) - turn / (turn * a).tan();
    }
    let (mut a, mut shift) = (a, 0.0);
    while a < 8.0 {
        shift -= 1.0 / a;
        a += 1.0;
    }
    let s = 1.0 / (a * a);
    shift + a.ln()
        - 0.5 / a
        - s * (1.0 / 12.0 - s * (1.0 / 120.0 - s * (1.0 / 252.0 - s * (1.0 / 240.0 - s / 132.0))))
}

fn gcd(a: f64, b: f64) -> f64 {
    if a != a.trunc() || b != b.trunc() || a.abs() > 9e15 || b.abs() > 9e15 {
        return f64::NAN;
    }
    let (mut a, mut b) = (a.abs(), b.abs());
    while b != 0.0 {
        (a, b) = (b, a % b);
    }
    a
}

/// The derivative of a logarithm needs these exactly as the logarithms use them.
pub const LN2: f64 = LN_2;
pub const LN10: f64 = LN_10;

const NODES: [f64; 8] = [
    0.991_455_371_120_812_6,
    0.949_107_912_342_758_5,
    0.864_864_423_359_769_1,
    0.741_531_185_599_394_4,
    0.586_087_235_467_691_1,
    0.405_845_151_377_397_2,
    0.207_784_955_007_898_47,
    0.0,
];
const KRONROD: [f64; 8] = [
    0.022_935_322_010_529_224,
    0.063_092_092_629_978_55,
    0.104_790_010_322_250_18,
    0.140_653_259_715_525_92,
    0.169_004_726_639_267_9,
    0.190_350_578_064_785_4,
    0.204_432_940_075_298_9,
    0.209_482_141_084_727_82,
];
const GAUSS: [f64; 4] = [
    0.129_484_966_168_869_7,
    0.279_705_391_489_276_64,
    0.381_830_050_505_118_9,
    0.417_959_183_673_469_4,
];

/// An integral, and the integral of the absolute values to compare errors with.
#[derive(Clone, Copy, Debug, Default)]
pub struct Area {
    total: f64,
    size: f64,
}

impl Area {
    pub fn value(self) -> f64 {
        // Both sides of the axis may cancel out, except for rounding errors.
        if self.total.abs() <= 1e-14 * self.size {
            0.0
        } else {
            self.total
        }
    }
    fn mirrored(self) -> Self {
        Self {
            total: -self.total,
            ..self
        }
    }
}

/// Add an integral to a known one with adaptive Gauss–Kronrod steps. `f` replaces 15 positions
/// by their values.
pub fn integrate(f: &mut dyn FnMut(&mut [f64; 15]), from: f64, to: f64, known: Area) -> Area {
    if from == to {
        return known;
    }
    if from > to {
        return integrate(f, to, from, known.mirrored()).mirrored();
    }
    // Squeeze infinite ranges into finite ones. The ends themselves are never evaluated.
    match (from.is_infinite(), to.is_infinite()) {
        (false, false) => finite(f, from, to, known),
        (false, true) => {
            let mut g = |points: &mut [f64; 15]| {
                let at = *points;
                for p in points.iter_mut() {
                    *p = from + *p / (1.0 - *p);
                }
                f(points);
                for (value, p) in points.iter_mut().zip(at) {
                    let left = 1.0 - p;
                    *value = if left == 0.0 {
                        f64::INFINITY
                    } else {
                        *value / (left * left)
                    };
                }
            };
            finite(&mut g, 0.0, 1.0, known)
        }
        (true, false) => {
            let mut mirrored = |points: &mut [f64; 15]| {
                for p in points.iter_mut() {
                    *p = -*p;
                }
                f(points);
            };
            integrate(&mut mirrored, -to, f64::INFINITY, known)
        }
        (true, true) => {
            let left = integrate(f, from, 0.0, known);
            integrate(f, 0.0, to, left)
        }
    }
}

/// One stretch of an integral, estimated with 15 positions.
struct Stretch {
    from: f64,
    to: f64,
    total: f64,
    /// The integral of the absolute values, to compare errors with.
    size: f64,
    doubt: f64,
}

impl Stretch {
    fn new(f: &mut dyn FnMut(&mut [f64; 15]), from: f64, to: f64) -> Self {
        let (middle, half) = (0.5 * (from + to), 0.5 * (to - from));
        let mut points = [middle; 15];
        for (i, node) in NODES.iter().enumerate().take(7) {
            points[2 * i] = middle - half * node;
            points[2 * i + 1] = middle + half * node;
        }
        f(&mut points);
        // The middle may be a gap such as 0 in sin(x)/x. Halves of this stretch only touch it.
        let gap = !points[14].is_finite();
        if gap {
            points[14] = 0.5 * (points[12] + points[13]);
        }
        let mut kronrod = points[14] * KRONROD[7];
        let mut gauss = points[14] * GAUSS[3];
        let mut size = kronrod.abs();
        for i in 0..7 {
            let (left, right) = (points[2 * i], points[2 * i + 1]);
            kronrod += KRONROD[i] * (left + right);
            size += KRONROD[i] * (left.abs() + right.abs());
            if i % 2 == 1 {
                gauss += GAUSS[i / 2] * (left + right);
            }
        }
        Self {
            from,
            to,
            total: kronrod * half,
            size: size * half,
            doubt: if gap {
                f64::INFINITY
            } else {
                ((kronrod - gauss) * half).abs()
            },
        }
    }
}

fn finite(f: &mut dyn FnMut(&mut [f64; 15]), from: f64, to: f64, known: Area) -> Area {
    let mut parts = vec![Stretch::new(f, from, to)];
    let sums = |parts: &[Stretch]| {
        let start = (known.total, known.size, 0.0);
        parts.iter().fold(start, |(total, size, doubt), p| {
            (total + p.total, size + p.size, doubt + p.doubt)
        })
    };
    for _ in 0..400 {
        let (total, size, doubt) = sums(&parts);
        if doubt <= 1e-11 * size || !total.is_finite() {
            break;
        }
        let worst = (0..parts.len())
            .max_by(|a, b| parts[*a].doubt.total_cmp(&parts[*b].doubt))
            .unwrap_or(0);
        let (from, to) = (parts[worst].from, parts[worst].to);
        // No closer look at a pole is possible once there are too few numbers in between.
        if to - from <= 64.0 * f64::EPSILON * from.abs().max(to.abs()) {
            break;
        }
        let middle = 0.5 * (from + to);
        let halves = [(from, middle), (middle, to)].map(|(a, b)| Stretch::new(f, a, b));
        if halves.iter().any(|h| h.total.is_infinite()) {
            break;
        }
        parts.swap_remove(worst);
        parts.extend(halves);
    }
    let (total, size, doubt) = sums(&parts);
    if size.is_finite() && doubt <= 1e-4 * size {
        Area { total, size }
    } else {
        // The integral diverges, so its last estimate means nothing.
        Area {
            total: f64::NAN,
            size: f64::NAN,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::PI;

    fn quad(f: impl Fn(f64) -> f64, a: f64, b: f64) -> f64 {
        let mut f = |p: &mut [f64; 15]| p.iter_mut().for_each(|v| *v = f(*v));
        integrate(&mut f, a, b, Area::default()).value()
    }

    #[test]
    fn odd_roots_of_negative_numbers_are_real() {
        assert!((power(-8.0, 1.0 / 3.0) + 2.0).abs() < 1e-12);
        assert!((power(-8.0, 2.0 / 3.0) - 4.0).abs() < 1e-12);
        assert!(power(-4.0, 0.5).is_nan());
        assert_eq!(power(-2.0, 3.0), -8.0);
        assert_eq!(power(2.0, -2.0), 0.25);
    }

    #[test]
    fn integrals_cover_finite_infinite_and_reversed_ranges() {
        assert!((quad(f64::sin, 0.0, PI) - 2.0).abs() < 1e-12);
        assert!((quad(|x| x * x, 3.0, 0.0) + 9.0).abs() < 1e-12);
        assert!(
            (quad(|x| (-x * x).exp(), f64::NEG_INFINITY, f64::INFINITY) - PI.sqrt()).abs() < 1e-9
        );
        assert!((quad(|x| 1.0 / (x * x), 1.0, f64::INFINITY) - 1.0).abs() < 1e-9);
        assert!((quad(f64::sqrt, 0.0, 1.0) - 2.0 / 3.0).abs() < 1e-8);
        assert!(quad(|x| 1.0 / x, 0.0, 1.0).is_nan());
        assert_eq!(quad(|x| x * x * x - 3.0 * x + 1.0, 0.0, 2.0), 0.0);
        assert_eq!(quad(f64::sin, 0.0, 2.0 * PI), 0.0);
        assert!((quad(|x| 1e-20 * x, 0.0, 1.0) - 5e-21).abs() < 1e-30);
    }

    #[test]
    fn integrals_pass_gaps_and_poles_that_leave_a_finite_area() {
        for (value, expected) in [
            (quad(|x| x.sin() / x, -1.0, 1.0), 1.892_166_140_734_366),
            (quad(|x| 1.0 / x.abs().sqrt(), -1.0, 1.0), 4.0),
            (quad(|x| x.powf(-0.9), 0.0, 1.0), 10.0),
            (quad(|x| 1.0 / (1.0 - x).sqrt(), 0.0, 1.0), 2.0),
            (
                quad(|x| (x - 1.0).powi(2).cbrt().recip(), 0.0, 3.0),
                3.0 + 3.0 * 2f64.cbrt(),
            ),
            (quad(f64::ln, 0.0, 1.0), -1.0),
        ] {
            assert!(
                (value - expected).abs() < 1e-5 * expected.abs(),
                "{value} is not {expected}"
            );
        }
    }

    #[test]
    fn divergent_integrals_have_no_value() {
        let infinity = f64::INFINITY;
        assert!(quad(|x| 1.0 / x, -1.0, 1.0).is_nan());
        assert!(quad(|x| 1.0 / (x * x), -1.0, 1.0).is_nan());
        assert!(quad(|x| 1.0 / x, 1.0, infinity).is_nan());
        assert!(quad(f64::tan, 0.0, PI).is_nan());
        assert!(quad(|_| 1.0, 0.0, infinity).is_nan());
        assert!(quad(|x| 1000.0 + 1.0 / (x - 5.0), 0.0, 9.0).is_nan());
        for i in 1..200 {
            let pole = f64::from(i) / 200.3;
            let value = quad(|x| 1.0 / (x - pole), 0.0, 1.0);
            assert!(value.is_nan(), "{value} with a pole at {pole}");
        }
    }

    #[test]
    fn special_functions_match_known_values() {
        assert!((digamma(1.0) + std::f64::consts::EULER_GAMMA).abs() < 1e-12);
        assert!((one(One::Gamma, 5.0) - 24.0).abs() < 1e-10);
        assert!(one(One::Gamma, -1.0).is_nan());
        assert_eq!(two(Two::Gcd, 12.0, 18.0), 6.0);
        assert_eq!(two(Two::Mod, -5.0, 3.0), 1.0);
        assert_eq!(two(Two::Rem, -5.0, 3.0), -2.0);
    }
}
