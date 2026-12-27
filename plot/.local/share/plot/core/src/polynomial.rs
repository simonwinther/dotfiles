//! Factors of polynomials with whole coefficients.

/// Coefficients from the highest power down to the constant.
type Polynomial = Vec<i128>;

/// How many candidates are tried before a polynomial counts as prime.
const PATIENCE: usize = 200_000;

/// The factors that polynomials with at most two roots can offer, and how often each appears.
/// Whatever is left over comes last.
pub fn factors(polynomial: Polynomial) -> Vec<(Polynomial, u32)> {
    let mut found: Vec<(Polynomial, u32)> = vec![];
    let mut rest = polynomial;
    for degree in [1, 2] {
        // A remaining polynomial of a lower degree is prime.
        while rest.len() > if degree == 1 { 2 } else { 4 } {
            let Some((factor, quotient)) = candidates(&rest, degree)
                .take(PATIENCE)
                .find_map(|c| divided(&rest, &c).map(|q| (c, q)))
            else {
                break;
            };
            match found.iter_mut().find(|(known, _)| *known == factor) {
                Some((_, count)) => *count += 1,
                None => found.push((factor, 1)),
            }
            rest = quotient;
        }
    }
    match found.iter_mut().find(|(known, _)| *known == rest) {
        Some((_, count)) => *count += 1,
        None => found.push((rest, 1)),
    }
    // As written by hand: x alone, then what is added to it from low to high.
    found.sort_by_key(|(factor, _)| (factor.len(), factor.last() != Some(&0), factor.clone()));
    found
}

fn divisors(value: i128) -> Vec<i128> {
    let value = value.abs().max(1);
    let small = (1..)
        .take_while(|d| d * d <= value && *d < 1_000_000)
        .filter(|d| value % d == 0);
    let mut all: Vec<i128> = small.flat_map(|d| [d, value / d]).collect();
    all.sort_unstable();
    all.dedup();
    all
}

/// Polynomials of degree 1 or 2 whose first and last coefficients fit.
fn candidates(polynomial: &[i128], degree: usize) -> impl Iterator<Item = Polynomial> {
    let (first, last) = (polynomial[0], polynomial[polynomial.len() - 1]);
    // No root is farther from zero than this.
    let farthest = polynomial
        .iter()
        .enumerate()
        .skip(1)
        .fold(0.0f64, |most, (k, c)| {
            most.max(2.0 * (*c as f64 / first as f64).abs().powf(1.0 / k as f64))
        });
    let ends = if last == 0 {
        vec![0]
    } else {
        divisors(last).into_iter().flat_map(|d| [-d, d]).collect()
    };
    let starts = divisors(first);
    starts.into_iter().flat_map(move |a| {
        let widest = if degree == 1 {
            0
        } else {
            (2.0 * a as f64 * farthest).min(1e6) as i128
        };
        ends.clone().into_iter().flat_map(move |c| {
            (-widest..=widest).map(move |b| {
                if degree == 1 {
                    vec![a, c]
                } else {
                    vec![a, b, c]
                }
            })
        })
    })
}

/// The quotient, if nothing remains and it has whole coefficients.
fn divided(polynomial: &[i128], by: &[i128]) -> Option<Polynomial> {
    let mut rest = polynomial.to_vec();
    let steps = rest.len().checked_sub(by.len())? + 1;
    for at in 0..steps {
        if rest[at] % by[0] != 0 {
            return None;
        }
        let share = rest[at] / by[0];
        for (k, c) in by.iter().enumerate().skip(1) {
            rest[at + k] = rest[at + k].checked_sub(share.checked_mul(*c)?)?;
        }
        rest[at] = share;
    }
    rest[steps..]
        .iter()
        .all(|c| *c == 0)
        .then(|| rest[..steps].to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn products_are_taken_apart_again() {
        for (polynomial, expected) in [
            (vec![1, 0, -4], vec![(vec![1, -2], 1), (vec![1, 2], 1)]),
            (
                vec![1, -6, 11, -6],
                vec![(vec![1, -3], 1), (vec![1, -2], 1), (vec![1, -1], 1)],
            ),
            (vec![4, 4, 1], vec![(vec![2, 1], 2)]),
            (vec![1, 0, 0, 0], vec![(vec![1, 0], 3)]),
            (
                vec![1, 0, 0, 0, 4],
                vec![(vec![1, -2, 2], 1), (vec![1, 2, 2], 1)],
            ),
            (vec![1, 0, 2, 0, 1], vec![(vec![1, 0, 1], 2)]),
            (vec![1, 0, -2], vec![(vec![1, 0, -2], 1)]),
            (vec![1, 1, 1], vec![(vec![1, 1, 1], 1)]),
            (vec![6, 1, -1], vec![(vec![2, 1], 1), (vec![3, -1], 1)]),
        ] {
            assert_eq!(factors(polynomial.clone()), expected, "{polynomial:?}");
        }
    }

    #[test]
    fn large_coefficients_end_soon() {
        let start = std::time::Instant::now();
        factors(vec![720_720, 1, 17, 0, 3, 5_040_000_000_001]);
        assert!(start.elapsed().as_secs_f64() < 2.0, "{:?}", start.elapsed());
    }
}
