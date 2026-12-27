//! Formulas the way they are written by hand, with fractions, exponents and roots.
use crate::paint::{Style, Text};
use gtk::{cairo, pango};
use plot_core::{
    format, functions,
    sheet::is_number,
    syntax::{Binary, Body, COORDINATES, Expr, Statement, Unary, constant},
    write::{compared, starts_with_digit, strength},
};

#[derive(Clone, Copy, Debug)]
enum Step {
    Move(f64, f64),
    Line(f64, f64),
    Curve([f64; 6]),
}

#[derive(Clone, Debug)]
enum Part {
    Text {
        text: Text,
        x: f64,
        y: f64,
    },
    Stroke {
        steps: Vec<Step>,
        width: f64,
        x: f64,
        y: f64,
    },
}

/// A piece of a formula. Heights are measured from its baseline.
#[derive(Clone, Debug, Default)]
pub struct Math {
    pub width: f64,
    pub above: f64,
    pub below: f64,
    parts: Vec<Part>,
}

impl Math {
    pub fn height(&self) -> f64 {
        self.above + self.below
    }

    /// Place another piece with its baseline moved by (x, y).
    fn put(&mut self, other: Math, x: f64, y: f64) {
        self.width = self.width.max(x + other.width);
        self.above = self.above.max(other.above - y);
        self.below = self.below.max(other.below + y);
        self.parts.extend(other.parts.into_iter().map(|mut part| {
            let (Part::Text { x: px, y: py, .. } | Part::Stroke { x: px, y: py, .. }) = &mut part;
            *px += x;
            *py += y;
            part
        }));
    }
    /// Follow this piece with another one after a gap.
    pub fn then(mut self, gap: f64, other: Math) -> Self {
        let x = self.width + gap;
        self.put(other, x, 0.0);
        self
    }
    fn stroke(&mut self, steps: Vec<Step>, width: f64) {
        self.parts.push(Part::Stroke {
            steps,
            width,
            x: 0.0,
            y: 0.0,
        });
    }

    /// Draw in the current color, starting on the baseline at (x, y).
    pub fn draw(&self, cr: &cairo::Context, x: f64, y: f64) {
        for part in &self.parts {
            match part {
                Part::Text { text, x: px, y: py } => text.at(cr, x + px, y + py),
                Part::Stroke {
                    steps,
                    width,
                    x: px,
                    y: py,
                } => {
                    let (x, y) = (x + px, y + py);
                    cr.new_path();
                    for step in steps {
                        match *step {
                            Step::Move(a, b) => cr.move_to(x + a, y + b),
                            Step::Line(a, b) => cr.line_to(x + a, y + b),
                            Step::Curve([a, b, c, d, e, f]) => {
                                cr.curve_to(x + a, y + b, x + c, y + d, x + e, y + f)
                            }
                        }
                    }
                    cr.set_line_width(*width);
                    cr.set_line_cap(cairo::LineCap::Round);
                    cr.set_line_join(cairo::LineJoin::Round);
                    let _ = cr.stroke();
                }
            }
        }
    }
}

/// The part of a font size at which small texts stay readable.
const SMALLEST: f64 = 8.0;
/// Room on both sides of a sign like "=".
pub const AROUND: f64 = 0.24;
/// Height of the middle of "−" and "=" above the baseline.
const AXIS: f64 = 0.36;

pub struct Setter<'a> {
    pub context: &'a pango::Context,
    /// How many digits numbers may have.
    pub digits: usize,
}

impl Setter<'_> {
    fn text(&self, text: &str, size: f64, italic: bool) -> Math {
        let text = Text::new(
            self.context,
            text,
            Style {
                italic,
                ..Style::new(size)
            },
        );
        Math {
            width: text.width,
            above: 0.76 * size,
            below: 0.22 * size,
            parts: vec![Part::Text {
                text,
                x: 0.0,
                y: 0.0,
            }],
        }
    }
    fn upright(&self, text: &str, size: f64) -> Math {
        self.text(text, size, false)
    }
    pub fn letters(&self, text: &str, size: f64) -> Math {
        self.upright(text, size)
    }
    /// A sign with room on both sides.
    fn between(&self, a: Math, sign: &str, b: Math, size: f64) -> Math {
        a.then(AROUND * size, self.upright(sign, size))
            .then(AROUND * size, b)
    }

    pub fn name(&self, name: &str, size: f64) -> Math {
        let digits = name.find(|c: char| c.is_ascii_digit()).filter(|at| *at > 0);
        let (head, index) = match (name.split_once('_'), digits) {
            (Some((head, index)), _) => (head, index),
            (None, Some(at)) => name.split_at(at),
            _ => (name, ""),
        };
        let symbol = constant(name).is_some();
        let mut math = self.text(head, size, head.chars().count() == 1 && !symbol);
        if !index.is_empty() {
            let small = script(size);
            let index = self.text(
                index,
                small,
                index.chars().all(char::is_alphabetic) && index.chars().count() == 1,
            );
            math.put(index, math.width + 0.04 * size, 0.2 * size);
        }
        math
    }

    pub fn statement(&self, statement: &Statement, size: f64) -> Math {
        let head = statement.name.as_ref().map(|name| {
            let head = self.name(name, size);
            match &statement.params {
                Some(params) => {
                    let params: Vec<_> = params.iter().map(|p| self.name(p, size)).collect();
                    head.then(
                        0.02 * size,
                        self.fenced('(', self.listed(params, size), ')', size),
                    )
                }
                None => head,
            }
        });
        let body = match &statement.body {
            Body::Value(value) => self.expr(value, size),
            Body::Equation(a, b) => self.between(self.expr(a, size), "=", self.expr(b, size), size),
            Body::Note(text) => self.upright(text, size),
        };
        match head {
            Some(head) => self.between(head, "=", body, size),
            None => body,
        }
    }

    /// "= result", to follow a formula.
    pub fn result(&self, value: &Expr, size: f64) -> Math {
        let setter = Setter { digits: 6, ..*self };
        self.upright("=", size)
            .then(AROUND * size, setter.expr(value, size))
    }
    /// The result of a line. Fractions, roots and multiples of π are followed by their decimals.
    pub fn outcome(&self, shown: &Expr, number: Option<f64>, size: f64) -> Math {
        let math = self.result(shown, size);
        match number.filter(|_| !is_number(shown)) {
            Some(value) => math.then(
                0.4 * size,
                self.upright(&format!("≈ {}", format::number(value, 6)), 0.88 * size),
            ),
            None => math,
        }
    }

    fn within(&self, expr: &Expr, least: u8, size: f64) -> Math {
        let math = self.expr(expr, size);
        if strength(expr) < least {
            self.fenced('(', math, ')', size)
        } else {
            math
        }
    }
    fn listed(&self, items: Vec<Math>, size: f64) -> Math {
        let mut items = items.into_iter();
        let first = items.next().unwrap_or_default();
        items.fold(first, |math, item| {
            math.then(0.0, self.upright(",", size))
                .then(0.26 * size, item)
        })
    }
    fn exprs(&self, items: &[Expr], size: f64) -> Math {
        self.listed(items.iter().map(|i| self.expr(i, size)).collect(), size)
    }

    /// Surround a piece with brackets that are as tall as it is.
    fn fenced(&self, open: char, inner: Math, close: char, size: f64) -> Math {
        let glyphs = inner.above <= 0.95 * size && inner.below <= 0.4 * size;
        let (above, below) = (inner.above + 0.05 * size, inner.below + 0.05 * size);
        let fence = |sign: char| {
            if sign == ' ' {
                return Math::default();
            }
            if glyphs && !matches!(sign, '|' | '‖') {
                return self.upright(sign.encode_utf8(&mut [0; 4]), size);
            }
            tall(sign, above, below, size)
        };
        let gap = if glyphs && open != '|' && open != '‖' {
            0.02 * size
        } else {
            0.1 * size
        };
        fence(open).then(gap, inner).then(gap, fence(close))
    }

    fn call(&self, name: &str, args: &[Expr], size: f64) -> Math {
        self.name(name, size).then(
            0.03 * size,
            self.fenced('(', self.exprs(args, size), ')', size),
        )
    }

    fn superscript(&self, mut base: Math, exponent: Math, size: f64) -> Math {
        let up = (0.4 * size).max(base.above - 0.46 * size) + 0.4 * exponent.below;
        let at = base.width + 0.05 * size;
        base.put(exponent, at, -up);
        base
    }
    fn subscript(&self, mut base: Math, index: Math, size: f64) -> Math {
        let at = base.width + 0.03 * size;
        let down = (0.2 * size).max(base.below - 0.1 * size);
        base.put(index, at, down);
        base
    }

    fn fraction(&self, above: Math, below: Math, size: f64) -> Math {
        let gap = 0.15 * size;
        let width = above.width.max(below.width) + 0.3 * size;
        let mut math = Math {
            width,
            ..Math::default()
        };
        let (x, y) = (
            (width - above.width) / 2.0,
            -AXIS * size - gap - above.below,
        );
        math.put(above, x, y);
        let (x, y) = (
            (width - below.width) / 2.0,
            -AXIS * size + gap + below.above,
        );
        math.put(below, x, y);
        let rule = -AXIS * size;
        math.stroke(
            vec![
                Step::Move(0.06 * size, rule),
                Step::Line(width - 0.06 * size, rule),
            ],
            thickness(size),
        );
        math
    }

    fn root(&self, inner: Math, index: Option<Math>, size: f64) -> Math {
        let top = -(inner.above + 0.1 * size);
        let bottom = inner.below * 0.8;
        let start = index
            .as_ref()
            .map_or(0.0, |i| (i.width - 0.22 * size).max(0.0));
        let mut math = Math {
            above: -top + 0.06 * size,
            ..Math::default()
        };
        let after = start + 0.6 * size;
        let width = after + inner.width + 0.08 * size;
        math.put(inner, after, 0.0);
        math.width = width + 0.06 * size;
        math.stroke(
            vec![
                Step::Move(start + 0.04 * size, -0.26 * size),
                Step::Line(start + 0.15 * size, -0.32 * size),
                Step::Line(start + 0.31 * size, bottom),
                Step::Line(start + 0.5 * size, top),
                Step::Line(width, top),
            ],
            thickness(size),
        );
        if let Some(index) = index {
            math.put(index, 0.0, -0.52 * size);
        }
        math
    }

    /// Rows and columns between brackets.
    fn grid(&self, open: char, rows: Vec<Vec<Math>>, close: char, left: bool, size: f64) -> Math {
        let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
        let widths: Vec<f64> = (0..columns)
            .map(|c| {
                rows.iter()
                    .filter_map(|r| r.get(c))
                    .map(|m| m.width)
                    .fold(0.0, f64::max)
            })
            .collect();
        let (between, apart) = (0.75 * size, 0.28 * size);
        let heights: Vec<(f64, f64)> = rows
            .iter()
            .map(|r| {
                r.iter().fold((0.5 * size, 0.1 * size), |(a, b), m| {
                    (a.max(m.above), b.max(m.below))
                })
            })
            .collect();
        let total: f64 = heights.iter().map(|(a, b)| a + b).sum::<f64>()
            + apart * (rows.len().max(1) - 1) as f64;
        let mut inner = Math::default();
        let mut top = -AXIS * size - total / 2.0;
        for (row, (above, below)) in rows.into_iter().zip(heights) {
            let mut x = 0.0;
            for (entry, width) in row.into_iter().zip(&widths) {
                let free = if left {
                    0.0
                } else {
                    (width - entry.width) / 2.0
                };
                inner.put(entry, x + free, top + above);
                x += width + between;
            }
            top += above + below + apart;
        }
        let (above, below) = (inner.above + 0.08 * size, inner.below + 0.08 * size);
        let mut math = tall(open, above, below, size).then(0.18 * size, inner);
        if close != ' ' {
            math = math.then(0.18 * size, tall(close, above, below, size));
        }
        math
    }
    fn matrix(&self, rows: &[Vec<Expr>], size: f64) -> Math {
        let set = |e| self.expr(e, size);
        let rows = match rows {
            // A single row is a vector, which is written as a column.
            [row] if row.len() <= 4 => row.iter().map(|e| vec![set(e)]).collect(),
            _ => rows.iter().map(|r| r.iter().map(set).collect()).collect(),
        };
        self.grid('[', rows, ']', false, size)
    }
    fn cases(&self, cases: &[(Expr, Expr)], otherwise: Option<&Expr>, size: f64) -> Math {
        let mut rows: Vec<Vec<Math>> = cases
            .iter()
            .map(|(condition, value)| {
                let word = self.upright("if", size);
                vec![
                    self.expr(value, size),
                    word.then(0.3 * size, self.expr(condition, size)),
                ]
            })
            .collect();
        rows.extend(
            otherwise.map(|value| vec![self.expr(value, size), self.upright("otherwise", size)]),
        );
        self.grid('{', rows, ' ', true, size)
    }

    /// A sum or product sign with its bounds below and above it.
    fn bounded(&self, sign: &str, below: Math, above: Option<Math>, size: f64) -> Math {
        let word = sign.chars().count() > 1;
        let big = if word { size } else { 1.45 * size };
        let mut glyph = self.upright(sign, big);
        if !word {
            // Centered on the height of the other signs.
            let shift = 0.36 * big - AXIS * size;
            glyph = std::mem::take(&mut glyph).lowered(shift);
        }
        let width = glyph
            .width
            .max(below.width)
            .max(above.as_ref().map_or(0.0, |a| a.width));
        let mut math = Math {
            width,
            ..Math::default()
        };
        let (top, bottom) = if word {
            (0.76 * size, 0.1 * size)
        } else {
            (glyph.above, glyph.below * 0.8)
        };
        math.put(glyph.clone(), (width - glyph.width) / 2.0, 0.0);
        let (x, y) = ((width - below.width) / 2.0, bottom + below.above);
        math.put(below, x, y);
        if let Some(above) = above {
            let (x, y) = ((width - above.width) / 2.0, -top - above.below * 0.6);
            math.put(above, x, y);
        }
        math
    }

    fn integral(&self, bounds: Option<(&Expr, &Expr)>, f: &Expr, var: Math, size: f64) -> Math {
        let big = 1.5 * size;
        let shift = 0.36 * big - AXIS * size;
        let mut sign = self.upright("∫", big).lowered(shift);
        if let Some((from, to)) = bounds {
            let small = script(size);
            let at = sign.width;
            let (above, below) = (sign.above, sign.below);
            sign.put(self.expr(from, small), at - 0.1 * size, below + 0.1 * small);
            sign.put(self.expr(to, small), at + 0.06 * size, -above + 0.5 * small);
        }
        let d = self.upright("d", size).then(0.0, var);
        sign.then(0.12 * size, self.within(f, 6, size))
            .then(0.2 * size, d)
    }

    fn function(&self, name: &str, args: &[Expr], size: f64) -> Math {
        let known = functions::find(name).map_or(name, |f| f.names[0]);
        let small = script(size);
        match (known, args) {
            ("sqrt", [a]) => self.root(self.expr(a, size), None, size),
            ("cbrt", [a]) => self.root(self.expr(a, size), Some(self.upright("3", small)), size),
            ("root", [a, n]) => self.root(self.expr(a, size), Some(self.expr(n, small)), size),
            ("abs", [a]) => self.fenced('|', self.expr(a, size), '|', size),
            ("norm", [a]) => self.fenced('‖', self.expr(a, size), '‖', size),
            ("floor", [a]) => self.fenced('⌊', self.expr(a, size), '⌋', size),
            ("ceil", [a]) => self.fenced('⌈', self.expr(a, size), '⌉', size),
            ("exp", [a]) => self.superscript(self.upright("e", size), self.expr(a, small), size),
            ("inv", [a]) => {
                self.superscript(self.within(a, 11, size), self.upright("−1", small), size)
            }
            ("transpose", [a]) => {
                self.superscript(self.within(a, 11, size), self.upright("T", small), size)
            }
            ("dot", [a, b]) => {
                self.between(self.within(a, 9, size), "·", self.within(b, 9, size), size)
            }
            ("cross", [a, b]) => {
                self.between(self.within(a, 9, size), "×", self.within(b, 9, size), size)
            }
            ("log", [base, a]) => self.log(self.expr(base, small), a, size),
            ("log2", [a]) => self.log(self.upright("2", small), a, size),
            ("log10", [a]) => self.log(self.upright("10", small), a, size),
            ("binomial", [n, k]) => self.grid(
                '(',
                vec![vec![self.expr(n, size)], vec![self.expr(k, size)]],
                ')',
                false,
                size,
            ),
            ("if", [condition, a, b]) => {
                self.cases(&[(condition.clone(), a.clone())], Some(b), size)
            }
            ("integral", [f]) => self.integral(None, f, self.variable(f, size), size),
            ("integral", [f, from, to]) => {
                self.integral(Some((from, to)), f, self.variable(f, size), size)
            }
            ("integral", [f, var, from, to]) => {
                self.integral(Some((from, to)), f, self.expr(var, size), size)
            }
            ("sum" | "product", [f, k, from, to]) => {
                let sign = if known == "sum" { "∑" } else { "∏" };
                let below = self
                    .expr(k, small)
                    .then(0.1 * small, self.upright("=", small));
                let below = below.then(0.1 * small, self.expr(from, small));
                self.bounded(sign, below, Some(self.expr(to, small)), size)
                    .then(0.14 * size, self.within(f, 7, size))
            }
            ("limit", [f, to]) => {
                let below = self
                    .variable(f, small)
                    .then(0.1 * small, self.upright("→", small));
                let below = below.then(0.1 * small, self.expr(to, small));
                self.bounded("lim", below, None, size)
                    .then(0.2 * size, self.within(f, 7, size))
            }
            ("diff", [f]) => self.derivative(f, self.variable(f, size * NESTED), None, size),
            ("diff", [f, var]) => self.derivative(f, self.expr(var, size * NESTED), None, size),
            ("diff", [f, var, n]) => {
                self.derivative(f, self.expr(var, size * NESTED), Some(n), size)
            }
            _ => self.call(name, args, size),
        }
    }
    fn log(&self, base: Math, of: &Expr, size: f64) -> Math {
        let head = self.subscript(self.upright("log", size), base, size);
        head.then(
            0.04 * size,
            self.fenced('(', self.expr(of, size), ')', size),
        )
    }
    fn derivative(&self, f: &Expr, var: Math, count: Option<&Expr>, size: f64) -> Math {
        let part = size * NESTED;
        let raised = |math: Math| match count {
            Some(n) => self.superscript(math, self.expr(n, script(part)), part),
            None => math,
        };
        let below = raised(self.upright("d", part).then(0.0, var));
        let sign = self.fraction(raised(self.upright("d", part)), below, size);
        sign.then(0.12 * size, self.within(f, 7, size))
    }
    /// The symbol that a formula depends on.
    fn variable(&self, f: &Expr, size: f64) -> Math {
        self.name(symbol(f).unwrap_or("x"), size)
    }

    fn product(&self, a: &Expr, b: &Expr, size: f64) -> Math {
        let left = self.within(a, 8, size);
        let right = self.within(b, 9, size);
        let word = |e: &Expr| matches!(last(e), Expr::Name(n) if n.chars().count() > 1 && !n.contains('_'));
        let fenced = strength(b) < 9 || matches!(b, Expr::Tuple(_));
        if starts_with_digit(b) || word(a) && fenced || is_ratio(b) && matches!(a, Expr::Number(_))
        {
            return self.between(left, "·", right, size);
        }
        let gap = match (a, first(b)) {
            (_, Expr::Call(..)) | (Expr::Call(..), _) => 0.16,
            (Expr::Number(_), _) => 0.04,
            _ => 0.1,
        };
        left.then(gap * size, right)
    }

    pub fn expr(&self, expr: &Expr, size: f64) -> Math {
        match expr {
            Expr::Number(value) => self.number(*value, size),
            Expr::Name(name) => self.name(name, size),
            Expr::Unary(op, a) => {
                let after =
                    |sign: &str| self.within(a, 11, size).then(0.0, self.upright(sign, size));
                match op {
                    Unary::Neg => self
                        .upright("−", size)
                        .then(0.06 * size, self.within(a, 8, size)),
                    Unary::Not => self
                        .upright("not", size)
                        .then(0.26 * size, self.within(a, 4, size)),
                    Unary::Factorial => after("!"),
                    Unary::Percent => after("%"),
                    Unary::Degrees => after("°"),
                }
            }
            Expr::Binary(op, a, b) => self.binary(*op, a, b, size),
            Expr::Compare(a, chain) => {
                chain.iter().fold(self.within(a, 5, size), |math, (op, b)| {
                    self.between(math, compared(*op), self.within(b, 5, size), size)
                })
            }
            Expr::Call(name, args) => self.function(name, args, size),
            Expr::Prime(a, count) => {
                let primes = self.upright(&"′".repeat(*count as usize), size);
                self.within(a, 11, size).then(0.03 * size, primes)
            }
            Expr::Apply(f, args) => {
                let inner = self.fenced('(', self.exprs(args, size), ')', size);
                // Without parentheses, d/dx f(3) would be the derivative of a number.
                let is_sign = matches!(&**f, Expr::Call(name, _)
                    if ["diff", "integral"].contains(&functions::first_name(name)));
                let f = if is_sign {
                    self.fenced('(', self.expr(f, size), ')', size)
                } else {
                    self.within(f, 10, size)
                };
                f.then(0.03 * size, inner)
            }
            Expr::Tuple(items) => self.fenced('(', self.exprs(items, size), ')', size),
            Expr::List(items) => self.fenced('{', self.exprs(items, size), '}', size),
            Expr::Matrix(rows) => self.matrix(rows, size),
            Expr::Bars(a) => self.fenced('|', self.expr(a, size), '|', size),
            Expr::Norm(a) => self.fenced('‖', self.expr(a, size), '‖', size),
            Expr::Cases(cases, otherwise) => self.cases(cases, otherwise.as_deref(), size),
            Expr::Where(a, condition) => {
                let word = self.upright("for", size);
                let condition = word.then(0.28 * size, self.expr(condition, size));
                self.expr(a, size).then(0.7 * size, condition)
            }
            Expr::Index(a, args) => self.subscript(
                self.within(a, 11, size),
                self.exprs(args, script(size)),
                size,
            ),
            Expr::Range(a, b) => self
                .within(a, 6, size)
                .then(0.1 * size, self.upright("…", size))
                .then(0.1 * size, self.within(b, 6, size)),
        }
    }

    fn number(&self, value: f64, size: f64) -> Math {
        let text = format::number(value, self.digits);
        let Some((digits, power)) = text.split_once('e') else {
            return self.upright(&text, size);
        };
        let base = self.upright(&format!("{digits} · 10"), size);
        self.superscript(
            base,
            self.upright(&power.replace('-', "−"), script(size)),
            size,
        )
    }

    fn binary(&self, op: Binary, a: &Expr, b: &Expr, size: f64) -> Math {
        let sides = |sign: &str, left: u8, right: u8| {
            self.between(
                self.within(a, left, size),
                sign,
                self.within(b, right, size),
                size,
            )
        };
        match op {
            Binary::Add => sides("+", 6, 6),
            Binary::Sub => sides("−", 6, 7),
            Binary::Mul => self.product(a, b, size),
            Binary::Dot => sides("·", 8, 9),
            Binary::Cross => sides("×", 8, 9),
            Binary::Mod => sides("mod", 8, 9),
            Binary::Solve => sides("\\", 8, 9),
            Binary::And => sides("and", 2, 3),
            Binary::Or => sides("or", 1, 2),
            Binary::Div => {
                let part = (size * NESTED).max(SMALLEST);
                self.fraction(self.expr(a, part), self.expr(b, part), size)
            }
            Binary::FloorDiv => {
                let part = (size * NESTED).max(SMALLEST);
                let inner = self.fraction(self.expr(a, part), self.expr(b, part), size);
                self.fenced('⌊', inner, '⌋', size)
            }
            Binary::Pow => {
                let exponent = self.expr(b, script(size));
                match a {
                    // sin²(x) instead of sin(x)².
                    Expr::Call(name, args)
                        if functions::find(name).is_some_and(|f| {
                            f.is_plain()
                                && f.names[0] != "sqrt"
                                && f.names[0] != "abs"
                                && f.names[0] != "exp"
                        }) =>
                    {
                        let head = self.superscript(self.name(name, size), exponent, size);
                        head.then(
                            0.03 * size,
                            self.fenced('(', self.exprs(args, size), ')', size),
                        )
                    }
                    _ => self.superscript(self.within(a, 11, size), exponent, size),
                }
            }
        }
    }
}

/// The size of formulas inside of fractions.
const NESTED: f64 = 0.86;

fn script(size: f64) -> f64 {
    (0.7 * size).max(SMALLEST)
}
fn thickness(size: f64) -> f64 {
    (0.075 * size).max(0.9)
}

impl Math {
    fn lowered(self, by: f64) -> Self {
        let mut math = Math::default();
        math.put(self, 0.0, by);
        math
    }
}

/// A bracket drawn as a line, for contents that are taller than a letter.
fn tall(sign: char, above: f64, below: f64, size: f64) -> Math {
    let (top, bottom, height) = (-above, below, above + below);
    let line = thickness(size);
    // Letters have a little room around them, so lines need some as well.
    let bearing = 0.07 * size;
    let edge = bearing + line / 2.0;
    let (width, steps) = match sign {
        '(' | ')' => {
            let width = (0.12 * height).clamp(0.2 * size, 0.42 * size);
            let x = |share: f64| {
                if sign == '(' {
                    edge + share * width
                } else {
                    edge + (1.0 - share) * width
                }
            };
            let bend = 0.28 * height;
            (
                width,
                vec![
                    Step::Move(x(1.0), top),
                    Step::Curve([
                        x(-0.25),
                        top + bend,
                        x(-0.25),
                        bottom - bend,
                        x(1.0),
                        bottom,
                    ]),
                ],
            )
        }
        '|' => (0.0, vec![Step::Move(edge, top), Step::Line(edge, bottom)]),
        '‖' => {
            let second = edge + 0.16 * size;
            let lines = [edge, second].map(|x| [Step::Move(x, top), Step::Line(x, bottom)]);
            (0.16 * size, lines.concat())
        }
        '{' | '}' => {
            let width = 0.34 * size;
            let x = |share: f64| {
                if sign == '{' {
                    edge + share * width
                } else {
                    edge + (1.0 - share) * width
                }
            };
            let (middle, r) = ((top + bottom) / 2.0, 0.3 * size);
            (
                width,
                vec![
                    Step::Move(x(1.0), top),
                    Step::Curve([x(0.5), top, x(0.5), top + 0.1 * size, x(0.5), top + r]),
                    Step::Line(x(0.5), middle - r),
                    Step::Curve([x(0.5), middle - 0.1 * size, x(0.4), middle, x(0.0), middle]),
                    Step::Curve([
                        x(0.4),
                        middle,
                        x(0.5),
                        middle + 0.1 * size,
                        x(0.5),
                        middle + r,
                    ]),
                    Step::Line(x(0.5), bottom - r),
                    Step::Curve([x(0.5), bottom - 0.1 * size, x(0.5), bottom, x(1.0), bottom]),
                ],
            )
        }
        _ => {
            let width = 0.2 * size;
            let opens = matches!(sign, '[' | '⌊' | '⌈');
            let (back, tip) = if opens {
                (edge, edge + width)
            } else {
                (edge + width, edge)
            };
            let mut steps = vec![];
            if !matches!(sign, '⌊' | '⌋') {
                steps.extend([Step::Move(tip, top), Step::Line(back, top)]);
            } else {
                steps.push(Step::Move(back, top));
            }
            steps.push(Step::Line(back, bottom));
            if !matches!(sign, '⌈' | '⌉') {
                steps.push(Step::Line(tip, bottom));
            }
            (width, steps)
        }
    };
    let mut math = Math {
        width: width + line + 2.0 * bearing,
        above,
        below,
        parts: vec![],
    };
    math.stroke(steps, line);
    math
}

/// The leftmost and rightmost pieces of a product.
fn first(expr: &Expr) -> &Expr {
    match expr {
        Expr::Binary(Binary::Mul | Binary::Pow, a, _) => first(a),
        other => other,
    }
}
fn last(expr: &Expr) -> &Expr {
    match expr {
        Expr::Binary(Binary::Mul, _, b) => last(b),
        other => other,
    }
}
fn is_ratio(expr: &Expr) -> bool {
    matches!(first(expr), Expr::Binary(Binary::Div, a, b)
        if matches!((&**a, &**b), (Expr::Number(_), Expr::Number(_))))
}

/// The first coordinate that a formula mentions.
fn symbol(expr: &Expr) -> Option<&'static str> {
    COORDINATES
        .into_iter()
        .find(|name| expr.any(&mut |e| matches!(e, Expr::Name(n) if n == name)))
}
