//! Numbers as people write them.
use std::f64::consts::PI;

/// The value as a fraction with a small denominator, when it is one.
pub fn fraction(value: f64) -> Option<(f64, f64)> {
    if !value.is_finite() || value.abs() > 1e6 {
        return None;
    }
    (1..=64).map(f64::from).find_map(|denominator| {
        let above = value * denominator;
        let whole = above.round();
        let close = (above - whole).abs() <= 1e-10 * above.abs().max(1.0);
        (close && (whole != 0.0 || value == 0.0)).then_some((whole, denominator))
    })
}

/// A number with at most this many significant digits, a real minus sign and no trailing zeros.
pub fn number(value: f64, digits: usize) -> String {
    plain(value, digits).replace('-', "−")
}

/// Like `number`, but with an ordinary hyphen so that formulas can read it.
pub fn plain(value: f64, digits: usize) -> String {
    if value.is_nan() {
        return "undefined".into();
    }
    if value.is_infinite() {
        return if value > 0.0 {
            "∞".into()
        } else {
            "-∞".into()
        };
    }
    if value == 0.0 {
        return "0".into();
    }
    let digits = digits.max(1);
    let scientific = format!("{value:.*e}", digits - 1);
    let (mantissa, exponent) = scientific.split_once('e').unwrap_or((&scientific, "0"));
    let exponent: i32 = exponent.parse().unwrap_or(0);
    let trim = |text: &str| {
        if text.contains('.') {
            text.trim_end_matches('0').trim_end_matches('.').to_owned()
        } else {
            text.to_owned()
        }
    };
    if (-5..15).contains(&exponent) && (exponent < digits as i32 || value == value.trunc()) {
        let decimals = (digits as i32 - 1 - exponent).max(0) as usize;
        let text = trim(&format!("{value:.decimals$}"));
        return if text == "-0" { "0".into() } else { text };
    }
    format!("{}e{exponent}", trim(mantissa))
}

/// The text of a value that a pointer moved: rounded to what one pixel can express.
pub fn rounded(value: f64, resolution: f64) -> f64 {
    if !(resolution > 0.0 && resolution.is_finite()) {
        return value;
    }
    let step = 10f64.powf(resolution.log10().floor());
    // Dividing by a whole number avoids tails like 0.30000000000000004.
    if step < 1.0 {
        let scale = (1.0 / step).round();
        (value * scale).round() / scale
    } else {
        (value / step).round() * step
    }
}

/// A value as a fraction that may contain π or a square root.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Exact {
    pub above: f64,
    pub below: f64,
    pub factor: Factor,
}
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Factor {
    None,
    Pi,
    Root(f64),
}

/// An exact way to write the value, when it has a short one.
pub fn exact(value: f64) -> Option<Exact> {
    if value == 0.0 || !value.is_finite() || value.abs() > 1e4 {
        return None;
    }
    let find = |ratio: f64, factor: Factor, largest: f64| {
        let (above, below) = fraction(ratio)?;
        (below <= largest && above.abs() <= 200.0).then_some(Exact {
            above,
            below,
            factor,
        })
    };
    if let Some(exact) = find(value, Factor::None, 64.0) {
        // Decimals that are already short are the clearer way to write them.
        let short = plain(value, 12).trim_start_matches('-').len() <= 5;
        return (!short).then_some(exact);
    }
    find(value / PI, Factor::Pi, 24.0).or_else(|| {
        [
            2.0, 3.0, 5.0, 6.0, 7.0, 10.0, 11.0, 13.0, 14.0, 15.0, 17.0, 19.0,
        ]
        .into_iter()
        .find_map(|root: f64| find(value / root.sqrt(), Factor::Root(root), 12.0))
    })
}

impl Exact {
    pub fn value(&self) -> f64 {
        let factor = match self.factor {
            Factor::None => 1.0,
            Factor::Pi => PI,
            Factor::Root(root) => root.sqrt(),
        };
        self.above * factor / self.below
    }
}

/// A calculated value without the noise in its last digits.
pub fn cleaned(value: f64) -> f64 {
    let short = || plain(value, 14).parse().unwrap_or(value);
    exact(value).map_or_else(short, |exact| exact.value())
}

impl std::fmt::Display for Exact {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        let sign = if self.above < 0.0 { "−" } else { "" };
        let factor = match self.factor {
            Factor::None => String::new(),
            Factor::Pi => "π".into(),
            Factor::Root(root) => format!("√{root}"),
        };
        match self.above.abs() {
            1.0 if !factor.is_empty() => write!(f, "{sign}{factor}")?,
            above => write!(f, "{sign}{above}{factor}")?,
        }
        if self.below != 1.0 {
            write!(f, "/{}", self.below)
        } else {
            Ok(())
        }
    }
}

/// A value for reading, with its exact form when there is one.
pub fn described(value: f64) -> String {
    let decimals = number(value, 6);
    match exact(value).map(|e| e.to_string()) {
        Some(exact) if exact != decimals => format!("{exact} ≈ {decimals}"),
        Some(exact) => exact,
        None => number(value, 7),
    }
}

/// Coordinates in parentheses.
pub fn position(values: &[f64], digits: usize) -> String {
    let texts: Vec<_> = values.iter().map(|v| number(*v, digits)).collect();
    format!("({})", texts.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_short_and_never_negative_zero() {
        for (value, text) in [
            (0.0, "0"),
            (-0.0, "0"),
            (3.0, "3"),
            (0.1 + 0.2, "0.3"),
            (-2.5, "−2.5"),
            (1234567.0, "1234567"),
            (1.0 / 3.0, "0.333333"),
            (1.5e-9, "1.5e−9"),
            (6.02214e23, "6.02214e23"),
            (100000.4, "100000"),
            (f64::INFINITY, "∞"),
        ] {
            assert_eq!(number(value, 6), text);
        }
    }

    #[test]
    fn exact_values_are_recognized() {
        for (value, text) in [
            (PI / 2.0, Some("π/2")),
            (-2.0 * PI / 3.0, Some("−2π/3")),
            (2f64.sqrt() / 2.0, Some("√2/2")),
            (1.0 / 3.0, Some("1/3")),
            (0.5, None),
            (2.0, None),
            (1.234567, None),
        ] {
            assert_eq!(
                exact(value).map(|e| e.to_string()).as_deref(),
                text,
                "{value}"
            );
        }
    }

    #[test]
    fn calculated_values_lose_their_noise() {
        for (value, clean) in [
            (PI / 2.0 + 3e-14, PI / 2.0),
            (-(2f64.sqrt()) / 2.0 - 1e-15, -(2f64.sqrt()) / 2.0),
            (1.0 / 3.0 - 2e-15, 1.0 / 3.0),
            (0.7 * 0.7, 0.49),
            (1.0 - 1e-16, 1.0),
            (-1e-7, -1e-7),
            (0.0, 0.0),
        ] {
            assert_eq!(cleaned(value), clean, "{value}");
        }
        assert!(cleaned(f64::NAN).is_nan());
        assert_eq!(cleaned(f64::INFINITY), f64::INFINITY);
    }

    #[test]
    fn moved_values_round_to_the_visible_precision() {
        assert_eq!(rounded(1.23456, 0.013), 1.23);
        assert_eq!(rounded(0.30000000000000004, 0.01), 0.3);
        assert_eq!(rounded(1234.0, 13.0), 1230.0);
    }
}
