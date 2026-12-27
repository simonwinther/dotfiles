//! Syntax trees as text: formulas that can be typed again, and LaTeX.
use crate::{
    format, functions,
    syntax::{Binary, Body, Comparison, Expr, Statement, Unary},
};

/// How tightly an expression holds together, from sums up to single symbols.
pub fn strength(expr: &Expr) -> u8 {
    match expr {
        Expr::Where(..) => 0,
        Expr::Binary(Binary::Or, ..) => 1,
        Expr::Binary(Binary::And, ..) => 2,
        Expr::Unary(Unary::Not, _) => 3,
        Expr::Compare(..) => 4,
        Expr::Range(..) => 5,
        Expr::Binary(Binary::Add | Binary::Sub, ..) => 6,
        Expr::Unary(Unary::Neg, _) => 7,
        Expr::Binary(Binary::Pow, ..) => 9,
        Expr::Binary(..) => 8,
        Expr::Number(value) if *value < 0.0 => 7,
        Expr::Number(value) if value.to_string().contains('e') => 8,
        Expr::Unary(..) | Expr::Prime(..) => 10,
        _ => 11,
    }
}

pub fn compared(op: Comparison) -> &'static str {
    match op {
        Comparison::Less => "<",
        Comparison::LessEqual => "≤",
        Comparison::Greater => ">",
        Comparison::GreaterEqual => "≥",
        Comparison::Equal => "=",
        Comparison::Unequal => "≠",
    }
}

fn list(items: &[Expr], write: fn(&Expr) -> String) -> String {
    items.iter().map(write).collect::<Vec<_>>().join(", ")
}

/// A formula that means the same when it is typed.
pub fn plain(expr: &Expr) -> String {
    let within = |e: &Expr, least: u8| {
        let text = plain(e);
        if strength(e) < least {
            format!("({text})")
        } else {
            text
        }
    };
    match expr {
        Expr::Number(value) => format::plain(*value, 10),
        Expr::Name(name) => name.clone(),
        Expr::Unary(Unary::Neg, a) => format!("-{}", within(a, 8)),
        Expr::Unary(Unary::Not, a) => format!("not {}", within(a, 4)),
        Expr::Unary(Unary::Factorial, a) => format!("{}!", within(a, 11)),
        Expr::Unary(Unary::Percent, a) => format!("{}%", within(a, 11)),
        Expr::Unary(Unary::Degrees, a) => format!("{}°", within(a, 11)),
        Expr::Binary(op, a, b) => {
            let (sign, level, right) = match op {
                Binary::Or => (" or ", 1, 2),
                Binary::And => (" and ", 2, 3),
                Binary::Add => (" + ", 6, 6),
                Binary::Sub => (" - ", 6, 7),
                Binary::Mul => (" * ", 8, 9),
                Binary::Dot => (" · ", 8, 9),
                Binary::Cross => (" × ", 8, 9),
                Binary::Div => (" / ", 8, 9),
                Binary::FloorDiv => (" // ", 8, 9),
                Binary::Mod => (" % ", 8, 9),
                Binary::Solve => (" \\ ", 8, 9),
                Binary::Pow => ("^", 10, 9),
            };
            let tight =
                *op == Binary::Mul && matches!(**a, Expr::Number(_)) && !starts_with_digit(b);
            let sign = if tight { "" } else { sign };
            format!("{}{sign}{}", within(a, level), within(b, right))
        }
        Expr::Compare(a, chain) => {
            let rest: String = chain
                .iter()
                .map(|(op, b)| format!(" {} {}", compared(*op), within(b, 5)))
                .collect();
            format!("{}{rest}", within(a, 5))
        }
        Expr::Call(name, args) => format!("{name}({})", list(args, plain)),
        Expr::Prime(a, count) => format!("{}{}", within(a, 11), "'".repeat(*count as usize)),
        Expr::Apply(a, args) => format!("{}({})", plain(a), list(args, plain)),
        Expr::Tuple(items) => format!("({})", list(items, plain)),
        Expr::Matrix(rows) => {
            let rows: Vec<_> = rows.iter().map(|r| list(r, plain)).collect();
            format!("[{}]", rows.join("; "))
        }
        Expr::List(items) => format!("{{{}}}", list(items, plain)),
        Expr::Bars(a) => format!("|{}|", plain(a)),
        Expr::Norm(a) => format!("||{}||", plain(a)),
        Expr::Cases(cases, otherwise) => {
            let mut parts: Vec<_> = cases
                .iter()
                .map(|(c, v)| format!("{}: {}", plain(c), plain(v)))
                .collect();
            parts.extend(otherwise.iter().map(|e| plain(e)));
            format!("{{{}}}", parts.join(", "))
        }
        Expr::Where(a, condition) => format!("{} {{{}}}", plain(a), plain(condition)),
        Expr::Index(a, args) => format!("{}[{}]", within(a, 11), list(args, plain)),
        Expr::Range(a, b) => format!("{}..{}", within(a, 6), within(b, 6)),
    }
}

/// Whether a number right before it would run into it.
pub fn starts_with_digit(expr: &Expr) -> bool {
    match expr {
        Expr::Number(_) => true,
        Expr::Binary(_, a, _) | Expr::Unary(_, a) | Expr::Index(a, _) => starts_with_digit(a),
        // "2e1" would read as 20.
        Expr::Name(name) => {
            let mut letters = name.chars();
            matches!(letters.next(), Some('e' | 'E'))
                && letters.next().is_some_and(|c| c.is_ascii_digit())
        }
        _ => false,
    }
}

const LETTERS: [(&str, &str); 21] = [
    ("α", "alpha"),
    ("β", "beta"),
    ("γ", "gamma"),
    ("δ", "delta"),
    ("ε", "varepsilon"),
    ("η", "eta"),
    ("θ", "theta"),
    ("κ", "kappa"),
    ("λ", "lambda"),
    ("μ", "mu"),
    ("ν", "nu"),
    ("ξ", "xi"),
    ("π", "pi"),
    ("ρ", "rho"),
    ("σ", "sigma"),
    ("τ", "tau"),
    ("φ", "varphi"),
    ("χ", "chi"),
    ("ψ", "psi"),
    ("ω", "omega"),
    ("∞", "infty"),
];

fn latex_name(name: &str) -> String {
    let (head, index) = name.split_once('_').map_or_else(
        || {
            // x1 reads as x with index 1.
            let digits = name.find(|c: char| c.is_ascii_digit()).filter(|at| *at > 0);
            digits.map_or((name, None), |at| (&name[..at], Some(&name[at..])))
        },
        |(a, b)| (a, Some(b)),
    );
    let head = match LETTERS.iter().find(|(letter, _)| *letter == head) {
        Some((_, command)) => format!("\\{command}"),
        None if head == "Δ" => "\\Delta".into(),
        None if head == "Ω" => "\\Omega".into(),
        None if head == "…" => "\\dots".into(),
        None if head.chars().count() > 1 => format!("\\mathrm{{{head}}}"),
        None => head.into(),
    };
    match index {
        Some(index) => format!("{head}_{{{index}}}"),
        None => head,
    }
}

pub fn latex(expr: &Expr) -> String {
    let within = |e: &Expr, least: u8| {
        let text = latex(e);
        if strength(e) < least {
            format!("\\left({text}\\right)")
        } else {
            text
        }
    };
    match expr {
        Expr::Number(value) => {
            let text = format::plain(*value, 6);
            match text.split_once('e') {
                Some((mantissa, power)) => format!("{mantissa} \\cdot 10^{{{power}}}"),
                None => text.replace('∞', "\\infty"),
            }
        }
        Expr::Name(name) => latex_name(name),
        Expr::Unary(Unary::Neg, a) => format!("-{}", within(a, 8)),
        Expr::Unary(Unary::Not, a) => format!("\\neg {}", within(a, 4)),
        Expr::Unary(Unary::Factorial, a) => format!("{}!", within(a, 11)),
        Expr::Unary(Unary::Percent, a) => format!("{}\\%", within(a, 11)),
        Expr::Unary(Unary::Degrees, a) => format!("{}^{{\\circ}}", within(a, 11)),
        Expr::Binary(Binary::Div, a, b) => format!("\\frac{{{}}}{{{}}}", latex(a), latex(b)),
        Expr::Binary(Binary::Pow, a, b) => match &**a {
            Expr::Call(name, args) if name != "sqrt" && args.len() == 1 => {
                format!(
                    "{}^{{{}}}\\left({}\\right)",
                    operator(name),
                    latex(b),
                    latex(&args[0])
                )
            }
            a => format!("{}^{{{}}}", within(a, 10), latex(b)),
        },
        Expr::Binary(op, a, b) => {
            let (sign, level, right) = match op {
                Binary::Or => (" \\lor ", 1, 2),
                Binary::And => (" \\land ", 2, 3),
                Binary::Add => (" + ", 6, 6),
                Binary::Sub => (" - ", 6, 7),
                Binary::Dot => (" \\cdot ", 8, 9),
                Binary::Cross => (" \\times ", 8, 9),
                Binary::Mod => (" \\bmod ", 8, 9),
                Binary::Solve => (" \\backslash ", 8, 9),
                Binary::FloorDiv => {
                    return format!(
                        "\\left\\lfloor \\frac{{{}}}{{{}}} \\right\\rfloor",
                        latex(a),
                        latex(b)
                    );
                }
                _ if starts_with_digit(b) => (" \\cdot ", 8, 9),
                _ => (" ", 8, 9),
            };
            format!("{}{sign}{}", within(a, level), within(b, right))
        }
        Expr::Compare(a, chain) => {
            let sign = |op| match op {
                Comparison::Less => "<",
                Comparison::LessEqual => "\\le",
                Comparison::Greater => ">",
                Comparison::GreaterEqual => "\\ge",
                Comparison::Equal => "=",
                Comparison::Unequal => "\\ne",
            };
            let rest: String = chain
                .iter()
                .map(|(op, b)| format!(" {} {}", sign(*op), latex(b)))
                .collect();
            format!("{}{rest}", latex(a))
        }
        Expr::Call(name, args) => match (functions::first_name(name), &args[..]) {
            ("sqrt", [a]) => format!("\\sqrt{{{}}}", latex(a)),
            ("cbrt", [a]) => format!("\\sqrt[3]{{{}}}", latex(a)),
            ("root", [a, n]) => format!("\\sqrt[{}]{{{}}}", latex(n), latex(a)),
            ("abs", [a]) => format!("\\left|{}\\right|", latex(a)),
            ("norm", [a]) => format!("\\left\\lVert {} \\right\\rVert", latex(a)),
            ("floor", [a]) => format!("\\left\\lfloor {} \\right\\rfloor", latex(a)),
            ("ceil", [a]) => format!("\\left\\lceil {} \\right\\rceil", latex(a)),
            ("integral", [f, a, b]) => {
                format!(
                    "\\int_{{{}}}^{{{}}} {} \\, \\mathrm{{d}}x",
                    latex(a),
                    latex(b),
                    within(f, 8)
                )
            }
            ("integral", [f, x, a, b]) => {
                format!(
                    "\\int_{{{}}}^{{{}}} {} \\, \\mathrm{{d}}{}",
                    latex(a),
                    latex(b),
                    within(f, 8),
                    latex(x)
                )
            }
            (known @ ("sum" | "product"), [f, k, a, b]) => {
                let sign = if known == "sum" { "\\sum" } else { "\\prod" };
                format!(
                    "{sign}_{{{}={}}}^{{{}}} {}",
                    latex(k),
                    latex(a),
                    latex(b),
                    within(f, 8)
                )
            }
            ("transpose", [a]) => format!("{}^{{\\mathsf{{T}}}}", within(a, 11)),
            ("inv", [a]) => format!("{}^{{-1}}", within(a, 11)),
            _ => format!("{}\\left({}\\right)", operator(name), list(args, latex)),
        },
        Expr::Prime(a, count) => format!("{}{}", within(a, 11), "'".repeat(*count as usize)),
        Expr::Apply(a, args) => format!("{}\\left({}\\right)", latex(a), list(args, latex)),
        Expr::Tuple(items) => format!("\\left({}\\right)", list(items, latex)),
        Expr::Matrix(rows) => {
            // A single row is a vector, which is written as a column.
            let single = rows.len() == 1;
            let rows: Vec<String> = if single {
                rows[0].iter().map(latex).collect()
            } else {
                rows.iter()
                    .map(|r| r.iter().map(latex).collect::<Vec<_>>().join(" & "))
                    .collect()
            };
            format!(
                "\\begin{{bmatrix}} {} \\end{{bmatrix}}",
                rows.join(" \\\\ ")
            )
        }
        Expr::List(items) => format!("\\left\\{{{}\\right\\}}", list(items, latex)),
        Expr::Bars(a) => format!("\\left|{}\\right|", latex(a)),
        Expr::Norm(a) => format!("\\left\\lVert {} \\right\\rVert", latex(a)),
        Expr::Cases(cases, otherwise) => {
            let mut rows: Vec<_> = cases
                .iter()
                .map(|(c, v)| format!("{} & \\text{{if }} {}", latex(v), latex(c)))
                .collect();
            rows.extend(
                otherwise
                    .iter()
                    .map(|e| format!("{} & \\text{{otherwise}}", latex(e))),
            );
            format!("\\begin{{cases}} {} \\end{{cases}}", rows.join(" \\\\ "))
        }
        Expr::Where(a, condition) => format!("{}, \\quad {}", latex(a), latex(condition)),
        Expr::Index(a, args) => format!("{}_{{{}}}", within(a, 11), list(args, latex)),
        Expr::Range(a, b) => format!("{}, \\dots, {}", latex(a), latex(b)),
    }
}

/// A whole line, with its result if there is one.
pub fn latex_line(statement: &Statement, result: Option<&Expr>) -> String {
    let mut parts = vec![];
    if let Some(name) = &statement.name {
        let params: Vec<_> = statement
            .params
            .iter()
            .flatten()
            .map(|p| latex_name(p))
            .collect();
        let params = if params.is_empty() {
            String::new()
        } else {
            format!("\\left({}\\right)", params.join(", "))
        };
        parts.push(format!("{}{params}", latex_name(name)));
    }
    match &statement.body {
        Body::Value(value) => parts.push(latex(value)),
        Body::Equation(a, b) => parts.extend([latex(a), latex(b)]),
        Body::Note(text) => return format!("\\text{{{text}}}"),
    }
    parts.extend(result.map(latex));
    parts.join(" = ")
}

fn operator(name: &str) -> String {
    match name {
        "sin" | "cos" | "tan" | "sec" | "csc" | "cot" | "sinh" | "cosh" | "tanh" | "exp" | "ln"
        | "log" | "det" | "min" | "max" | "gcd" => format!("\\{name}"),
        "asin" | "acos" | "atan" => format!("\\arc{}", &name[1..]),
        name if name.chars().count() == 1 => name.into(),
        name => match name.split_once('_') {
            Some(("log", base)) => format!("\\log_{{{base}}}"),
            _ => format!("\\operatorname{{{}}}", name.replace('_', "\\_")),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::syntax::{Body, parse};

    fn tree(text: &str) -> Expr {
        match parse(text, &|_: &str| None, false).unwrap().body {
            Body::Value(e) => e,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn plain_text_reads_back_as_the_same_formula() {
        for text in [
            "-(x + 1)^2",
            "(-2)^x",
            "a - (b - c)",
            "a / (b * c)",
            "2x*3",
            "2^3^2",
            "(2^3)^2",
            "sin(x)^2 + |x|",
            "[1, 2; 3, 4]*[5; 6]",
            "{x < 0: -x, x^2}",
            "x^2 {0 < x < 2}",
            "3*e^x",
            "f'(x)",
        ] {
            let tree = |text: &str| {
                let names = |n: &str| (n == "f").then_some(crate::syntax::Sort::Function);
                match parse(text, &names, false).unwrap().body {
                    Body::Value(e) => e,
                    other => panic!("{other:?}"),
                }
            };
            let first = tree(text);
            assert_eq!(
                tree(&plain(&first)),
                first,
                "{text} became {}",
                plain(&first)
            );
        }
    }

    #[test]
    fn latex_uses_fractions_matrices_and_operators() {
        for (text, wanted) in [
            ("sin(x)/x", "\\frac{\\sin\\left(x\\right)}{x}"),
            (
                "[1 2; 3 4]",
                "\\begin{bmatrix} 1 & 2 \\\\ 3 & 4 \\end{bmatrix}",
            ),
            ("sin^2(x)", "\\sin^{2}\\left(x\\right)"),
            ("2*3^x1", "2 \\cdot 3^{x_{1}}"),
            ("sqrt(θ)", "\\sqrt{\\theta}"),
        ] {
            assert_eq!(latex(&tree(text)), wanted);
        }
    }
}
