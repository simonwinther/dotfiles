//! Answers to "29.18 euro to dkk" and "5 ft 3 in to cm", in the launcher and the calculator.
use crate::{
    backend::Backend,
    protocol::Item,
    providers,
    rates::{self, Rates},
};
use anyhow::Result;
use std::fmt;

/// What people type for currencies, besides their three-letter codes.
const CURRENCIES: &[(&str, &[&str])] = &[
    ("CHF", &["franc", "francs"]),
    ("CNY", &["yuan", "rmb"]),
    ("DKK", &["kr", "kr.", "krone", "kroner"]),
    ("EUR", &["€", "euro", "euros"]),
    ("GBP", &["£", "pound", "pounds"]),
    ("INR", &["₹", "rupee", "rupees"]),
    ("JPY", &["¥", "yen"]),
    ("KRW", &["₩", "won"]),
    ("PLN", &["zł", "zloty"]),
    ("SEK", &["krona", "kronor"]),
    ("TRY", &["₺", "lira"]),
    ("USD", &["$", "dollar", "dollars"]),
];

fn currency(name: &str) -> Option<String> {
    let name = name.to_lowercase();
    CURRENCIES
        .iter()
        .find(|(_, names)| names.contains(&name.as_str()))
        .map(|(code, _)| (*code).to_owned())
        .or_else(|| {
            let code = name.len() == 3 && name.bytes().all(|byte| byte.is_ascii_lowercase());
            code.then(|| name.to_uppercase())
        })
}

/// Replaces names that the calculator does not know or takes for something else.
fn units(names: &str) -> String {
    let names: Vec<_> = names
        .split_whitespace()
        .map(|name| match name {
            "in" => "inches",
            "kb" => "kB",
            "mb" => "MB",
            "gb" => "GB",
            "tb" => "TB",
            _ => name,
        })
        .collect();
    names
        .join(" ")
        .replace("fl oz", "floz")
        .replace('²', "^2")
        .replace('³', "^3")
}

/// Reads 1,234.5 as well as 1.234,5 and 1 234.5. A single comma before three digits groups
/// thousands, as in the calculator, and any other single comma is a decimal comma.
fn amount(figure: &str) -> Option<String> {
    let decimal = figure.rfind(['.', ',']).filter(|&at| {
        let (whole, rest) = (&figure[..at], &figure[at + 1..]);
        let groups = figure[at..].starts_with(',')
            && rest.len() == 3
            && whole.len() <= 3
            && !whole.starts_with('0');
        !groups && figure.matches(&figure[at..=at]).count() == 1
    });
    let (whole, rest) = match decimal {
        Some(at) => (&figure[..at], &figure[at..]),
        None => (figure, ""),
    };
    let mut groups = whole.split(['.', ',', ' ']);
    let first = groups.next()?;
    let grouped = groups.clone().next().is_some();
    let valid = (!grouped || first.len() <= 3) && groups.all(|group| group.len() == 3);
    valid.then(|| whole.replace(['.', ',', ' '], "") + &rest.replace(',', "."))
}

#[derive(Debug, PartialEq)]
struct Question {
    /// A currency in front of the amount.
    before: String,
    amount: String,
    /// The unit, with the space before it. More may follow, as in 6 ft 2 in.
    after: String,
    to: String,
}

impl Question {
    fn parse(text: &str) -> Option<Self> {
        let words: Vec<_> = text.split_whitespace().collect();
        // The last one separates, because "in" is also a unit.
        let at = 1 + words
            .get(1..words.len().checked_sub(1)?)?
            .iter()
            .rposition(|word| ["to", "in"].contains(&word.to_lowercase().as_str()))?;
        let (from, to) = (words[..at].join(" "), words[at + 1..].join(" "));
        let digit = |c: char| c.is_ascii_digit();
        if to.starts_with(digit) {
            return None;
        }
        let (before, from) = from.split_at(from.find(digit)?);
        let end = from
            .char_indices()
            .find(|&(at, c)| {
                let separates = matches!(c, '.' | ',' | ' ') && from[at + 1..].starts_with(digit);
                !digit(c) && !separates
            })
            .map_or(from.len(), |(at, _)| at);
        let (figure, after) = from.split_at(end);
        let (before, sign) = match before.strip_suffix('-') {
            Some(before) => (before, "-"),
            None => (before, ""),
        };
        let space = if after.starts_with(' ') { " " } else { "" };
        let (mut after, mut to) = (units(after), units(&to));
        // On its own, a small c is the speed of light.
        let degrees =
            |unit: &str| matches!(unit.to_lowercase().trim_start_matches('°'), "c" | "f" | "k");
        if degrees(&after) && degrees(&to) {
            (after, to) = (after.to_uppercase(), to.to_uppercase());
        }
        Some(Self {
            before: before.trim().into(),
            amount: sign.to_owned() + &amount(figure)?,
            after: space.to_owned() + &after,
            to,
        })
    }

    fn measure(
        &self,
        calculate: impl Fn(&str) -> std::io::Result<Option<String>>,
    ) -> Result<Option<Answer>> {
        let measurable = |c: char| c.is_alphabetic() || matches!(c, '°' | '\'' | '"');
        if !self.before.is_empty() || !self.after.contains(measurable) {
            return Ok(None);
        }
        // Significant figures, because small results would otherwise become zero.
        let quantity = |expression: String| -> Result<Option<Quantity>> {
            let result = calculate(&format!("{expression} to 12 sf"))?;
            Ok(result.as_deref().and_then(Quantity::read))
        };
        // The calculator also takes formats here, as in "16 bytes to hex".
        if quantity(format!("1 {}", self.to))?.is_none() {
            return Ok(None);
        }
        let equation = |amount: &str| -> Result<Option<(Quantity, Quantity)>> {
            let from = format!("{amount}{}", self.after);
            let Some(to) = quantity(format!("{from} to {}", self.to))? else {
                return Ok(None);
            };
            Ok(quantity(from)?.zip(Some(to)))
        };
        let Some((from, to)) = equation(&self.amount)? else {
            return Ok(None);
        };
        // Degrees and 6 ft 2 in are not multiples of one unit.
        let multiple = |one: &Quantity| {
            let expected = one.value * self.amount.parse::<f64>().unwrap_or(0.0);
            (expected - to.value).abs() <= 1e-6 * to.value.abs()
        };
        let note = match equation("1")? {
            Some((one, each)) if self.amount != "1" && multiple(&each) => {
                format!("{one} = {each}")
            }
            _ => String::new(),
        };
        Ok(Some(Answer { from, to, note }))
    }

    fn exchange(&self, rates: impl Fn() -> Result<Rates>) -> Result<Option<Answer>> {
        let name = match (self.before.as_str(), self.after.trim()) {
            ("", name) | (name, "") => name,
            _ => return Ok(None),
        };
        let (Some(from), Some(to)) = (currency(name), currency(&self.to)) else {
            return Ok(None);
        };
        let rates = rates()?;
        let (Some(rate), Ok(amount)) = (rates.between(&from, &to), self.amount.parse::<f64>())
        else {
            return Ok(None);
        };
        let value = amount * rate;
        let number = if value.abs() < 0.1 {
            rounded(value)
        } else {
            format!("{value:.2}")
        };
        let note = format!("1 {from} = {} {to} · {}", rounded(rate), rates.source());
        Ok(Some(Answer {
            from: Quantity::new(amount, self.amount.clone(), &from),
            to: Quantity::new(value, number, &to),
            note,
        }))
    }
}

/// Six digits, but never fewer than a number has before its decimal point.
fn rounded(value: f64) -> String {
    let magnitude = value.abs().log10().floor();
    let trimmed = |number: String| match number.contains('.') {
        true => number
            .trim_end_matches('0')
            .trim_end_matches('.')
            .to_owned(),
        false => number,
    };
    if value == 0.0 {
        "0".into()
    } else if (-6.0..15.0).contains(&magnitude) {
        trimmed(format!("{value:.*}", (5.0 - magnitude).max(2.0) as usize))
    } else {
        let number = format!("{value:.5e}");
        let (digits, exponent) = number.split_once('e').unwrap_or((&number, "0"));
        format!("{}e{exponent}", trimmed(digits.into()))
    }
}

#[derive(Debug)]
struct Quantity {
    value: f64,
    number: String,
    unit: String,
}

impl Quantity {
    fn new(value: f64, number: String, unit: &str) -> Self {
        let unit = match unit {
            "'" => "ft".into(),
            "\"" => "in".into(),
            _ => unit
                .replace(" / ", "/")
                .replace("^2", "²")
                .replace("^3", "³"),
        };
        Self {
            value,
            number,
            unit,
        }
    }

    /// Reads a result of the calculator.
    fn read(result: &str) -> Option<Self> {
        let result = result.trim_start_matches("approx. ");
        let end = result.find(|c: char| !(c.is_ascii_digit() || matches!(c, '-' | '.')))?;
        let (number, unit) = (&result[..end], result[end..].trim());
        let value: f64 = number.parse().ok()?;
        (!unit.is_empty()).then(|| Self::new(value, rounded(value), unit))
    }

    fn plain(&self) -> String {
        format!("{} {}", self.number, self.unit)
    }
}

impl fmt::Display for Quantity {
    /// Spaces group thousands, because a comma or a point may also be read as a decimal one.
    fn fmt(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        let end = self.number.find(['.', 'e']).unwrap_or(self.number.len());
        let (whole, rest) = self.number.split_at(end);
        let digits = whole.trim_start_matches('-').len();
        for (index, digit) in whole.chars().enumerate() {
            let left = whole.len() - index;
            if digits > 4 && left < digits && left % 3 == 0 {
                formatter.write_str(" ")?;
            }
            write!(formatter, "{digit}")?;
        }
        write!(formatter, "{rest} {}", self.unit)
    }
}

#[derive(Debug)]
struct Answer {
    from: Quantity,
    to: Quantity,
    note: String,
}

pub fn query(
    backend: &Backend,
    text: &str,
    cancelled: &(impl Fn() -> bool + Sync),
) -> Result<Vec<Item>> {
    let Some(question) = Question::parse(text) else {
        return Ok(vec![]);
    };
    // Weights come before money, so that pounds become kilograms and kroner alike.
    let answer = match question.measure(|expression| providers::evaluate(expression, cancelled))? {
        None => question.exchange(|| rates::current(backend))?,
        answer => answer,
    };
    Ok(answer
        .map(|answer| Item {
            identifier: answer.to.plain(),
            text: format!("{} = {}", answer.from, answer.to),
            subtext: answer.note,
            provider: "convert".into(),
            score: 10000,
            actions: ["copy", "copynumber", "save"].map(Into::into).into(),
            ..Default::default()
        })
        .into_iter()
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(text: &str) -> Option<(String, String)> {
        let question = Question::parse(text)?;
        let measured = question.measure(|expression| providers::evaluate(expression, &|| false));
        let answer = match measured.unwrap() {
            None => question.exchange(|| Ok(rates::tests::rates())).unwrap()?,
            answer => answer?,
        };
        Some((format!("{} = {}", answer.from, answer.to), answer.note))
    }
    fn equation(text: &str) -> String {
        answer(text)
            .map(|(equation, _)| equation)
            .unwrap_or_default()
    }

    #[test]
    fn units_convert_as_people_type_them() {
        for (text, expected) in [
            ("5 m to cm", "5 m = 500 cm"),
            ("5m in cm", "5 m = 500 cm"),
            ("5 meters TO cm", "5 meters = 500 cm"),
            ("5 in to cm", "5 inches = 12.7 cm"),
            ("5 cm to in", "5 cm = 1.9685 inches"),
            ("5 in in cm", "5 inches = 12.7 cm"),
            ("6 ft 2 in to cm", "6.16667 ft = 187.96 cm"),
            ("6'2\" to cm", "6.16667 ft = 187.96 cm"),
            ("180 cm to feet", "180 cm = 5.90551 feet"),
            ("10 pounds to kg", "10 pounds = 4.53592 kg"),
            ("30 c to f", "30 °C = 86 °F"),
            ("-40 °F to C", "-40 °F = -40 °C"),
            ("100 km/h to m/s", "100 km/h = 27.7778 m/s"),
            ("10 m² to ft2", "10 m² = 107.639 ft²"),
            ("10 gb to mb", "10 GB = 10 000 MB"),
            ("8 fl oz to ml", "8 floz = 236.588 ml"),
            ("2e3 m to km", "2000 m = 2 km"),
            ("5 m to ly", "5 m = 5.285e-16 ly"),
        ] {
            assert_eq!(equation(text), expected, "{text}");
        }
    }

    #[test]
    fn money_accepts_codes_names_and_symbols_on_either_side() {
        for text in [
            "29.18 euro to dkk",
            "29,18 EUR to kr",
            "€29.18 in kroner",
            "29.18€ to DKK",
            "eur 29.18 to kr.",
        ] {
            assert_eq!(equation(text), "29.18 EUR = 218.85 DKK", "{text}");
        }
        assert_eq!(equation("10 pounds to dkk"), "10 GBP = 93.75 DKK");
        assert_eq!(
            equation("250000 usd to dkk"),
            "250 000 USD = 1 500 000.00 DKK"
        );
        assert_eq!(equation("1 yen to dkk"), "1 JPY = 0.05 DKK");
        assert_eq!(
            answer("20 usd to dkk").unwrap().1,
            "1 USD = 6 DKK · ECB 3 Feb 2020"
        );
    }

    #[test]
    fn notes_explain_only_plain_multiples() {
        for (text, note) in [
            ("5 m to cm", "1 m = 100 cm"),
            ("5 meters to cm", "1 meter = 100 cm"),
            ("1 m to cm", ""),
            ("30 C to F", ""),
            ("6 ft 2 in to cm", ""),
        ] {
            assert_eq!(answer(text).unwrap().1, note, "{text}");
        }
    }

    #[test]
    fn figures_may_use_a_decimal_comma_or_group_their_thousands() {
        for (figure, expected) in [
            ("29,18", Some("29.18")),
            ("0,125", Some("0.125")),
            ("1,500", Some("1500")),
            ("1.500", Some("1.500")),
            ("1234,567", Some("1234.567")),
            ("1,234.50", Some("1234.50")),
            ("1.234,50", Some("1234.50")),
            ("1.234.567", Some("1234567")),
            ("250 000", Some("250000")),
            ("12 500,75", Some("12500.75")),
            ("5 3", None),
            ("1,234,50", None),
            ("1234 567", None),
        ] {
            assert_eq!(amount(figure).as_deref(), expected, "{figure}");
        }
    }

    #[test]
    fn everything_else_stays_a_search() {
        for text in [
            "",
            "to",
            "5 m",
            "5 m to",
            "to cm",
            "7 days to die",
            "2 to 3",
            "3 in 1",
            "10 to hex",
            "0x1f to decimal",
            "16 bytes to hex",
            "5 m to fraction",
            "5 m to kg",
            "5 dkk to kg",
            "5 abc to xyz",
            "€5 m to cm",
            "æ5 to ø",
        ] {
            assert_eq!(answer(text), None, "{text}");
        }
    }

    #[test]
    fn numbers_keep_six_digits_without_losing_whole_ones() {
        for (value, expected) in [
            (0.0, "0"),
            (500.0, "500"),
            (-17.77777, "-17.7778"),
            (1_234_567.891, "1234567.89"),
            (0.000123456789, "0.000123457"),
            (5.285e-16, "5.285e-16"),
            (4.7303652e16, "4.73037e16"),
        ] {
            assert_eq!(rounded(value), expected);
        }
        let grouped = |number: &str| Quantity::new(0.0, number.into(), "m").to_string();
        assert_eq!(grouped("9999"), "9999 m");
        assert_eq!(grouped("-10000.5"), "-10 000.5 m");
        assert_eq!(grouped("123456"), "123 456 m");
    }
}
