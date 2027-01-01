//! Evaluates syntax trees. Symbols such as x stay symbols, so the same rules
//! give the values of numbers and matrices and the formulas of curves and surfaces.
use crate::{
    format,
    functions::{self, Group, Run},
    graph::{Graph, Id, Node, Var},
    linalg::{Matrix, Real},
    math::{One, Two},
    motion, print,
    program::{Machine, Program},
    syntax::{self, Binary, Body, COORDINATES, Comparison, Expr, Statement, Unary},
    value::{Lambda, Value},
    write,
};
use std::{collections::HashMap, f64::consts, rc::Rc, sync::Arc};

pub type Outcome = Result<Value, String>;

const DEEPEST: usize = 500;
const LONGEST_LIST: usize = 2_000;

/// Whether a formula has a single = between its sides.
pub fn is_equation(expr: &Expr) -> bool {
    matches!(expr, Expr::Compare(_, chain) if matches!(chain[..], [(Comparison::Equal, _)]))
}
/// The letter in x′, y′ or z′ when one of them appears in a formula.
fn rate_within(expr: &Expr) -> Option<&str> {
    ["x", "y", "z"].into_iter().rfind(|name| {
        let of = |e: &Expr| matches!(e, Expr::Name(letter) if letter == name);
        expr.any(&mut |e| matches!(e, Expr::Prime(inner, _) if of(inner)))
    })
}

pub struct Eval<'a> {
    pub graph: Graph,
    lines: HashMap<&'a str, &'a Statement>,
    /// The named lines so far. `None` marks one that is being evaluated.
    named: HashMap<String, Option<Outcome>>,
    /// The formulas of functions in their own symbols.
    opened: HashMap<String, Option<Value>>,
    locals: Vec<(String, Value)>,
    bound: u8,
    depth: usize,
    /// Lines for letters that nothing defines, with the values that they have until then.
    pub missing: Vec<String>,
    /// The letters and right sides of lines like x′ = y.
    pub rates: Vec<(&'a str, &'a Expr)>,
    /// The letters of the equations that make one system with a line, axis by axis.
    pub system: Vec<String>,
    /// The number of entries of x while the right side of x′ = A x is read, and otherwise 0.
    pub moving: usize,
    /// The size of the identity I in the formula that is being evaluated, or 0 without a matrix.
    unit: usize,
    polar: bool,
    /// The visible part of each axis, for answers that cover what is in view.
    pub ranges: [(f64, f64); 3],
    pub follows_view: bool,
}

impl<'a> Eval<'a> {
    pub fn new(statements: impl Iterator<Item = &'a Statement>, ranges: [(f64, f64); 3]) -> Self {
        let (mut lines, mut rates) = (HashMap::new(), vec![]);
        for statement in statements {
            if let Some(name) = &statement.name {
                lines.entry(name.as_str()).or_insert(statement);
            } else if let Some((letter, right)) = motion::single(&statement.body)
                && !rates.iter().any(|(other, _)| *other == letter)
            {
                rates.push((letter, right));
            }
        }
        Self {
            graph: Graph::default(),
            lines,
            named: HashMap::new(),
            opened: HashMap::new(),
            locals: vec![],
            bound: 0,
            depth: 0,
            missing: vec![],
            rates,
            system: vec![],
            moving: 0,
            unit: 0,
            polar: false,
            ranges,
            follows_view: false,
        }
    }

    /// What a line stands for, before anything is known about how to draw it.
    pub fn statement(&mut self, statement: &Statement) -> Outcome {
        self.polar = statement.polar;
        if statement.name.is_none()
            && let Some(drawn) = motion::line(self, &statement.body)?
        {
            return Ok(drawn);
        }
        match (&statement.body, &statement.params) {
            (Body::Value(body), Some(params)) => Ok(Value::Function(Rc::new(Lambda::User {
                name: statement.name.clone().unwrap_or_default(),
                params: params.clone(),
                body: body.clone(),
            }))),
            (Body::Value(body), None) => {
                let value = self.whole(body)?;
                // As in GeoGebra, a lowercase name turns coordinates into a vector.
                Ok(match (value, &statement.name) {
                    (Value::Point(p), Some(name))
                        if name.starts_with(char::is_lowercase)
                            && matches!(body, Expr::Tuple(_)) =>
                    {
                        Value::Vector(p)
                    }
                    (value, _) => value,
                })
            }
            (Body::Equation(left, right), _) => {
                if let Some(letter) = rate_within(left).or(rate_within(right)) {
                    return Err(match letter {
                        "y" => "Write this equation as y′ = f(x, y)".into(),
                        _ => format!("Write this equation as {letter}′ = …"),
                    });
                }
                let (left, right) = (self.whole(left)?, self.whole(right)?);
                let gap = self.binary(Binary::Sub, left, right)?;
                Ok(Value::Equation(self.number(gap)?))
            }
            (Body::Note(_), _) => Ok(Value::Nothing),
        }
    }

    /// Whether a letter in x′ = … can move, unlike the name of a function or a matrix.
    pub fn is_moving(&mut self, letter: &str) -> bool {
        matches!(
            self.global(letter),
            None | Some(Err(_) | Ok(Value::Number(_) | Value::Vector(_) | Value::Point(_)))
        )
    }
    /// Whether a name is a letter that nothing gives a meaning.
    pub fn is_unknown(&mut self, name: &str) -> bool {
        let known = COORDINATES.contains(&name)
            || syntax::constant(name).is_some()
            || self.locals.iter().any(|(local, _)| local == name);
        syntax::is_letter(name) && !known && self.global(name).is_none()
    }

    pub fn global(&mut self, name: &str) -> Option<Outcome> {
        if let Some(known) = self.named.get(name) {
            return Some(match known {
                Some(done) => done.clone(),
                None => Err(format!("{name} depends on itself")),
            });
        }
        let statement = *self.lines.get(name)?;
        self.named.insert(name.into(), None);
        let missing = std::mem::take(&mut self.missing);
        let locals = std::mem::take(&mut self.locals);
        let (polar, moving) = (self.polar, std::mem::take(&mut self.moving));
        let outcome = self.statement(statement);
        (self.missing, self.locals) = (missing, locals);
        (self.polar, self.moving) = (polar, moving);
        self.named.insert(name.into(), Some(outcome.clone()));
        Some(outcome)
    }

    /// Run with more names in scope.
    pub fn with<T>(
        &mut self,
        names: impl IntoIterator<Item = (String, Value)>,
        run: impl FnOnce(&mut Self) -> T,
    ) -> T {
        let depth = self.locals.len();
        self.locals.extend(names);
        let result = run(self);
        self.locals.truncate(depth);
        result
    }

    /// A fresh symbol for a sum or integral.
    pub fn bind<T>(
        &mut self,
        run: impl FnOnce(&mut Self, Var) -> Result<T, String>,
    ) -> Result<T, String> {
        if self.bound > 40 {
            return Err("Too many nested sums or integrals".into());
        }
        let var = Var(Var::BOUND + self.bound);
        self.bound += 1;
        let result = run(self, var);
        self.bound -= 1;
        result
    }

    pub fn eval(&mut self, expr: &Expr) -> Outcome {
        if self.depth >= DEEPEST {
            return Err("This definition refers to itself without end".into());
        }
        if self.graph.is_full() {
            return Err("This formula is too large".into());
        }
        self.depth += 1;
        let outcome = self.walk(expr);
        self.depth -= 1;
        outcome
    }

    fn walk(&mut self, expr: &Expr) -> Outcome {
        match expr {
            Expr::Number(value) => Ok(Value::Number(self.graph.constant(*value))),
            Expr::Name(name) => self.name(name),
            Expr::Unary(op, inner) => {
                let value = self.eval(inner)?;
                self.each(value, &mut |g, a| match op {
                    Unary::Neg => g.one(One::Neg, a),
                    Unary::Not => g.one(One::Not, a),
                    Unary::Factorial => {
                        let unit = g.constant(1.0);
                        let above = g.two(Two::Add, a, unit);
                        g.one(One::Gamma, above)
                    }
                    Unary::Percent => {
                        let scale = g.constant(100.0);
                        g.two(Two::Div, a, scale)
                    }
                    Unary::Degrees => {
                        let scale = g.constant(consts::PI / 180.0);
                        g.two(Two::Mul, a, scale)
                    }
                })
            }
            Expr::Binary(Binary::Pow, base, power) if matches!(&**power, Expr::Name(n) if n == "T") =>
            {
                let base = self.eval(base)?;
                if !self.lines.contains_key("T")
                    && matches!(
                        self.plain(base.clone())?,
                        Value::Matrix(_) | Value::Vector(_)
                    )
                {
                    return self.transposed(base);
                }
                let power = self.eval(power)?;
                self.binary(Binary::Pow, base, power)
            }
            Expr::Binary(op, a, b) => {
                let (mut left, mut right) = (self.eval(a)?, self.eval(b)?);
                if self.moving > 0 && matches!(op, Binary::Add | Binary::Sub) {
                    left = self.matched(a, left, &right);
                    right = self.matched(b, right, &left);
                }
                self.binary(*op, left, right)
            }
            Expr::Compare(first, chain) => {
                let mut left = self.eval(first)?;
                let mut all = None;
                for (comparison, right) in chain {
                    let right = self.eval(right)?;
                    let part = self.compare(*comparison, left, right.clone())?;
                    all = Some(match all {
                        None => part,
                        Some(all) => self.zip(all, part, &mut |g, a, b| g.two(Two::And, a, b))?,
                    });
                    left = right;
                }
                all.ok_or_else(|| "A comparison needs two sides".into())
            }
            Expr::Call(name, args) => self.call(name, args),
            Expr::Prime(inner, count) => {
                let value = self.eval(inner)?;
                match value.bare() {
                    value @ (Value::Matrix(_) | Value::Vector(_)) if count % 2 == 1 => {
                        self.transposed(value)
                    }
                    value @ (Value::Matrix(_) | Value::Vector(_)) => Ok(value),
                    value => self.derived(value, *count),
                }
            }
            Expr::Apply(formula, args) => {
                let formula = self.eval(formula)?.bare();
                let args = args
                    .iter()
                    .map(|a| self.eval(a).map(Value::bare))
                    .collect::<Result<Vec<_>, _>>()?;
                self.insert(formula, args)
            }
            Expr::Tuple(items) => {
                let numbers = items
                    .iter()
                    .map(|item| {
                        let value = self.eval(item)?;
                        self.number(value)
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(Value::Point(numbers))
            }
            Expr::Matrix(rows) => self.matrix_of(rows),
            Expr::List(items) => {
                let mut all = vec![];
                for item in items {
                    let value = if is_equation(item) {
                        self.relation(item)?
                    } else {
                        self.eval(item)?
                    };
                    match (item, value) {
                        // {0, 2..5} is one list.
                        (Expr::Range(..), Value::List(numbers)) => all.extend(numbers),
                        (_, value) => all.push(value),
                    }
                }
                Ok(Value::List(all))
            }
            Expr::Bars(inner) | Expr::Norm(inner) => {
                let value = self.eval(inner)?;
                match self.plain(value)? {
                    Value::Vector(v) | Value::Point(v) => Ok(Value::Number(self.length(&v))),
                    Value::Matrix(m) if m.is_square() && matches!(expr, Expr::Bars(_)) => {
                        Ok(Value::Number(self.determinant(&m)?))
                    }
                    Value::Matrix(m) => Ok(Value::Number(self.length(&m.data))),
                    value => self.each(value, &mut |g, a| g.one(One::Abs, a)),
                }
            }
            Expr::Cases(cases, otherwise) => self.cases(cases, otherwise.as_deref()),
            Expr::Where(inner, condition) => {
                let value = self.eval(inner)?;
                let condition = self.eval(condition)?;
                let condition = self.number(condition)?;
                let value = self.plain(value)?;
                self.each(value, &mut |g, a| {
                    let hidden = g.constant(f64::NAN);
                    g.choose(condition, a, hidden)
                })
            }
            Expr::Index(base, args) => {
                let base = self.eval(base)?;
                self.index(base, args)
            }
            Expr::Range(from, to) => {
                let (from, to) = (self.real(from)?, self.real(to)?);
                let steps = ((to - from).abs() + 1e-9).floor();
                if steps.is_nan() || steps >= LONGEST_LIST as f64 {
                    return Err(format!("A list can have at most {LONGEST_LIST} items"));
                }
                let step = if to < from { -1.0 } else { 1.0 };
                Ok(Value::List(
                    (0..=steps as usize)
                        .map(|i| Value::Number(self.graph.constant(from + step * i as f64)))
                        .collect(),
                ))
            }
        }
    }

    fn name(&mut self, name: &str) -> Outcome {
        if let Some((_, value)) = self.locals.iter().rev().find(|(n, _)| n == name) {
            return Ok(value.clone());
        }
        if let Some(outcome) = self.global(name) {
            return outcome.map_err(|e| {
                // Point at the line with the problem instead of repeating it everywhere.
                if e.contains("depends on itself") || e.ends_with("has a problem") {
                    e
                } else {
                    format!("{name} has a problem")
                }
            });
        }
        if COORDINATES.contains(&name) && (name != "r" || self.polar) {
            let var = Var::named(name).ok_or("Unknown coordinate")?;
            return Ok(Value::Number(self.graph.var(var)));
        }
        if let Some(value) = syntax::constant(name) {
            return Ok(Value::Number(self.graph.constant(value)));
        }
        if let Some(function) = functions::find(name) {
            return Ok(Value::Function(Rc::new(Lambda::Builtin(function))));
        }
        if syntax::is_letter(name) {
            return Ok(self.default(name));
        }
        Err(format!("Unknown name {name}"))
    }

    /// Stand in for a letter that has no value yet.
    pub fn default(&mut self, name: &str) -> Value {
        if name == "I" && self.moving == 0 && self.unit > 0 {
            return self.constant_matrix(&Real::identity(self.unit));
        }
        if self.moving == 0 || !name.starts_with(char::is_uppercase) {
            self.ask(name, "1");
            return Value::Number(self.graph.constant(1.0));
        }
        // A capital in x′ = A x is a matrix: the identity I, or else a quarter turn.
        let mut matrix = Real::identity(self.moving);
        if name != "I" {
            matrix.data.fill(0.0);
            (matrix.data[1], matrix.data[self.moving]) = (1.0, -1.0);
        }
        let value = self.constant_matrix(&matrix);
        let text = print::value(&self.graph, &value).map(|value| write::plain(&value));
        self.ask(name, &text.unwrap_or_default());
        value
    }
    /// Stand in for a letter that must be a point or a vector.
    pub fn stand_in(&mut self, name: &str, values: &[f64]) -> Value {
        let texts: Vec<_> = values.iter().map(|v| format::plain(*v, 10)).collect();
        self.ask(name, &format!("({})", texts.join(", ")));
        Value::Vector(self.constants(values))
    }
    fn ask(&mut self, name: &str, value: &str) {
        let line = format!("{name} = {value}");
        if !self.missing.contains(&line) {
            self.missing.push(line);
        }
    }
    /// The b in x′ = A x + b is a vector, also while it has no value.
    fn matched(&mut self, expr: &Expr, value: Value, other: &Value) -> Value {
        let (Expr::Name(name), Value::Vector(v)) = (expr, other) else {
            return value;
        };
        let number = format!("{name} = 1");
        let Some(at) = self.missing.iter().position(|line| *line == number) else {
            return value;
        };
        self.missing.remove(at);
        self.stand_in(name, &vec![1.0; v.len()])
    }

    pub fn call(&mut self, name: &str, args: &[Expr]) -> Outcome {
        let local = self
            .locals
            .iter()
            .rev()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.clone());
        let own = match local {
            Some(value) => Some(value),
            None => self.global(name).transpose().map_err(|e| {
                if e.contains("depends on itself") {
                    e
                } else {
                    format!("{name} has a problem")
                }
            })?,
        };
        if let Some(value) = own {
            let args = args
                .iter()
                .map(|a| self.eval(a))
                .collect::<Result<Vec<_>, _>>()?;
            return self.apply(value, args);
        }
        if let Some(base) = name.strip_prefix("log_") {
            let base = Expr::Name(base.into());
            let base = match base {
                Expr::Name(digits) => digits.parse().map_or(Expr::Name(digits), Expr::Number),
                other => other,
            };
            let args: Vec<_> = [base].into_iter().chain(args.iter().cloned()).collect();
            return self.call("log", &args);
        }
        let function = functions::find(name).ok_or_else(|| format!("Unknown function {name}"))?;
        let count = |wanted: usize| {
            if args.len() == wanted {
                Ok(())
            } else {
                Err(format!("Write {}", function.usage))
            }
        };
        match function.run {
            Run::One(op) => {
                count(1)?;
                let value = self.eval(&args[0])?;
                self.each(value, &mut |g, a| g.one(op, a))
            }
            Run::Map(run) => {
                count(1)?;
                let value = self.eval(&args[0])?;
                self.each(value, &mut |g, a| run(g, a))
            }
            Run::Two(op) => {
                count(2)?;
                let a = self.eval(&args[0])?;
                let b = self.eval(&args[1])?;
                self.zip(a, b, &mut |g, a, b| g.two(op, a, b))
            }
            Run::Any(run) => run(self, args),
        }
    }

    pub fn apply(&mut self, function: Value, args: Vec<Value>) -> Outcome {
        match function {
            Value::Function(lambda) => match &*lambda {
                Lambda::User { name, params, body } => {
                    let args = spread(args, params.len());
                    if args.len() != params.len() {
                        return Err(format!("Write {name}({})", params.join(", ")));
                    }
                    let height = self.height(&lambda, &args);
                    let result = self.run(params, body, args);
                    // What is drawn along with a value belongs to it only if both agree.
                    match (height, &result) {
                        (Some(height), Ok(value)) if self.agree(&height, value) => result,
                        (Some(height), _) => Ok(height),
                        (None, _) => result,
                    }
                }
                Lambda::Builtin(function) => {
                    let mut result = Err(format!("Write {}", function.usage));
                    let names: Vec<_> = (0..args.len()).map(|i| format!(" {i}")).collect();
                    let exprs: Vec<_> = names.iter().map(|n| Expr::Name(n.clone())).collect();
                    let depth = self.locals.len();
                    self.locals.extend(names.into_iter().zip(args));
                    if function.is_plain() || exprs.len() > 1 {
                        result = self.call(function.names[0], &exprs);
                    }
                    self.locals.truncate(depth);
                    result
                }
                Lambda::Derived { params, body } => {
                    let args = spread(args, params.len());
                    self.fill(body.clone(), params, args)
                }
            },
            Value::Drawn(value, _) => self.apply(*value, args),
            value => {
                let free = value.free(&self.graph);
                let params: Vec<_> = Var::NAMED
                    .iter()
                    .map(|(v, _)| *v)
                    .filter(|v| free & v.mask() != 0)
                    .collect();
                if params.is_empty() && args.len() == 1 {
                    // A number before parentheses multiplies.
                    let arg = args.into_iter().next().ok_or("Write a value")?;
                    return self.binary(Binary::Mul, value, arg);
                }
                let args = spread(args, params.len());
                self.fill(value, &params, args)
            }
        }
    }

    /// The symbols that parameters keep while a formula is worked out, or nothing when it does
    /// not need them. Calculus does: with f(x) = diff(x^3), f(2) is not the derivative of 2^3.
    fn kept(&mut self, params: &[String], body: &Expr) -> Option<Vec<Option<Var>>> {
        let own: Vec<_> = params.iter().map(|param| Var::named(param)).collect();
        let others = natural(params);
        let (mut needs_symbols, mut is_free) = (false, own.iter().all(Option::is_none));
        body.any(&mut |e| {
            match e {
                Expr::Call(name, _) => {
                    needs_symbols |= functions::find(name)
                        .is_some_and(|f| matches!(f.group, Group::Calculus | Group::Data));
                }
                Expr::Name(name) if !params.contains(name) => {
                    let has_symbols = match self.global(name) {
                        Some(Ok(Value::Function(_))) => true,
                        Some(Ok(value)) => value.free(&self.graph) != 0,
                        _ => false,
                    };
                    let is_taken = Var::named(name).is_some_and(|var| others.contains(&var));
                    needs_symbols |= has_symbols;
                    is_free &= !has_symbols && !is_taken;
                }
                _ => {}
            }
            false
        });
        // In f(a) = diff(a^2) the parameter may be any symbol, but not in f(a) = a diff(x^2).
        let vars = if is_free {
            others.into_iter().map(Some).collect()
        } else {
            own
        };
        needs_symbols.then_some(vars)
    }

    /// The height of a function's graph, when its formula needs symbols before their values.
    fn height(&mut self, lambda: &Rc<Lambda>, args: &[Value]) -> Option<Value> {
        let Lambda::User { name, params, body } = &**lambda else {
            return None;
        };
        let is_number = |value: &Value| matches!(value, Value::Number(_));
        let (mut symbols, mut values, mut scope) = (vec![], vec![], args.to_vec());
        for (arg, var) in scope.iter_mut().zip(self.kept(params, body)?) {
            let Some(var) = var else { continue };
            let fits = match &*arg {
                Value::List(items) => items.iter().all(is_number),
                Value::Drawn(value, _) => is_number(value),
                value => is_number(value),
            };
            if !fits || symbols.contains(&var) {
                return None;
            }
            symbols.push(var);
            values.push(std::mem::replace(arg, Value::Number(self.graph.var(var))));
        }
        let is_symbol = |(value, var): (&Value, &Var)| match value {
            Value::Number(id) => self.graph.node(*id) == Node::Var(*var),
            _ => false,
        };
        if values.iter().zip(&symbols).all(is_symbol) {
            return None;
        }
        let is_whole = symbols.len() == params.len();
        let formula = match self.opened.get(name).filter(|_| is_whole) {
            Some(formula) => formula.clone(),
            None => {
                let formula = self.run(params, body, scope).ok();
                self.opened.insert(name.clone(), formula.clone());
                formula
            }
        };
        match formula?.bare() {
            Value::Function(same) => self.apply(Value::Function(same), args.to_vec()).ok(),
            formula => self.fill(formula, &symbols, values).ok(),
        }
    }

    /// The value of a formula in which every parameter has a value.
    fn run(&mut self, params: &[String], body: &Expr, args: Vec<Value>) -> Outcome {
        let scope = params.iter().cloned().zip(args).collect();
        let outer = std::mem::replace(&mut self.locals, scope);
        let result = self.whole(body);
        self.locals = outer;
        result
    }

    /// Evaluate a whole formula, in which I is the identity that fits its first square matrix.
    fn whole(&mut self, body: &Expr) -> Outcome {
        let mut size = 0;
        if body.any(&mut |e| matches!(e, Expr::Name(name) if name == "I")) {
            body.any(&mut |e| {
                size = match e {
                    Expr::Matrix(rows) if rows.iter().all(|row| row.len() == rows.len()) => {
                        rows.len()
                    }
                    Expr::Name(name) => {
                        let local = self.locals.iter().rev().find(|(n, _)| n == name);
                        let local = local.map(|(_, value)| value.clone());
                        match local.or_else(|| self.global(name)?.ok()).map(Value::bare) {
                            Some(Value::Matrix(m)) if m.rows == m.cols => m.rows,
                            _ => 0,
                        }
                    }
                    _ => 0,
                };
                size > 0
            });
        }
        let outer = std::mem::replace(&mut self.unit, size);
        let result = self.eval(body);
        self.unit = outer;
        result
    }

    /// Whether two values are the same, judged by a few places when their formulas differ.
    fn agree(&self, a: &Value, b: &Value) -> bool {
        const PLACES: [f64; 5] = [0.37, -1.21, 2.63, 0.71, 1.94];
        let same = |(&a, &b): (&Id, &Id)| {
            if a == b {
                return true;
            }
            let free = self.graph.free(a) | self.graph.free(b);
            let named = Var::NAMED.iter().map(|(var, _)| *var);
            let vars: Vec<_> = named.filter(|var| var.mask() & free != 0).collect();
            let [mut a, mut b] =
                [a, b].map(|id| Machine::new(Arc::new(Program::new(&self.graph, &[id], &vars))));
            (0..PLACES.len()).all(|i| {
                let at: Vec<_> = (0..vars.len()).map(|k| PLACES[(i + 2 * k) % 5]).collect();
                let (a, b) = (a.at(&at), b.at(&at));
                a.is_nan() && b.is_nan() || (a - b).abs() <= 1e-9 * a.abs().max(b.abs()).max(1e-9)
            })
        };
        let (a, b) = (a.numbers(), b.numbers());
        a.len() == b.len() && a.iter().zip(&b).all(same)
    }

    /// Put arguments in place of symbols.
    /// Put values into a formula that calculus has found, as in grad(f)(1, 2).
    fn insert(&mut self, formula: Value, args: Vec<Value>) -> Outcome {
        if let Value::Function(_) = formula {
            return self.apply(formula, args);
        }
        let count = match &args[..] {
            [Value::Point(ids) | Value::Vector(ids)] => ids.len(),
            args => args.len(),
        };
        let free = formula.free(&self.graph);
        let covered = |params: &[Var]| params.iter().fold(0, |mask, var| mask | var.mask());
        let mut params: Vec<Var> = Var::NAMED.iter().map(|(var, _)| *var).collect();
        params.retain(|var| free & var.mask() != 0);
        // Symbols that vanished still count: the gradient of 3x + y² takes two values.
        let all = [Var::X, Var::Y, Var::Z];
        if let Some(all) = all.get(..count)
            && params.len() < count
            && free & !covered(all) == 0
        {
            params = all.to_vec();
        }
        let args = spread(args, params.len());
        self.fill(formula, &params, args)
    }

    fn fill(&mut self, body: Value, params: &[Var], args: Vec<Value>) -> Outcome {
        if params.len() != args.len() {
            return Err(format!(
                "This function takes {} value{}",
                params.len(),
                if params.len() == 1 { "" } else { "s" }
            ));
        }
        if let [Value::List(items)] = &args[..] {
            let items = items
                .iter()
                .map(|item| self.fill(body.clone(), params, vec![item.clone()]));
            return items.collect::<Result<Vec<_>, _>>().map(Value::List);
        }
        let args = args
            .into_iter()
            .map(|a| self.number(a))
            .collect::<Result<Vec<_>, _>>()?;
        // Go through fresh symbols, since an argument may itself contain a parameter.
        let mut body = body;
        for (stage, count) in [(0, params.len()), (1, params.len())] {
            for i in 0..count {
                let fresh = Var(56 + i as u8);
                let (from, to) = if stage == 0 {
                    (params[i], self.graph.var(fresh))
                } else {
                    (fresh, args[i])
                };
                let graph = &mut self.graph;
                body = body.map(&mut |id| graph.substitute(id, from, to));
            }
        }
        Ok(body)
    }

    /// The derivative of a function, by its first parameter.
    fn derived(&mut self, value: Value, count: u32) -> Outcome {
        let (body, var) = self.formula_of(value)?;
        let mut body = body;
        for _ in 0..count.min(20) {
            let mut problem = None;
            let graph = &mut self.graph;
            body = body.map(&mut |id| {
                graph.derivative(id, var).unwrap_or_else(|e| {
                    problem = Some(e);
                    id
                })
            });
            if let Some(problem) = problem {
                return Err(problem);
            }
        }
        Ok(Value::Function(Rc::new(Lambda::Derived {
            params: vec![var],
            body,
        })))
    }

    /// A value that may depend on one symbol, together with that symbol.
    pub fn formula_of(&mut self, value: Value) -> Result<(Value, Var), String> {
        let value = self.plain(value)?;
        let free = value.free(&self.graph);
        let used: Vec<_> = Var::NAMED
            .iter()
            .map(|(v, _)| *v)
            .filter(|v| free & v.mask() != 0)
            .collect();
        let var = if used.contains(&Var::X) || used.is_empty() {
            Var::X
        } else {
            used[0]
        };
        Ok((value, var))
    }

    /// A curve given as an argument, where y = 2 is an equation instead of a comparison.
    pub fn relation(&mut self, expr: &Expr) -> Outcome {
        match expr {
            Expr::Compare(left, chain) if matches!(chain[..], [(Comparison::Equal, _)]) => {
                let (left, right) = (self.numeric(left)?, self.numeric(&chain[0].1)?);
                Ok(Value::Equation(self.graph.two(Two::Sub, left, right)))
            }
            _ => Ok(self.eval(expr)?.bare()),
        }
    }

    /// A number that may depend on one symbol.
    pub fn formula(&mut self, expr: &Expr) -> Result<(Id, Var), String> {
        let value = match self.relation(expr)? {
            Value::Equation(gap) => match self.explicit(gap) {
                Some(f) => Value::Number(f),
                None => return Err("This needs a function of x".into()),
            },
            other => other,
        };
        let (value, var) = self.formula_of(value)?;
        Ok((self.number(value)?, var))
    }

    /// The formula f when an equation says y = f(x).
    pub fn explicit(&mut self, gap: Id) -> Option<Id> {
        self.isolated(gap, Var::Y)
    }

    /// What a symbol equals, when an equation holds it only in a simple place.
    pub fn isolated(&mut self, gap: Id, var: Var) -> Option<Id> {
        // y = f(x) {y < 3} asks about the height, which is f(x) itself.
        if let Node::Two(Two::Sub, left, right) = self.graph.node(gap)
            && self.graph.node(left) == Node::Var(var)
            && let Node::If(condition, inner, hidden) = self.graph.node(right)
            && !self.graph.depends(inner, var)
            && self.graph.value(hidden).is_some_and(f64::is_nan)
        {
            let condition = self.graph.substitute(condition, var, inner);
            return Some(self.graph.choose(condition, inner, hidden));
        }
        let (scale, rest) = self.linear(gap, var)?;
        let scale = self.graph.value(scale).filter(|s| *s != 0.0)?;
        let scale = self.graph.constant(-scale);
        Some(self.graph.two(Two::Div, rest, scale))
    }

    /// Write a formula as scale · symbol + rest, if the symbol appears only that way.
    fn linear(&mut self, id: Id, var: Var) -> Option<(Id, Id)> {
        let zero = self.graph.constant(0.0);
        if !self.graph.depends(id, var) {
            return Some((zero, id));
        }
        match self.graph.node(id) {
            Node::Var(_) => Some((self.graph.constant(1.0), zero)),
            Node::One(One::Neg, a) => {
                let (scale, rest) = self.linear(a, var)?;
                Some((
                    self.graph.one(One::Neg, scale),
                    self.graph.one(One::Neg, rest),
                ))
            }
            Node::Two(op @ (Two::Add | Two::Sub), a, b) => {
                let (a, b) = (self.linear(a, var)?, self.linear(b, var)?);
                Some((self.graph.two(op, a.0, b.0), self.graph.two(op, a.1, b.1)))
            }
            Node::Two(op @ (Two::Mul | Two::Div), a, b) => {
                let (inner, by, swapped) = if !self.graph.depends(b, var) {
                    (a, b, false)
                } else if op == Two::Mul && !self.graph.depends(a, var) {
                    (b, a, true)
                } else {
                    return None;
                };
                let (scale, rest) = self.linear(inner, var)?;
                let mut part = |id| {
                    if swapped {
                        self.graph.two(op, by, id)
                    } else {
                        self.graph.two(op, id, by)
                    }
                };
                Some((part(scale), part(rest)))
            }
            _ => None,
        }
    }

    /// The value without its picture, and functions as formulas of their natural symbols.
    pub fn plain(&mut self, value: Value) -> Outcome {
        match value.bare() {
            Value::Function(lambda) => {
                let opened = self.open(&lambda)?;
                self.plain(opened)
            }
            other => Ok(other),
        }
    }

    /// Whether a value is a function of x and y, even if its formula does not use both.
    pub fn is_height(value: &Value) -> bool {
        let Value::Function(lambda) = value else {
            return false;
        };
        let params = match &**lambda {
            Lambda::User { params, .. } => natural(params),
            Lambda::Derived { params, .. } => params.clone(),
            Lambda::Builtin(_) => return false,
        };
        params == [Var::X, Var::Y]
    }

    /// The formula of a function: f becomes f(x).
    pub fn open(&mut self, lambda: &Rc<Lambda>) -> Outcome {
        let vars = match &**lambda {
            Lambda::User { params, .. } => natural(params),
            Lambda::Builtin(f) if f.is_plain() => vec![Var::X],
            Lambda::Builtin(f) => return Err(format!("Write {}", f.usage)),
            Lambda::Derived { body, .. } => return Ok(body.clone()),
        };
        let args = vars
            .into_iter()
            .map(|v| Value::Number(self.graph.var(v)))
            .collect();
        self.apply(Value::Function(lambda.clone()), args)
    }

    pub fn number(&mut self, value: Value) -> Result<Id, String> {
        match self.plain(value)? {
            Value::Number(id) => Ok(id),
            Value::Vector(v) if v.len() == 1 => Ok(v[0]),
            Value::Matrix(m) if m.data.len() == 1 => Ok(m.data[0]),
            other => Err(format!(
                "This needs a number instead of {}",
                other.describe()
            )),
        }
    }
    pub fn numeric(&mut self, expr: &Expr) -> Result<Id, String> {
        let value = self.eval(expr)?;
        self.number(value)
    }
    /// A number that is known now.
    pub fn real(&mut self, expr: &Expr) -> Result<f64, String> {
        let id = self.numeric(expr)?;
        self.known(id)
    }
    pub fn known(&self, id: Id) -> Result<f64, String> {
        self.graph.value(id).ok_or_else(|| {
            let free = self.graph.free(id);
            let name = Var::NAMED
                .iter()
                .find(|(v, _)| free & v.mask() != 0)
                .map_or("a symbol", |(_, n)| n);
            format!("This needs a number, but it depends on {name}")
        })
    }
    pub fn all_known(&self, ids: &[Id]) -> Result<Vec<f64>, String> {
        ids.iter().map(|id| self.known(*id)).collect()
    }
    pub fn constants(&mut self, values: &[f64]) -> Vec<Id> {
        values.iter().map(|v| self.graph.constant(*v)).collect()
    }

    /// Coordinates of a point or vector.
    pub fn coordinates(&mut self, expr: &Expr) -> Result<Vec<Id>, String> {
        let value = self.eval(expr)?;
        match self.plain(value)? {
            Value::Vector(v) | Value::Point(v) => Ok(v),
            Value::Matrix(m) if m.rows == 1 || m.cols == 1 => Ok(m.data),
            Value::List(items) => items.into_iter().map(|i| self.number(i)).collect(),
            other => Err(format!(
                "This needs a vector instead of {}",
                other.describe()
            )),
        }
    }
    pub fn position(&mut self, expr: &Expr) -> Result<Vec<f64>, String> {
        let ids = self.coordinates(expr)?;
        if !(2..=3).contains(&ids.len()) {
            return Err("This needs a point with 2 or 3 coordinates".into());
        }
        self.all_known(&ids)
    }
    pub fn matrix(&mut self, expr: &Expr) -> Result<Matrix<Id>, String> {
        let value = self.eval(expr)?;
        match self.plain(value)? {
            Value::Matrix(m) => Ok(m),
            Value::Vector(v) | Value::Point(v) => Ok(Matrix {
                rows: v.len(),
                cols: 1,
                data: v,
            }),
            Value::Number(n) => Ok(Matrix {
                rows: 1,
                cols: 1,
                data: vec![n],
            }),
            other => Err(format!(
                "This needs a matrix instead of {}",
                other.describe()
            )),
        }
    }
    pub fn real_matrix(&mut self, expr: &Expr) -> Result<Real, String> {
        let m = self.matrix(expr)?;
        Ok(Matrix {
            rows: m.rows,
            cols: m.cols,
            data: self.all_known(&m.data)?,
        })
    }
    pub fn constant_matrix(&mut self, m: &Real) -> Value {
        Value::Matrix(Matrix {
            rows: m.rows,
            cols: m.cols,
            data: self.constants(&m.data),
        })
    }

    /// Change every number of a value on its own.
    pub fn each(&mut self, value: Value, f: &mut dyn FnMut(&mut Graph, Id) -> Id) -> Outcome {
        let value = self.plain(value)?;
        if matches!(value, Value::Equation(_) | Value::Nothing) {
            return Err(format!(
                "This needs a number instead of {}",
                value.describe()
            ));
        }
        let graph = &mut self.graph;
        Ok(value.map(&mut |id| f(graph, id)))
    }

    /// Combine two values number by number. A single number pairs with all of them.
    pub fn zip(
        &mut self,
        a: Value,
        b: Value,
        f: &mut dyn FnMut(&mut Graph, Id, Id) -> Id,
    ) -> Outcome {
        let (a, b) = (self.plain(a)?, self.plain(b)?);
        let mismatch = format!("{} does not fit {}", capital(&a.describe()), b.describe());
        let graph = &mut self.graph;
        let mut all = |a: Vec<Id>, b: Vec<Id>| {
            a.into_iter()
                .zip(b)
                .map(|(a, b)| f(graph, a, b))
                .collect::<Vec<_>>()
        };
        Ok(match (a, b) {
            (Value::List(a), Value::List(b)) if a.len() == b.len() => Value::List(
                a.into_iter()
                    .zip(b)
                    .map(|(a, b)| self.zip(a, b, f))
                    .collect::<Result<_, _>>()?,
            ),
            (Value::List(a), b) if !matches!(b, Value::List(_)) => Value::List(
                a.into_iter()
                    .map(|a| self.zip(a, b.clone(), f))
                    .collect::<Result<_, _>>()?,
            ),
            (a, Value::List(b)) if !matches!(a, Value::List(_)) => Value::List(
                b.into_iter()
                    .map(|b| self.zip(a.clone(), b, f))
                    .collect::<Result<_, _>>()?,
            ),
            (Value::Number(a), Value::Number(b)) => Value::Number(f(graph, a, b)),
            (Value::Number(a), b)
                if !matches!(b, Value::Equation(_) | Value::Nothing | Value::List(_)) =>
            {
                b.map(&mut |b| f(graph, a, b))
            }
            (a, Value::Number(b))
                if !matches!(a, Value::Equation(_) | Value::Nothing | Value::List(_)) =>
            {
                a.map(&mut |a| f(graph, a, b))
            }
            (Value::Vector(a) | Value::Point(a), Value::Vector(b) | Value::Point(b))
                if a.len() == b.len() =>
            {
                Value::Vector(all(a, b))
            }
            (Value::Matrix(a), Value::Matrix(b)) if (a.rows, a.cols) == (b.rows, b.cols) => {
                Value::Matrix(Matrix {
                    rows: a.rows,
                    cols: a.cols,
                    data: all(a.data, b.data),
                })
            }
            _ => return Err(mismatch),
        })
    }

    fn compare(&mut self, comparison: Comparison, a: Value, b: Value) -> Outcome {
        let (op, a, b) = match comparison {
            Comparison::Less => (Two::Less, a, b),
            Comparison::LessEqual => (Two::LessEqual, a, b),
            Comparison::Greater => (Two::Less, b, a),
            Comparison::GreaterEqual => (Two::LessEqual, b, a),
            Comparison::Equal => (Two::Equal, a, b),
            Comparison::Unequal => (Two::Unequal, a, b),
        };
        self.zip(a, b, &mut |g, a, b| g.two(op, a, b))
    }

    pub fn binary(&mut self, op: Binary, a: Value, b: Value) -> Outcome {
        let (a, b) = (self.plain(a)?, self.plain(b)?);
        let names = (capital(&a.describe()), b.describe());
        use Value::{List, Matrix as Mat, Number, Point, Vector};
        // Lists apply the operation to every item.
        match (&a, &b) {
            (List(x), List(y)) if x.len() == y.len() => {
                let pairs = x.iter().cloned().zip(y.iter().cloned());
                return pairs
                    .map(|(x, y)| self.binary(op, x, y))
                    .collect::<Result<_, _>>()
                    .map(List);
            }
            (List(_), List(_)) => return Err("These lists have different lengths".into()),
            (List(x), y) => {
                return x
                    .iter()
                    .map(|x| self.binary(op, x.clone(), y.clone()))
                    .collect::<Result<_, _>>()
                    .map(List);
            }
            (x, List(y)) => {
                return y
                    .iter()
                    .map(|y| self.binary(op, x.clone(), y.clone()))
                    .collect::<Result<_, _>>()
                    .map(List);
            }
            _ => {}
        }
        let scalar = |op| move |g: &mut Graph, a, b| g.two(op, a, b);
        match (op, a, b) {
            (Binary::Add | Binary::Sub, a, b) => {
                let two = if op == Binary::Add {
                    Two::Add
                } else {
                    Two::Sub
                };
                let kind = matches!(
                    (&a, &b),
                    (Number(_), Number(_))
                        | (Mat(_), Mat(_))
                        | (Point(_) | Vector(_), Point(_) | Vector(_))
                );
                let point = match (&a, &b) {
                    (Point(_), Vector(_)) => true,
                    (Vector(_) | Point(_), Point(_)) => op == Binary::Add,
                    _ => false,
                };
                let verb = if op == Binary::Add {
                    "added to"
                } else {
                    "subtracted from"
                };
                if !kind {
                    let (first, second) = if op == Binary::Add {
                        names
                    } else {
                        (capital(&names.1), names.0.to_lowercase())
                    };
                    return Err(format!("{first} cannot be {verb} {second}"));
                }
                Ok(match self.zip(a, b, &mut scalar(two))? {
                    Vector(v) if point => Point(v),
                    other => other,
                })
            }
            (Binary::Mul | Binary::Dot, Vector(a) | Point(a), Vector(b) | Point(b)) => {
                if a.len() != b.len() {
                    return Err(format!("{} and {} have no dot product", names.0, names.1));
                }
                Ok(Number(self.dot(&a, &b)))
            }
            (Binary::Mul | Binary::Dot, Mat(a), Mat(b)) => Ok(Mat(self.times(&a, &b)?)),
            (Binary::Mul | Binary::Dot, Mat(a), v @ (Vector(_) | Point(_))) => {
                let point = matches!(v, Point(_));
                let data = v.numbers();
                // A column times a row, such as u vᵀ, spans a whole matrix.
                if a.cols != data.len() {
                    return Err(format!("{} cannot be multiplied by {}", names.0, names.1));
                }
                let column = Matrix {
                    rows: data.len(),
                    cols: 1,
                    data,
                };
                let product = self.times(&a, &column)?.data;
                Ok(match product.len() {
                    1 => Number(product[0]),
                    _ if point => Point(product),
                    _ => Vector(product),
                })
            }
            (Binary::Mul | Binary::Dot, Vector(v) | Point(v), Mat(b)) => {
                if b.rows == 1 {
                    let column = Matrix {
                        rows: v.len(),
                        cols: 1,
                        data: v,
                    };
                    return Ok(Mat(self.times(&column, &b)?));
                }
                let row = Matrix {
                    rows: 1,
                    cols: v.len(),
                    data: v,
                };
                Ok(Vector(self.times(&row, &b)?.data))
            }
            (Binary::Cross, Vector(a) | Point(a), Vector(b) | Point(b)) => self.crossed(&a, &b),
            (Binary::Mul | Binary::Dot | Binary::Cross, a, b) => {
                self.zip(a, b, &mut scalar(Two::Mul))
            }
            (Binary::Div, a, Number(b)) => self.zip(a, Number(b), &mut scalar(Two::Div)),
            (Binary::Div, _, Mat(_)) => Err("Multiply by the inverse, as in A^-1 b".into()),
            (Binary::Div, ..) => Err(format!("{} cannot be divided by {}", names.0, names.1)),
            (Binary::Pow, Number(a), Number(b)) => Ok(Number(self.power(a, b))),
            (Binary::Pow, Mat(m), Number(b)) => {
                let power = self.known(b)?;
                self.matrix_power(&m, power).map(Mat)
            }
            (Binary::Pow, Vector(v), Number(b)) if self.graph.value(b) == Some(2.0) => {
                Ok(Number(self.dot(&v, &v)))
            }
            (Binary::Pow, ..) => Err(format!("{} cannot be raised to {}", names.0, names.1)),
            (Binary::Solve, Mat(m), b) => {
                let b = match b {
                    Vector(v) | Point(v) => v,
                    other => {
                        return Err(format!(
                            "This needs a vector instead of {}",
                            other.describe()
                        ));
                    }
                };
                self.solved(&m, &b)
            }
            (Binary::Solve, ..) => Err("Write A \\ b with a matrix A and a vector b".into()),
            (Binary::FloorDiv, a, b) => self.zip(a, b, &mut |g, a, b| {
                let ratio = g.two(Two::Div, a, b);
                g.one(One::Floor, ratio)
            }),
            (Binary::Mod, a, b) => self.zip(a, b, &mut scalar(Two::Mod)),
            (Binary::And, a, b) => self.zip(a, b, &mut scalar(Two::And)),
            (Binary::Or, a, b) => self.zip(a, b, &mut scalar(Two::Or)),
        }
    }

    pub fn power(&mut self, a: Id, b: Id) -> Id {
        if self.graph.value(a) == Some(consts::E) {
            return self.graph.one(One::Exp, b);
        }
        self.graph.two(Two::Pow, a, b)
    }

    fn matrix_of(&mut self, rows: &[Vec<Expr>]) -> Outcome {
        let mut values = vec![];
        for row in rows {
            let row = row
                .iter()
                .map(|e| {
                    let value = self.eval(e)?;
                    self.plain(value)
                })
                .collect::<Result<Vec<_>, _>>()?;
            values.push(row);
        }
        let single = values.len() == 1;
        let all = |wanted: fn(&Value) -> bool| values.iter().flatten().all(wanted);
        if all(|v| matches!(v, Value::Number(_))) {
            let ids: Vec<Id> = values.iter().flatten().flat_map(Value::numbers).collect();
            return Ok(if single || values[0].len() == 1 {
                Value::Vector(ids)
            } else {
                Value::Matrix(Matrix {
                    rows: values.len(),
                    cols: values[0].len(),
                    data: ids,
                })
            });
        }
        if single && all(|v| matches!(v, Value::Point(_))) {
            return Ok(Value::List(values.remove(0)));
        }
        // [[1, 2], [3, 4]] lists rows, while [u, v; …] places vectors as columns.
        if single && all(|v| matches!(v, Value::Vector(_))) {
            let lists: Vec<Vec<Id>> = values[0].iter().map(Value::numbers).collect();
            let width = lists[0].len();
            if lists.iter().any(|l| l.len() != width) {
                return Err("These vectors have different lengths".into());
            }
            // Named vectors are columns, as in [u v]. Nested brackets are rows.
            let columns = rows[0].iter().all(|e| !matches!(e, Expr::Matrix(_)));
            let m = Matrix {
                rows: lists.len(),
                cols: width,
                data: lists.concat(),
            };
            return Ok(Value::Matrix(if columns { m.transposed() } else { m }));
        }
        Err("A matrix holds numbers, or vectors as its columns".into())
    }

    fn cases(&mut self, cases: &[(Expr, Expr)], otherwise: Option<&Expr>) -> Outcome {
        let Some(((condition, value), rest)) = cases.split_first() else {
            return match otherwise {
                Some(value) => self.eval(value),
                None => Ok(Value::Number(self.graph.constant(f64::NAN))),
            };
        };
        self.choice(condition, |e| e.eval(value), |e| e.cases(rest, otherwise))
    }

    /// Only evaluates the branches that can matter, so functions may refer to themselves.
    pub fn choice(
        &mut self,
        condition: &Expr,
        yes: impl FnOnce(&mut Self) -> Outcome,
        no: impl FnOnce(&mut Self) -> Outcome,
    ) -> Outcome {
        let condition = self.numeric(condition)?;
        match self.graph.value(condition) {
            Some(value) if value != 0.0 => yes(self),
            Some(_) => no(self),
            None => {
                let (yes, no) = (yes(self)?, no(self)?);
                self.zip(yes, no, &mut |g, a, b| g.choose(condition, a, b))
            }
        }
    }

    fn index(&mut self, base: Value, args: &[Expr]) -> Outcome {
        let at = |eval: &mut Self, expr: &Expr, count: usize| {
            let value = eval.real(expr)?;
            if value != value.trunc() || value < 1.0 || value > count as f64 {
                return Err(format!("Choose an entry from 1 to {count}"));
            }
            Ok(value as usize - 1)
        };
        match (self.plain(base)?, args) {
            (Value::List(items), [i]) => {
                let i = at(self, i, items.len())?;
                Ok(items[i].clone())
            }
            (Value::Vector(v) | Value::Point(v), [i]) => {
                let i = at(self, i, v.len())?;
                Ok(Value::Number(v[i]))
            }
            (Value::Matrix(m), [r, c]) => {
                let (r, c) = (at(self, r, m.rows)?, at(self, c, m.cols)?);
                Ok(Value::Number(m.at(r, c)))
            }
            (Value::Matrix(m), [r]) => {
                let r = at(self, r, m.rows)?;
                Ok(Value::Vector(m.row(r)))
            }
            // "a[1, 2]" is a number times a vector.
            (number @ Value::Number(_), _) => {
                let vector = self.matrix_of(&[args.to_vec()])?;
                self.binary(Binary::Mul, number, vector)
            }
            (other, _) => Err(format!("{} has no such entry", capital(&other.describe()))),
        }
    }
}

/// The symbols that parameters stand for while their function is drawn.
pub fn natural(params: &[String]) -> Vec<Var> {
    let named: Vec<_> = params.iter().map(|p| Var::named(p)).collect();
    let distinct = named
        .iter()
        .enumerate()
        .all(|(i, v)| v.is_some() && !named[..i].contains(v));
    if distinct {
        return named.into_iter().flatten().collect();
    }
    [Var::X, Var::Y, Var::Z, Var::T, Var::U, Var::V]
        .into_iter()
        .take(params.len())
        .collect()
}

/// f(A) with a point means the same as f(x, y) with its coordinates.
fn spread(args: Vec<Value>, wanted: usize) -> Vec<Value> {
    if wanted > 1
        && let [Value::Point(ids) | Value::Vector(ids)] = &args[..]
        && ids.len() == wanted
    {
        return ids.iter().map(|id| Value::Number(*id)).collect();
    }
    args
}

pub fn capital(text: &str) -> String {
    let mut letters = text.chars();
    letters.next().map_or(String::new(), |c| {
        c.to_uppercase().collect::<String>() + letters.as_str()
    })
}
