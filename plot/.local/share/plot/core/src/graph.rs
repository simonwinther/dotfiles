//! Scalar formulas as a shared graph. Equal parts are stored once and constants are
//! folded while building, so evaluating a formula with symbols also simplifies it.
use crate::{
    format,
    math::{self, One, Two},
    polynomial,
    program::{Machine, Program, stopped},
};
use std::{collections::HashMap, f64::consts::PI, sync::Arc};

#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub struct Id(u32);

/// A symbol whose value is known only while drawing.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub struct Var(pub u8);

impl Var {
    pub const X: Var = Var(0);
    pub const Y: Var = Var(1);
    pub const Z: Var = Var(2);
    pub const T: Var = Var(3);
    pub const U: Var = Var(4);
    pub const V: Var = Var(5);
    pub const THETA: Var = Var(6);
    pub const R: Var = Var(7);
    /// The first symbol that sums and integrals bind, one per nesting level.
    pub const BOUND: u8 = 16;
    pub const NAMED: [(Var, &'static str); 8] = [
        (Var::X, "x"),
        (Var::Y, "y"),
        (Var::Z, "z"),
        (Var::T, "t"),
        (Var::U, "u"),
        (Var::V, "v"),
        (Var::THETA, "θ"),
        (Var::R, "r"),
    ];

    pub fn named(name: &str) -> Option<Var> {
        let name = if name == "theta" { "θ" } else { name };
        Self::NAMED
            .iter()
            .find(|(_, n)| *n == name)
            .map(|(v, _)| *v)
    }
    pub fn name(self) -> String {
        Self::NAMED.iter().find(|(v, _)| *v == self).map_or_else(
            || ["k", "s", "j", "m", "n"][self.0 as usize % 5].into(),
            |(_, n)| (*n).into(),
        )
    }
    pub fn mask(self) -> u64 {
        1 << self.0
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Node {
    Const(u64),
    Var(Var),
    One(One, Id),
    Two(Two, Id, Id),
    If(Id, Id, Id),
    Integral {
        body: Id,
        var: Var,
        from: Id,
        to: Id,
    },
    Fold {
        product: bool,
        body: Id,
        var: Var,
        from: Id,
        to: Id,
    },
}

const MOST_NODES: usize = 200_000;
const MOST_EFFORT: usize = 4_000;
const MOST_SPLIT: usize = 400;
const MOST_TERMS: f64 = 1_000_000.0;
/// Whether a sum between these ends takes too long, or has no ends at all.
pub fn is_endless(from: f64, to: f64) -> bool {
    let terms = to - from;
    terms.is_nan() || terms >= MOST_TERMS
}

#[derive(Default)]
pub struct Graph {
    nodes: Vec<Node>,
    /// Which symbols each node depends on.
    free: Vec<u64>,
    index: HashMap<Node, Id>,
    /// Sums that were already split into terms.
    split: HashMap<Id, Vec<Term>>,
    /// How many more sums may be split before a formula stays as it is.
    effort: usize,
}

impl Graph {
    pub fn node(&self, id: Id) -> Node {
        self.nodes[id.0 as usize]
    }
    /// Too large to be worth continuing. Everything becomes undefined past this point.
    pub fn is_full(&self) -> bool {
        self.nodes.len() >= MOST_NODES
    }
    pub fn free(&self, id: Id) -> u64 {
        self.free[id.0 as usize]
    }
    pub fn depends(&self, id: Id, var: Var) -> bool {
        self.free(id) & var.mask() != 0
    }

    fn intern(&mut self, node: Node) -> Id {
        if let Some(id) = self.index.get(&node) {
            return *id;
        }
        let node = if self.is_full() {
            Node::Const(f64::NAN.to_bits())
        } else {
            node
        };
        let free = match node {
            Node::Const(_) => 0,
            Node::Var(var) => var.mask(),
            Node::One(_, a) => self.free(a),
            Node::Two(_, a, b) => self.free(a) | self.free(b),
            Node::If(a, b, c) => self.free(a) | self.free(b) | self.free(c),
            Node::Integral {
                body,
                var,
                from,
                to,
            }
            | Node::Fold {
                body,
                var,
                from,
                to,
                ..
            } => self.free(body) & !var.mask() | self.free(from) | self.free(to),
        };
        let id = Id(self.nodes.len() as u32);
        self.nodes.push(node);
        self.free.push(free);
        self.index.insert(node, id);
        id
    }

    pub fn constant(&mut self, value: f64) -> Id {
        // One zero and one undefined value keep equal formulas equal.
        let value = if value == 0.0 {
            0.0
        } else if value.is_nan() {
            f64::NAN
        } else {
            value
        };
        self.intern(Node::Const(value.to_bits()))
    }
    pub fn var(&mut self, var: Var) -> Id {
        self.intern(Node::Var(var))
    }
    pub fn value(&self, id: Id) -> Option<f64> {
        match self.node(id) {
            Node::Const(bits) => Some(f64::from_bits(bits)),
            _ => None,
        }
    }
    fn is(&self, id: Id, value: f64) -> bool {
        self.value(id) == Some(value)
    }

    pub fn one(&mut self, op: One, a: Id) -> Id {
        if let Some(a) = self.value(a) {
            let value = math::one(op, a);
            // sin(π) is 0 even though π itself is rounded.
            let noise = 1e-15 * a.abs().max(1.0);
            return self.constant(match op {
                One::Sin | One::Cos | One::Tan if value.abs() < noise => 0.0,
                One::Tan if value.abs() > 1.0 / noise => f64::NAN,
                _ => value,
            });
        }
        match (op, self.node(a)) {
            (One::Neg, Node::One(One::Neg, inner)) => inner,
            (One::Neg, Node::Two(Two::Sub, x, y)) => self.two(Two::Sub, y, x),
            (One::Abs, Node::One(One::Neg | One::Abs, inner)) => self.one(One::Abs, inner),
            (One::Cos, Node::One(One::Neg, inner)) => self.one(One::Cos, inner),
            _ => self.intern(Node::One(op, a)),
        }
    }

    pub fn two(&mut self, op: Two, a: Id, b: Id) -> Id {
        if let (Some(a), Some(b)) = (self.value(a), self.value(b)) {
            return self.constant(math::two(op, a, b));
        }
        let negated = |graph: &Self, id: Id| match graph.node(id) {
            Node::One(One::Neg, inner) => Some(inner),
            _ => None,
        };
        match op {
            Two::Add if self.is(a, 0.0) => return b,
            Two::Add | Two::Sub if self.is(b, 0.0) => return a,
            Two::Sub if self.is(a, 0.0) => return self.one(One::Neg, b),
            Two::Mul if self.is(a, 0.0) || self.is(b, 1.0) => return a,
            Two::Mul if self.is(b, 0.0) || self.is(a, 1.0) => return b,
            Two::Mul if self.is(a, -1.0) => return self.one(One::Neg, b),
            Two::Mul if self.is(b, -1.0) => return self.one(One::Neg, a),
            Two::Div if self.is(a, 0.0) || self.is(b, 1.0) => return a,
            Two::Div if self.is(b, -1.0) => return self.one(One::Neg, a),
            Two::Pow if self.is(b, 1.0) => return a,
            Two::Pow if self.is(b, 0.0) => return self.constant(1.0),
            Two::And if self.is(a, 0.0) || self.is(b, 0.0) => return self.constant(0.0),
            Two::Add | Two::Sub => {
                if let Some(inner) = negated(self, b) {
                    let op = if op == Two::Add { Two::Sub } else { Two::Add };
                    return self.two(op, a, inner);
                }
            }
            Two::Mul | Two::Div => match (negated(self, a), negated(self, b)) {
                (Some(a), Some(b)) => return self.two(op, a, b),
                (Some(inner), None) => {
                    let size = self.two(op, inner, b);
                    return self.one(One::Neg, size);
                }
                (None, Some(inner)) => {
                    let size = self.two(op, a, inner);
                    return self.one(One::Neg, size);
                }
                _ => {}
            },
            _ => {}
        }
        self.intern(Node::Two(op, a, b))
    }

    pub fn choose(&mut self, condition: Id, yes: Id, no: Id) -> Id {
        match self.value(condition) {
            Some(value) if value != 0.0 => yes,
            Some(_) => no,
            None if yes == no => yes,
            None => self.intern(Node::If(condition, yes, no)),
        }
    }

    pub fn integral(&mut self, body: Id, var: Var, from: Id, to: Id) -> Id {
        if self.is(body, 0.0) || from == to {
            return self.constant(0.0);
        }
        if !self.depends(body, var) {
            let width = self.two(Two::Sub, to, from);
            return self.two(Two::Mul, body, width);
        }
        if let (Some(a), Some(b)) = (self.value(from), self.value(to))
            && self.free(body) & !var.mask() == 0
        {
            let program = Program::new(self, &[body], &[var]);
            let total = Machine::new(Arc::new(program)).integral(vec![], a, b);
            return self.constant(total);
        }
        self.intern(Node::Integral {
            body,
            var,
            from,
            to,
        })
    }

    /// The sum or product of `body` while `var` counts from one bound to the other.
    pub fn fold(&mut self, product: bool, body: Id, var: Var, from: Id, to: Id) -> Id {
        if let (Some(a), Some(b)) = (self.value(from), self.value(to)) {
            if is_endless(a, b) {
                return self.constant(f64::NAN);
            }
            // Short sums stay readable and fast when written out.
            let terms = (b - a + 1e-9).floor() + 1.0;
            if terms <= 12.0 {
                let (op, start) = if product {
                    (Two::Mul, 1.0)
                } else {
                    (Two::Add, 0.0)
                };
                let mut total = self.constant(start);
                let mut memo = HashMap::new();
                for i in 0..terms.max(0.0) as u64 {
                    let k = self.constant(a + i as f64);
                    memo.clear();
                    let term = self.replace(body, var, k, &mut memo);
                    total = self.two(op, total, term);
                    if self.is_full() || stopped() {
                        break;
                    }
                }
                return total;
            }
            if self.free(body) & !var.mask() == 0 {
                let program = Program::new(self, &[body], &[var]);
                let total = Machine::new(Arc::new(program)).fold(product, &[], a, b);
                return self.constant(total);
            }
        }
        self.intern(Node::Fold {
            product,
            body,
            var,
            from,
            to,
        })
    }

    /// Put a formula in place of a symbol.
    pub fn substitute(&mut self, id: Id, var: Var, by: Id) -> Id {
        self.replace(id, var, by, &mut HashMap::new())
    }

    fn replace(&mut self, id: Id, var: Var, by: Id, memo: &mut HashMap<Id, Id>) -> Id {
        if !self.depends(id, var) {
            return id;
        }
        if let Some(done) = memo.get(&id) {
            return *done;
        }
        let new = match self.node(id) {
            Node::Var(_) => by,
            Node::Const(_) => id,
            Node::One(op, a) => {
                let a = self.replace(a, var, by, memo);
                self.one(op, a)
            }
            Node::Two(op, a, b) => {
                let a = self.replace(a, var, by, memo);
                let b = self.replace(b, var, by, memo);
                self.two(op, a, b)
            }
            Node::If(c, a, b) => {
                let c = self.replace(c, var, by, memo);
                let a = self.replace(a, var, by, memo);
                let b = self.replace(b, var, by, memo);
                self.choose(c, a, b)
            }
            Node::Integral {
                body,
                var: bound,
                from,
                to,
            } => {
                let body = if bound == var {
                    body
                } else {
                    self.replace(body, var, by, memo)
                };
                let from = self.replace(from, var, by, memo);
                let to = self.replace(to, var, by, memo);
                self.integral(body, bound, from, to)
            }
            Node::Fold {
                product,
                body,
                var: bound,
                from,
                to,
            } => {
                let body = if bound == var {
                    body
                } else {
                    self.replace(body, var, by, memo)
                };
                let from = self.replace(from, var, by, memo);
                let to = self.replace(to, var, by, memo);
                self.fold(product, body, bound, from, to)
            }
        };
        memo.insert(id, new);
        new
    }

    /// The symbolic derivative, in a form that is pleasant to read.
    pub fn derivative(&mut self, id: Id, var: Var) -> Result<Id, String> {
        let raw = self.slope(id, var, &mut HashMap::new())?;
        if self.is_full() {
            return Err("This derivative is too long to write out".into());
        }
        Ok(self.simplify(raw))
    }

    fn slope(&mut self, id: Id, var: Var, memo: &mut HashMap<Id, Id>) -> Result<Id, String> {
        if !self.depends(id, var) {
            return Ok(self.constant(0.0));
        }
        if let Some(done) = memo.get(&id) {
            return Ok(*done);
        }
        let zero = self.constant(0.0);
        let unit = self.constant(1.0);
        let slope = match self.node(id) {
            Node::Const(_) => zero,
            Node::Var(_) => unit,
            Node::One(op, a) => {
                let inner = self.slope(a, var, memo)?;
                self.outer_slope(op, id, a, inner)?
            }
            Node::Two(op, a, b) => {
                let da = self.slope(a, var, memo)?;
                let db = self.slope(b, var, memo)?;
                match op {
                    Two::Add | Two::Sub => self.two(op, da, db),
                    Two::Mul => {
                        let left = self.two(Two::Mul, da, b);
                        let right = self.two(Two::Mul, a, db);
                        self.two(Two::Add, left, right)
                    }
                    Two::Div => {
                        let left = self.two(Two::Mul, da, b);
                        let right = self.two(Two::Mul, a, db);
                        let two = self.constant(2.0);
                        if self.is(right, 0.0) {
                            self.two(Two::Div, da, b)
                        } else {
                            let above = self.two(Two::Sub, left, right);
                            let below = self.two(Two::Pow, b, two);
                            self.two(Two::Div, above, below)
                        }
                    }
                    Two::Pow => self.power_slope(id, (a, da), (b, db)),
                    Two::Mod | Two::Rem => {
                        let ratio = self.two(Two::Div, a, b);
                        let whole = self.one(
                            if op == Two::Mod {
                                One::Floor
                            } else {
                                One::Trunc
                            },
                            ratio,
                        );
                        let steps = self.two(Two::Mul, db, whole);
                        self.two(Two::Sub, da, steps)
                    }
                    Two::Min | Two::Max => {
                        let first = self.two(Two::Less, a, b);
                        if op == Two::Min {
                            self.choose(first, da, db)
                        } else {
                            self.choose(first, db, da)
                        }
                    }
                    Two::Atan2 => {
                        let two = self.constant(2.0);
                        let left = self.two(Two::Mul, b, da);
                        let right = self.two(Two::Mul, a, db);
                        let above = self.two(Two::Sub, left, right);
                        let aa = self.two(Two::Pow, a, two);
                        let bb = self.two(Two::Pow, b, two);
                        let below = self.two(Two::Add, aa, bb);
                        self.two(Two::Div, above, below)
                    }
                    Two::Hypot => {
                        let left = self.two(Two::Mul, a, da);
                        let right = self.two(Two::Mul, b, db);
                        let above = self.two(Two::Add, left, right);
                        self.two(Two::Div, above, id)
                    }
                    _ => zero,
                }
            }
            Node::If(condition, a, b) => {
                let da = self.slope(a, var, memo)?;
                let db = self.slope(b, var, memo)?;
                self.choose(condition, da, db)
            }
            Node::Integral {
                body,
                var: bound,
                from,
                to,
            } => {
                let mut total = zero;
                for (end, op) in [(to, Two::Add), (from, Two::Sub)] {
                    let slope = self.slope(end, var, memo)?;
                    let height = self.substitute(body, bound, end);
                    let part = self.two(Two::Mul, height, slope);
                    total = self.two(op, total, part);
                }
                let inner = self.slope(body, var, memo)?;
                let inside = self.integral(inner, bound, from, to);
                self.two(Two::Add, total, inside)
            }
            Node::Fold {
                product,
                body,
                var: bound,
                from,
                to,
            } => {
                if product || self.depends(from, var) || self.depends(to, var) {
                    return Err("This product or sum has no written derivative".into());
                }
                let inner = self.slope(body, var, memo)?;
                self.fold(false, inner, bound, from, to)
            }
        };
        memo.insert(id, slope);
        Ok(slope)
    }

    fn power_slope(&mut self, id: Id, (a, da): (Id, Id), (b, db): (Id, Id)) -> Id {
        if self.is(db, 0.0) {
            let unit = self.constant(1.0);
            let lower = self.two(Two::Sub, b, unit);
            let power = self.two(Two::Pow, a, lower);
            let scaled = self.two(Two::Mul, b, power);
            return self.two(Two::Mul, scaled, da);
        }
        let log = self.one(One::Ln, a);
        let growth = self.two(Two::Mul, db, log);
        let growth = if self.is(da, 0.0) {
            growth
        } else {
            let relative = self.two(Two::Div, da, a);
            let rest = self.two(Two::Mul, b, relative);
            self.two(Two::Add, growth, rest)
        };
        self.two(Two::Mul, id, growth)
    }

    /// The chain rule for a function of one formula.
    fn outer_slope(&mut self, op: One, id: Id, a: Id, inner: Id) -> Result<Id, String> {
        let unit = self.constant(1.0);
        let two = self.constant(2.0);
        let square = |graph: &mut Self, id: Id| {
            let two = graph.constant(2.0);
            graph.two(Two::Pow, id, two)
        };
        // Either a factor or a divisor of the inner slope.
        let (factor, divisor) = match op {
            One::Neg => return Ok(self.one(One::Neg, inner)),
            One::Abs => (Some(self.one(One::Sign, a)), None),
            One::Sqrt => (None, Some(self.two(Two::Mul, two, id))),
            One::Cbrt => {
                let three = self.constant(3.0);
                let below = square(self, id);
                (None, Some(self.two(Two::Mul, three, below)))
            }
            One::Exp => (Some(id), None),
            One::Ln => (None, Some(a)),
            One::Log2 | One::Log10 => {
                let base = self.constant(if op == One::Log2 {
                    math::LN2
                } else {
                    math::LN10
                });
                (None, Some(self.two(Two::Mul, base, a)))
            }
            One::Sin => (Some(self.one(One::Cos, a)), None),
            One::Cos => {
                let sine = self.one(One::Sin, a);
                (Some(self.one(One::Neg, sine)), None)
            }
            One::Tan => {
                let cosine = self.one(One::Cos, a);
                (None, Some(square(self, cosine)))
            }
            One::Asin | One::Acos => {
                let below = square(self, a);
                let below = self.two(Two::Sub, unit, below);
                let below = self.one(One::Sqrt, below);
                (
                    None,
                    Some(if op == One::Asin {
                        below
                    } else {
                        self.one(One::Neg, below)
                    }),
                )
            }
            One::Atan => {
                let below = square(self, a);
                (None, Some(self.two(Two::Add, below, unit)))
            }
            One::Sinh => (Some(self.one(One::Cosh, a)), None),
            One::Cosh => (Some(self.one(One::Sinh, a)), None),
            One::Tanh => {
                let cosine = self.one(One::Cosh, a);
                (None, Some(square(self, cosine)))
            }
            One::Asinh | One::Acosh => {
                let below = square(self, a);
                let sign = if op == One::Asinh { Two::Add } else { Two::Sub };
                let below = self.two(sign, below, unit);
                (None, Some(self.one(One::Sqrt, below)))
            }
            One::Atanh => {
                let below = square(self, a);
                (None, Some(self.two(Two::Sub, unit, below)))
            }
            One::Gamma => {
                let rate = self.one(One::Digamma, a);
                (Some(self.two(Two::Mul, id, rate)), None)
            }
            One::LnGamma => (Some(self.one(One::Digamma, a)), None),
            One::Erf => {
                let below = square(self, a);
                let below = self.one(One::Neg, below);
                let bell = self.one(One::Exp, below);
                let scale = self.constant(2.0 / PI.sqrt());
                (Some(self.two(Two::Mul, scale, bell)), None)
            }
            One::Digamma => return Err("The second derivative of gamma is not available".into()),
            One::Sign
            | One::Floor
            | One::Ceil
            | One::Round
            | One::Trunc
            | One::Not
            | One::IsNan
            | One::IsInfinite => {
                return Ok(self.constant(0.0));
            }
        };
        Ok(match (factor, divisor) {
            (Some(factor), _) => self.two(Two::Mul, factor, inner),
            (None, Some(divisor)) => self.two(Two::Div, inner, divisor),
            (None, None) => inner,
        })
    }

    /// Collect like terms and factors.
    pub fn simplify(&mut self, id: Id) -> Id {
        self.effort = MOST_EFFORT;
        let tidied = self.tidy(id, &mut HashMap::new());
        if self.effort == 0 || self.is_full() {
            id
        } else {
            tidied
        }
    }

    fn tidy(&mut self, id: Id, memo: &mut HashMap<Id, Id>) -> Id {
        if let Some(done) = memo.get(&id) {
            return *done;
        }
        let new = match self.node(id) {
            Node::Const(_) | Node::Var(_) => id,
            Node::One(One::Neg | One::Sqrt, _)
            | Node::Two(Two::Add | Two::Sub | Two::Mul | Two::Div | Two::Pow, ..) => {
                let node = self.node(id);
                let rebuilt = match node {
                    Node::One(op, a) => {
                        let a = self.tidy(a, memo);
                        self.one(op, a)
                    }
                    Node::Two(op, a, b) => {
                        let a = self.tidy(a, memo);
                        let b = self.tidy(b, memo);
                        self.two(op, a, b)
                    }
                    _ => id,
                };
                let mut terms = vec![];
                self.terms(rebuilt, 1.0, &mut terms);
                if let Some(expanded) = self.expand(&terms, SHORT)
                    && expanded.len() < terms.len()
                {
                    terms = expanded;
                }
                self.sum(terms)
            }
            Node::One(op, a) => {
                let a = self.tidy(a, memo);
                self.one(op, a)
            }
            Node::Two(op, a, b) => {
                let a = self.tidy(a, memo);
                let b = self.tidy(b, memo);
                self.two(op, a, b)
            }
            Node::If(c, a, b) => {
                let c = self.tidy(c, memo);
                let a = self.tidy(a, memo);
                let b = self.tidy(b, memo);
                self.choose(c, a, b)
            }
            Node::Integral {
                body,
                var,
                from,
                to,
            } => {
                let body = self.tidy(body, memo);
                self.integral(body, var, from, to)
            }
            Node::Fold {
                product,
                body,
                var,
                from,
                to,
            } => {
                let body = self.tidy(body, memo);
                self.fold(product, body, var, from, to)
            }
        };
        memo.insert(id, new);
        new
    }

    /// Split a sum into its terms: a number times powers of formulas.
    fn terms(&mut self, id: Id, scale: f64, out: &mut Vec<Term>) {
        for (factors, number) in self.split(id) {
            add_term(out, factors, scale * number);
        }
    }

    fn split(&mut self, id: Id) -> Vec<Term> {
        if let Some(known) = self.split.get(&id) {
            return known.clone();
        }
        if self.effort == 0 {
            return vec![(vec![(id, 1.0)], 1.0)];
        }
        self.effort -= 1;
        let mut out = vec![];
        match self.node(id) {
            Node::Two(op @ (Two::Add | Two::Sub), a, b) => {
                self.terms(a, 1.0, &mut out);
                self.terms(b, if op == Two::Add { 1.0 } else { -1.0 }, &mut out);
            }
            Node::One(One::Neg, a) => self.terms(a, -1.0, &mut out),
            _ => {
                let mut factors = vec![];
                let mut number = self.factors(id, 1.0, &mut factors);
                number *= self.pull_out(&mut factors);
                factors.retain(|(_, power)| *power != 0.0);
                match factors[..] {
                    [(sum, 1.0)] if self.is_sum(sum) => self.terms(sum, number, &mut out),
                    _ => {
                        factors.sort_by_key(|(base, _)| *base);
                        out.push((factors, number));
                    }
                }
            }
        }
        if out.len() > MOST_SPLIT {
            self.effort = 0;
        } else if self.effort > 0 {
            self.split.insert(id, out.clone());
        }
        out
    }

    /// Quotients that add up to a formula.
    pub fn quotients(&mut self, id: Id) -> Vec<(Id, Id)> {
        self.effort = MOST_EFFORT;
        let terms = self.split(id);
        let quotient = |(factors, number): Term| {
            let (above, mut below): (Factors, Factors) =
                factors.into_iter().partition(|(_, power)| *power > 0.0);
            below.iter_mut().for_each(|(_, power)| *power = -*power);
            (self.product(&above, number), self.product(&below, 1.0))
        };
        terms.into_iter().map(quotient).collect()
    }

    fn is_sum(&self, id: Id) -> bool {
        matches!(self.node(id), Node::Two(Two::Add | Two::Sub, ..))
    }

    /// Take what all terms of a sum share out of it, so that fractions cancel.
    fn pull_out(&mut self, factors: &mut Factors) -> f64 {
        let mut number = 1.0;
        for (sum, power) in factors.clone() {
            if !self.is_sum(sum) || !whole(power) {
                continue;
            }
            let mut terms = vec![];
            self.terms(sum, 1.0, &mut terms);
            let Some(((first, _), rest)) = terms.split_first() else {
                continue;
            };
            let shared: Factors = first
                .iter()
                .filter_map(|(base, power)| {
                    let least = rest.iter().try_fold(*power, |least, (f, _)| {
                        f.iter()
                            .find(|(other, _)| other == base)
                            .map(|(_, p)| least.min(*p))
                    })?;
                    (least > 0.0 && whole(least)).then_some((*base, least))
                })
                .collect();
            let mut scale = terms
                .iter()
                .map(|(_, n)| n.abs())
                .fold(0.0, |a, b| math::two(Two::Gcd, a, b));
            let divides = scale >= 1.0 && terms.iter().all(|(_, n)| whole(*n));
            if !divides {
                scale = 1.0;
            }
            if terms.iter().all(|(_, n)| *n < 0.0) {
                scale = -scale;
            }
            if shared.is_empty() && scale == 1.0 {
                continue;
            }
            let mut left = vec![];
            for (mut inner, n) in terms {
                for (base, least) in &shared {
                    push_factor(&mut inner, *base, -least);
                }
                inner.retain(|(_, power)| *power != 0.0);
                match inner[..] {
                    // What is left may join the other terms: x² + 1 + 2(1 − x²)
                    [(sum, 1.0)] if self.is_sum(sum) => self.terms(sum, n / scale, &mut left),
                    _ => add_term(&mut left, inner, n / scale),
                }
            }
            if let Some(expanded) = self.expand(&left, SHORT)
                && expanded.len() <= left.len() + 1
            {
                left = expanded;
            }
            let rest = self.sum(left);
            factors.retain(|(base, _)| *base != sum);
            push_factor(factors, rest, power);
            for (base, least) in shared {
                push_factor(factors, base, least * power);
            }
            number *= scale.powf(power);
        }
        number
    }

    /// Multiply out every product of sums.
    pub fn expanded(&mut self, id: Id) -> Id {
        self.effort = MOST_EFFORT;
        let mut terms = vec![];
        self.terms(id, 1.0, &mut terms);
        while let Some(longer) = self.expand(&terms, (24.0, 300)) {
            terms = longer;
        }
        self.sum(terms)
    }

    /// The factors of a polynomial whose coefficients are fractions.
    pub fn factored(&mut self, id: Id, var: Var) -> Option<Id> {
        let id = self.expanded(id);
        let x = self.var(var);
        let mut terms = vec![];
        self.terms(id, 1.0, &mut terms);
        let mut parts = vec![];
        for (factors, number) in terms {
            let degree = match factors[..] {
                [] => 0.0,
                [(base, power)] if base == x && whole(power) && (0.0..=60.0).contains(&power) => {
                    power
                }
                _ => return None,
            };
            let (above, below) = if whole(number) {
                (number, 1.0)
            } else {
                format::fraction(number)?
            };
            parts.push((degree as usize, above, below));
        }
        let below = parts.iter().fold(1.0, |all, (_, _, below)| {
            all * below / math::two(Two::Gcd, all, *below)
        });
        let mut polynomial = vec![0i128; parts.iter().map(|(degree, ..)| degree + 1).max()?];
        for (degree, above, own) in &parts {
            let at = polynomial.len() - 1 - degree;
            polynomial[at] = (above * below / own) as i128;
        }
        let shared = polynomial
            .iter()
            .fold(0.0, |all, c| math::two(Two::Gcd, all, *c as f64));
        let shared = if polynomial[0] < 0 { -shared } else { shared };
        if shared == 0.0 || shared.abs() > 9e15 {
            return None;
        }
        polynomial.iter_mut().for_each(|c| *c /= shared as i128);
        let mut total = self.constant(shared);
        for (factor, count) in polynomial::factors(polynomial) {
            let degree = factor.len() - 1;
            let terms = factor
                .into_iter()
                .enumerate()
                .map(|(at, c)| (vec![(x, (degree - at) as f64)], c as f64));
            let base = self.sum(terms.collect());
            let count = self.constant(f64::from(count));
            let part = self.two(Two::Pow, base, count);
            total = self.two(Two::Mul, total, part);
        }
        let below = self.constant(below);
        Some(self.two(Two::Div, total, below))
    }

    /// Multiply out products of sums up to a power, if any and if that stays short.
    fn expand(&mut self, terms: &[Term], (highest, longest): (f64, usize)) -> Option<Vec<Term>> {
        let mut out = vec![];
        let mut changed = false;
        for (factors, number) in terms {
            let (sums, rest): (Factors, Factors) = factors.iter().partition(|(base, power)| {
                self.is_sum(*base) && whole(*power) && (1.0..=highest).contains(power)
            });
            let mut products = vec![(rest, *number)];
            for (sum, power) in sums {
                let inner = self.split(sum);
                for _ in 0..power as u32 {
                    changed = true;
                    let mut next = vec![];
                    for (a, n) in &products {
                        for (b, m) in &inner {
                            let mut joined = a.clone();
                            b.iter()
                                .for_each(|(base, power)| push_factor(&mut joined, *base, *power));
                            joined.retain(|(_, power)| *power != 0.0);
                            joined.sort_by_key(|(base, _)| *base);
                            add_term(&mut next, joined, n * m);
                        }
                    }
                    products = next;
                    if products.len() > longest {
                        return None;
                    }
                }
            }
            for (factors, number) in products {
                add_term(&mut out, factors, number);
            }
        }
        out.retain(|(_, number)| *number != 0.0);
        changed.then_some(out)
    }

    fn factors(&self, id: Id, power: f64, out: &mut Factors) -> f64 {
        match self.node(id) {
            Node::Const(bits) => return f64::from_bits(bits).powf(power),
            Node::Two(Two::Mul, a, b) if whole(power) => {
                return self.factors(a, power, out) * self.factors(b, power, out);
            }
            Node::Two(Two::Div, a, b) if whole(power) => {
                return self.factors(a, power, out) * self.factors(b, -power, out);
            }
            Node::One(One::Neg, a) if whole(power) => {
                return (-1.0f64).powf(power) * self.factors(a, power, out);
            }
            Node::One(One::Sqrt, a) if whole(power) && !matches!(self.node(a), Node::Const(_)) => {
                push_factor(out, a, power / 2.0);
            }
            Node::Two(Two::Pow, a, b) if whole(power) => match self.value(b) {
                Some(b) if whole(b) => return self.factors(a, power * b, out),
                Some(b) if b == 0.5 || b == -0.5 => push_factor(out, a, power * b),
                _ => push_factor(out, id, power),
            },
            _ => push_factor(out, id, power),
        }
        1.0
    }

    /// A formula whose derivative is this one, for sums of common forms.
    pub fn antiderivative(&mut self, id: Id, var: Var) -> Option<Id> {
        self.effort = MOST_EFFORT;
        let mut terms = vec![];
        self.terms(id, 1.0, &mut terms);
        let mut total = self.constant(0.0);
        for (factors, number) in terms {
            let term = self.antiderivative_of_term(&factors, var, 0)?;
            let number = self.constant(number);
            let term = self.two(Two::Mul, number, term);
            total = self.two(Two::Add, total, term);
        }
        Some(self.simplify(total))
    }

    fn antiderivative_of_term(&mut self, factors: &Factors, var: Var, depth: usize) -> Option<Id> {
        let (moving, fixed): (Factors, Factors) = factors
            .iter()
            .partition(|(base, _)| self.depends(*base, var));
        let fixed = self.product(&fixed, 1.0);
        let x = self.var(var);
        let unit = self.constant(1.0);
        // The slope of a formula that is linear in the symbol.
        let slope = |graph: &mut Self, id: Id| {
            let slope = graph.derivative(id, var).ok()?;
            (!graph.depends(slope, var) && !graph.is(slope, 0.0)).then_some(slope)
        };
        let result = match moving[..] {
            [] => x,
            [(base, -1.0)] if let Some(a) = slope(self, base) => {
                let size = self.one(One::Abs, base);
                let log = self.one(One::Ln, size);
                self.two(Two::Div, log, a)
            }
            [(base, power)] if let Some(a) = slope(self, base) => {
                let next = self.constant(power + 1.0);
                let grown = self.two(Two::Pow, base, next);
                let below = self.two(Two::Mul, a, next);
                self.two(Two::Div, grown, below)
            }
            [(base, 1.0)] => match self.node(base) {
                Node::One(op @ (One::Sin | One::Cos | One::Exp), inner) => {
                    let a = slope(self, inner)?;
                    let whole = match op {
                        One::Sin => {
                            let cosine = self.one(One::Cos, inner);
                            self.one(One::Neg, cosine)
                        }
                        One::Cos => self.one(One::Sin, inner),
                        _ => base,
                    };
                    self.two(Two::Div, whole, a)
                }
                Node::Two(Two::Pow, a, power) if !self.depends(a, var) => {
                    let rate = slope(self, power)?;
                    let log = self.one(One::Ln, a);
                    let below = self.two(Two::Mul, rate, log);
                    self.two(Two::Div, base, below)
                }
                Node::One(One::Ln, inner) if inner == x => {
                    let part = self.two(Two::Mul, x, base);
                    self.two(Two::Sub, part, x)
                }
                _ => return None,
            },
            // By parts, until the power of the symbol is gone.
            [(a, n), (b, m)] if depth < 12 => {
                let (n, wave) = if a == x {
                    (n, (b, m))
                } else if b == x {
                    (m, (a, n))
                } else {
                    return None;
                };
                if !(n >= 1.0 && whole(n))
                    || !matches!(
                        self.node(wave.0),
                        Node::One(One::Sin | One::Cos | One::Exp, _)
                    )
                {
                    return None;
                }
                let inner = self.antiderivative_of_term(&vec![wave], var, depth)?;
                let exponent = self.constant(n);
                let power = self.two(Two::Pow, x, exponent);
                let first = self.two(Two::Mul, power, inner);
                let mut rest = vec![];
                let lower = self.product(&vec![(x, n - 1.0)], n);
                let product = self.two(Two::Mul, lower, inner);
                self.terms(product, 1.0, &mut rest);
                let mut second = self.constant(0.0);
                for (factors, number) in rest {
                    let part = self.antiderivative_of_term(&factors, var, depth + 1)?;
                    let number = self.constant(number);
                    let part = self.two(Two::Mul, number, part);
                    second = self.two(Two::Add, second, part);
                }
                self.two(Two::Sub, first, second)
            }
            _ => return None,
        };
        let result = self.two(Two::Mul, fixed, result);
        Some(self.two(Two::Mul, unit, result))
    }

    fn sum(&mut self, mut terms: Vec<Term>) -> Id {
        terms.retain(|(_, number)| *number != 0.0);
        // Highest powers first, as sums are usually written.
        let rank = |graph: &Self, factors: &Factors| {
            let degree: f64 = factors
                .iter()
                .filter(|(base, _)| matches!(graph.node(*base), Node::Var(_)))
                .map(|(_, power)| *power)
                .sum();
            let plain = factors
                .iter()
                .all(|(base, _)| matches!(graph.node(*base), Node::Var(_)));
            (!plain, -degree)
        };
        terms.sort_by(|a, b| {
            let (a, b) = (rank(self, &a.0), rank(self, &b.0));
            a.0.cmp(&b.0).then(a.1.total_cmp(&b.1))
        });
        // Begin with a positive term when there is one.
        if let Some(positive) = terms.iter().position(|(_, number)| *number > 0.0)
            && terms.first().is_some_and(|(_, number)| *number < 0.0)
            && terms.len() == 2
        {
            terms.swap(0, positive);
        }
        let mut total = self.constant(0.0);
        for (factors, number) in terms {
            let term = self.product(&factors, number.abs());
            let op = if number < 0.0 { Two::Sub } else { Two::Add };
            total = self.two(op, total, term);
        }
        total
    }

    fn product(&mut self, factors: &Factors, number: f64) -> Id {
        let mut ordered = factors.clone();
        ordered.sort_by_key(|(base, _)| match self.node(*base) {
            Node::Const(_) => (0, *base),
            Node::Var(_) => (1, *base),
            Node::Two(Two::Add | Two::Sub, ..) => (2, *base),
            Node::One(One::Exp, _) | Node::Two(Two::Pow, ..) => (3, *base),
            _ => (4, *base),
        });
        let unit = self.constant(1.0);
        let (mut above, mut below) = (unit, unit);
        for (base, power) in ordered {
            let size = power.abs();
            let whole_power = size.trunc();
            let mut part = unit;
            if whole_power >= 1.0 {
                let exponent = self.constant(whole_power);
                part = self.two(Two::Pow, base, exponent);
            }
            if size != whole_power {
                let root = self.one(One::Sqrt, base);
                part = self.two(Two::Mul, part, root);
            }
            if power > 0.0 {
                above = self.two(Two::Mul, above, part);
            } else {
                below = self.two(Two::Mul, below, part);
            }
        }
        // Keep small fractions exact instead of showing them as decimals.
        let (over, under) = if number != number.trunc() {
            format::fraction(number).unwrap_or((number, 1.0))
        } else {
            (number, 1.0)
        };
        let over = self.constant(over);
        let under = self.constant(under);
        let above = self.two(Two::Mul, over, above);
        let below = self.two(Two::Mul, under, below);
        self.two(Two::Div, above, below)
    }

    /// A formula that is positive exactly where a condition holds, and zero on its edge.
    pub fn margin(&mut self, id: Id) -> Id {
        match self.node(id) {
            Node::Two(Two::Less | Two::LessEqual, a, b) => self.two(Two::Sub, b, a),
            Node::Two(op @ (Two::And | Two::Or), a, b) => {
                let a = self.margin(a);
                let b = self.margin(b);
                self.two(if op == Two::And { Two::Min } else { Two::Max }, a, b)
            }
            Node::One(One::Not, a) => {
                let a = self.margin(a);
                self.one(One::Neg, a)
            }
            Node::Two(Two::Equal, a, b) => {
                let gap = self.two(Two::Sub, a, b);
                let gap = self.one(One::Abs, gap);
                self.one(One::Neg, gap)
            }
            _ => {
                let half = self.constant(0.5);
                self.two(Two::Sub, id, half)
            }
        }
    }

    /// Whether the formula is a condition, and if so, whether its edge is excluded.
    pub fn condition(&self, id: Id) -> Option<bool> {
        match self.node(id) {
            Node::Two(Two::Less, ..) => Some(true),
            Node::Two(Two::And | Two::Or, a, b) => {
                Some(self.condition(a).unwrap_or(true) && self.condition(b).unwrap_or(true))
            }
            Node::Two(op, ..) if op.is_condition() => Some(false),
            Node::One(One::Not, a) => self.condition(a).map(|strict| !strict),
            _ => None,
        }
    }

    /// Whether a periodic function of the symbol appears anywhere in the formula.
    pub fn is_wavy(&self, id: Id, var: Var) -> bool {
        self.depends(id, var)
            && match self.node(id) {
                Node::Const(_) | Node::Var(_) => false,
                Node::One(One::Sin | One::Cos | One::Tan, _) => true,
                Node::One(_, a) => self.is_wavy(a, var),
                Node::Two(_, a, b) => self.is_wavy(a, var) || self.is_wavy(b, var),
                Node::If(a, b, c) => [a, b, c].into_iter().any(|n| self.is_wavy(n, var)),
                Node::Integral { body, from, to, .. } | Node::Fold { body, from, to, .. } => {
                    [body, from, to].into_iter().any(|n| self.is_wavy(n, var))
                }
            }
    }
}

/// The highest power and the most terms that are multiplied out without being asked for.
const SHORT: (f64, usize) = (3.0, 24);
type Factors = Vec<(Id, f64)>;
/// A product of powers with its number.
type Term = (Factors, f64);

fn whole(power: f64) -> bool {
    power == power.trunc()
}

fn add_term(terms: &mut Vec<Term>, factors: Factors, number: f64) {
    match terms.iter_mut().find(|(f, _)| *f == factors) {
        Some((_, total)) => *total += number,
        None => terms.push((factors, number)),
    }
}

/// Join equal bases, unless that would hide where a root is undefined.
fn push_factor(out: &mut Factors, base: Id, power: f64) {
    match out.iter_mut().find(|(other, _)| *other == base) {
        Some((_, total)) if whole(*total) && whole(power) || !whole(*total + power) => {
            *total += power
        }
        _ => out.push((base, power)),
    }
}
