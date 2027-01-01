//! Formulas and values back as syntax trees, for showing results.
use crate::{
    format::{self, Factor},
    graph::{Graph, Id, Node, Var},
    math::{One, Two},
    syntax::{Binary, Comparison, Expr, Unary},
    value::Value,
};

/// Longer results are not worth reading.
const LONGEST: usize = 160;
const MOST_ITEMS: usize = 12;

struct Printer<'g> {
    graph: &'g Graph,
    left: usize,
}

pub fn formula(graph: &Graph, id: Id) -> Option<Expr> {
    Printer {
        graph,
        left: LONGEST,
    }
    .expr(id)
}

pub fn value(graph: &Graph, value: &Value) -> Option<Expr> {
    let mut printer = Printer {
        graph,
        left: 4 * LONGEST,
    };
    printer.value(value)
}

/// A constant, written exactly when that is short.
pub fn constant(value: f64) -> Expr {
    let negative = value < 0.0;
    let size = value.abs();
    let wrap = |e: Expr| if negative { e.negative() } else { e };
    if size == std::f64::consts::E {
        return wrap(Expr::name("e"));
    }
    let Some(exact) = format::exact(size) else {
        return wrap(Expr::Number(size));
    };
    let factor = match exact.factor {
        Factor::None => None,
        Factor::Pi => Some(Expr::name("π")),
        Factor::Root(root) => Some(Expr::Call("sqrt".into(), vec![Expr::Number(root)])),
    };
    let above = match (factor, exact.above) {
        (None, above) => Expr::Number(above),
        (Some(factor), 1.0) => factor,
        (Some(factor), above) => Expr::binary(Binary::Mul, Expr::Number(above), factor),
    };
    wrap(if exact.below == 1.0 {
        above
    } else {
        Expr::binary(Binary::Div, above, Expr::Number(exact.below))
    })
}

/// a + b or a − b without nested parentheses or double signs.
fn added(a: Expr, b: Expr, minus: bool) -> Expr {
    match b {
        Expr::Unary(Unary::Neg, b) => added(a, *b, !minus),
        Expr::Binary(op @ (Binary::Add | Binary::Sub), b, c) => {
            let first = added(a, *b, minus);
            added(first, *c, minus != (op == Binary::Sub))
        }
        b => Expr::binary(if minus { Binary::Sub } else { Binary::Add }, a, b),
    }
}

fn multiplied(a: Expr, b: Expr) -> Expr {
    match (a, b) {
        (Expr::Unary(Unary::Neg, a), b) => multiplied(*a, b).negative(),
        (a, Expr::Unary(Unary::Neg, b)) => multiplied(a, *b).negative(),
        (a, Expr::Binary(Binary::Mul, b, c)) => {
            let first = multiplied(a, *b);
            multiplied(first, *c)
        }
        (a, b) => Expr::binary(Binary::Mul, a, b),
    }
}

impl Printer<'_> {
    fn value(&mut self, value: &Value) -> Option<Expr> {
        Some(match value {
            Value::Number(id) => self.expr(*id)?,
            Value::Point(ids) => Expr::Tuple(self.all(ids)?),
            Value::Vector(ids) => {
                Expr::Matrix(self.all(ids)?.into_iter().map(|e| vec![e]).collect())
            }
            Value::Matrix(m) => {
                let mut rows = vec![];
                for r in 0..m.rows {
                    rows.push(self.all(&m.row(r))?);
                }
                Expr::Matrix(rows)
            }
            Value::List(items) => {
                let mut shown = vec![];
                for item in items.iter().take(MOST_ITEMS) {
                    shown.push(self.value(item)?);
                }
                if items.len() > MOST_ITEMS {
                    shown.push(Expr::name("…"));
                }
                Expr::List(shown)
            }
            Value::Drawn(value, _) => self.value(value)?,
            Value::Equation(gap) => return self.equation(*gap),
            Value::Function(_) | Value::Nothing => return None,
        })
    }

    fn equation(&mut self, gap: Id) -> Option<Expr> {
        let (left, right) = match self.graph.node(gap) {
            Node::Two(Two::Sub, a, b) => (self.expr(a)?, self.expr(b)?),
            _ => (self.expr(gap)?, Expr::Number(0.0)),
        };
        Some(Expr::Compare(
            Box::new(left),
            vec![(Comparison::Equal, right)],
        ))
    }

    fn all(&mut self, ids: &[Id]) -> Option<Vec<Expr>> {
        ids.iter().map(|id| self.expr(*id)).collect()
    }

    fn expr(&mut self, id: Id) -> Option<Expr> {
        self.left = self.left.checked_sub(1)?;
        Some(match self.graph.node(id) {
            Node::Const(bits) => constant(f64::from_bits(bits)),
            Node::Var(var) => Expr::Name(var.name()),
            Node::One(op, a) => {
                let a = self.expr(a)?;
                self.function(op, a)
            }
            Node::Two(op, a, b) => {
                let (a, b) = (self.expr(a)?, self.expr(b)?);
                self.operation(op, a, b)
            }
            Node::If(condition, yes, no) => {
                let condition = self.expr(condition)?;
                let yes = Box::new(self.expr(yes)?);
                match self.graph.value(no) {
                    Some(value) if value.is_nan() => Expr::Where(yes, Box::new(condition)),
                    _ => match self.expr(no)? {
                        Expr::Cases(mut cases, otherwise) => {
                            cases.insert(0, (condition, *yes));
                            Expr::Cases(cases, otherwise)
                        }
                        other => Expr::Cases(vec![(condition, *yes)], Some(Box::new(other))),
                    },
                }
            }
            Node::Integral {
                body,
                var,
                from,
                to,
            } => self.ranged("integral", body, var, from, to)?,
            Node::Fold {
                product,
                body,
                var,
                from,
                to,
            } => self.ranged(if product { "product" } else { "sum" }, body, var, from, to)?,
        })
    }

    fn ranged(&mut self, name: &str, body: Id, var: Var, from: Id, to: Id) -> Option<Expr> {
        let parts = vec![
            self.expr(body)?,
            Expr::Name(var.name()),
            self.expr(from)?,
            self.expr(to)?,
        ];
        Some(Expr::Call(name.into(), parts))
    }

    fn function(&self, op: One, a: Expr) -> Expr {
        let name = match op {
            One::Neg => return a.negative(),
            One::Not => return Expr::Unary(Unary::Not, Box::new(a)),
            One::Abs => return Expr::Bars(Box::new(a)),
            One::Exp => return Expr::binary(Binary::Pow, Expr::name("e"), a),
            One::Sign => "sign",
            One::Sqrt => "sqrt",
            One::Cbrt => "cbrt",
            One::Ln => "ln",
            One::Log2 => "log2",
            One::Log10 => "log10",
            One::Sin => "sin",
            One::Cos => "cos",
            One::Tan => "tan",
            One::Asin => "asin",
            One::Acos => "acos",
            One::Atan => "atan",
            One::Sinh => "sinh",
            One::Cosh => "cosh",
            One::Tanh => "tanh",
            One::Asinh => "asinh",
            One::Acosh => "acosh",
            One::Atanh => "atanh",
            One::Floor => "floor",
            One::Ceil => "ceil",
            One::Round => "rint",
            One::Trunc => "trunc",
            One::Gamma => "gamma",
            One::LnGamma => "lngamma",
            One::Digamma => "digamma",
            One::Erf => "erf",
            One::IsNan => "isnan",
            One::IsInfinite => "isinf",
        };
        Expr::Call(name.into(), vec![a])
    }

    fn operation(&self, op: Two, a: Expr, b: Expr) -> Expr {
        let compare = |comparison, a, b| Expr::Compare(Box::new(a), vec![(comparison, b)]);
        let call = |name: &str, a, b| Expr::Call(name.into(), vec![a, b]);
        match op {
            Two::Add => added(a, b, false),
            Two::Sub => added(a, b, true),
            Two::Mul => multiplied(a, b),
            Two::Div => Expr::binary(Binary::Div, a, b),
            Two::Pow => Expr::binary(Binary::Pow, a, b),
            Two::Mod => Expr::binary(Binary::Mod, a, b),
            Two::Rem => call("fmod", a, b),
            Two::Min => call("min", a, b),
            Two::Max => call("max", a, b),
            Two::Atan2 => call("atan2", a, b),
            Two::Hypot => call("hypot", a, b),
            Two::Gcd => call("gcd", a, b),
            Two::Less => compare(Comparison::Less, a, b),
            Two::LessEqual => compare(Comparison::LessEqual, a, b),
            Two::Equal => compare(Comparison::Equal, a, b),
            Two::Unequal => compare(Comparison::Unequal, a, b),
            Two::And => Expr::binary(Binary::And, a, b),
            Two::Or => Expr::binary(Binary::Or, a, b),
        }
    }
}
