//! A sheet is a list of lines. Evaluating it finds what each line means and draws.
use crate::{
    eval::Eval,
    functions::{self, Group},
    graph::{Graph, Id, Node, Var},
    linalg::Real,
    math::{One, Two},
    motion, print,
    program::Program,
    syntax::{self, Body, COORDINATES, Expr, Problem, Sort, Statement, Unary},
    value::{Position, Shape, Value},
};
use std::{
    collections::{HashMap, HashSet},
    f64::consts::{PI, TAU},
    sync::Arc,
};

pub type Code = Arc<Program>;

/// Something to draw.
#[derive(Clone, Debug, PartialEq)]
pub enum Object {
    /// y = f(x), or x = f(y) when it is sideways.
    Function {
        f: Code,
        sideways: bool,
    },
    /// A path with 2 or 3 coordinates.
    Curve {
        f: Code,
        from: f64,
        to: f64,
    },
    /// f(x, y) = 0
    Implicit(Code),
    /// Where f(x, y) is positive.
    Region {
        f: Code,
        strict: bool,
    },
    /// z = f(x, y)
    Surface(Code),
    /// Three coordinates that depend on u and v.
    Patch {
        f: Code,
        u: (f64, f64),
        v: (f64, f64),
    },
    /// f(x, y, z) = 0
    Solid(Code),
    /// The curve on z = height(x, y) where gap(x, y) = 0.
    Seam {
        gap: Code,
        height: Code,
    },
    /// One vector at every position.
    Field(Code),
    /// The slopes of y′ = f(x, y).
    Slopes(Code),
    /// Lines along which everything moves when x′ = A x.
    Flow(Code),
    /// The path of what starts at a position.
    Orbit {
        f: Code,
        start: Position,
    },
    Point(Position),
    Points(Vec<Position>),
    Vector {
        from: Position,
        to: Position,
    },
    Matrix(Real),
    Segment(Position, Position),
    /// A straight line in space, through a position along a direction.
    Line(Position, Position),
    Polygon(Vec<Position>),
    Path(Vec<Position>),
    Angle {
        at: Position,
        from: f64,
        to: f64,
    },
    Area {
        above: Code,
        below: Code,
        from: f64,
        to: f64,
    },
    Bars(Vec<(f64, f64, f64)>),
}

impl Object {
    /// Whether it is only a surface, without lines or points.
    pub fn is_surface(&self) -> bool {
        matches!(
            self,
            Object::Surface(_) | Object::Patch { .. } | Object::Solid(_)
        )
    }
    /// Whether it only makes sense in space.
    pub fn is_spatial(&self) -> bool {
        let deep = |p: &Position| p.len() == 3;
        match self {
            Object::Patch { .. } | Object::Solid(_) | Object::Seam { .. } | Object::Line(..) => {
                true
            }
            Object::Curve { f, .. }
            | Object::Field(f)
            | Object::Flow(f)
            | Object::Orbit { f, .. } => f.outputs() == 3,
            Object::Point(p) | Object::Angle { at: p, .. } => deep(p),
            Object::Vector { from, .. } | Object::Segment(from, _) => deep(from),
            Object::Points(all) | Object::Polygon(all) | Object::Path(all) => {
                all.first().is_some_and(deep)
            }
            Object::Matrix(m) => m.rows == 3,
            _ => false,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Kind {
    #[default]
    Empty,
    Note,
    Number,
    Angle,
    Truth,
    Function,
    Curve,
    Equation,
    Region,
    Surface,
    Field,
    Point,
    Vector,
    Matrix,
    List,
    Shape,
    /// A function that has no picture of its own.
    Definition,
}

#[derive(Clone, Debug, Default)]
pub struct Line {
    pub statement: Option<Statement>,
    pub kind: Kind,
    pub objects: Vec<Object>,
    /// The result, when it says more than the line itself.
    pub shown: Option<Expr>,
    pub number: Option<f64>,
    /// The line is a name with a plain number, so a slider can change it.
    pub slider: bool,
    pub problem: Option<Problem>,
    /// Lines that give a value to the letters that nothing defines yet.
    pub missing: Vec<String>,
    /// The lines whose equations make one system, such as x′ = y and y′ = −x, axis by axis.
    pub system: Vec<usize>,
    /// The answer covers only what is in view.
    pub follows_view: bool,
}

impl Line {
    pub fn name(&self) -> Option<&str> {
        self.statement.as_ref()?.name.as_deref()
    }
}

/// Which names are functions, judged from every line's first words.
pub fn names(texts: &[String]) -> HashMap<String, Sort> {
    let heads: Vec<_> = texts.iter().filter_map(|t| syntax::head(t)).collect();
    let defined: HashSet<&str> = heads.iter().map(|h| h.name.as_str()).collect();
    let mut functions: HashSet<&str> = heads
        .iter()
        .filter(|h| h.function)
        .map(|h| h.name.as_str())
        .collect();
    loop {
        let before = functions.len();
        for head in heads.iter().filter(|h| !h.function) {
            // "g = x²" can be called as g(3), and so can "h = g + 1".
            let open = head.words.iter().any(|(word, called)| {
                let coordinate = COORDINATES.contains(&word.as_str())
                    && word != "r"
                    && !defined.contains(word.as_str());
                coordinate || !called && functions.contains(word.as_str())
            });
            if open {
                functions.insert(&head.name);
            }
        }
        if functions.len() == before {
            break;
        }
    }
    heads
        .iter()
        .map(|h| {
            let function = functions.contains(h.name.as_str());
            (
                h.name.clone(),
                if function {
                    Sort::Function
                } else {
                    Sort::Value
                },
            )
        })
        .collect()
}

fn whole(message: String, text: &str) -> Problem {
    Problem {
        message,
        at: 0..text.len(),
        unfinished: false,
    }
}

/// Whether the last word of a text may still become a name that means something.
fn grows(text: &str) -> bool {
    let letters = text
        .chars()
        .rev()
        .take_while(|c| c.is_alphabetic())
        .map(char::len_utf8);
    let word = &text[text.len() - letters.sum::<usize>()..];
    !word.is_empty() && (!functions::complete(word).is_empty() || syntax::is_greek(word))
}

/// Evaluate every line. `ranges` is the visible part of each axis.
pub fn evaluate(texts: &[String], ranges: [(f64, f64); 3], lenient: bool) -> Vec<Line> {
    let names = names(texts);
    let known = |name: &str| names.get(name).copied();
    let mut lines: Vec<Line> = texts
        .iter()
        .map(|text| {
            let mut line = Line::default();
            if !text.trim().is_empty() {
                match syntax::parse(text, &known, lenient) {
                    Ok(statement) => line.statement = Some(statement),
                    Err(problem) => line.problem = Some(problem),
                }
            }
            line
        })
        .collect();
    let mut seen = HashSet::new();
    for (line, text) in lines.iter_mut().zip(texts) {
        if let Some(name) = line.name().map(str::to_owned)
            && !seen.insert(name.clone())
        {
            line.problem = Some(whole(format!("{name} is already defined above"), text));
        }
    }
    let statements: Vec<Option<Statement>> = lines
        .iter()
        .map(|l| l.statement.clone().filter(|_| l.problem.is_none()))
        .collect();
    let mut eval = Eval::new(statements.iter().flatten(), ranges);
    for (at, ((line, statement), text)) in lines.iter_mut().zip(&statements).zip(texts).enumerate()
    {
        let Some(statement) = statement else {
            continue;
        };
        eval.missing.clear();
        eval.system.clear();
        eval.follows_view = false;
        if let Err(message) = describe(&mut eval, statement, line) {
            line.objects.clear();
            let unfinished = lenient && message.starts_with("Unknown name") && grows(text);
            line.problem = Some(Problem {
                unfinished,
                ..whole(message, text)
            });
        }
        line.missing = std::mem::take(&mut eval.missing);
        let row = |letter: &String| {
            let moves = |row: &usize| {
                let body = statements[*row].as_ref().map(|s| &s.body);
                body.and_then(motion::single)
                    .is_some_and(|(l, _)| l == letter)
            };
            [at].into_iter().chain(0..statements.len()).find(moves)
        };
        line.system = eval.system.iter().filter_map(row).collect();
        line.follows_view = eval.follows_view;
    }
    lines
}

fn describe(e: &mut Eval, statement: &Statement, line: &mut Line) -> Result<(), String> {
    if let Body::Note(_) = statement.body {
        line.kind = Kind::Note;
        return Ok(());
    }
    let value = match &statement.name {
        Some(name) => e.global(name).ok_or("Unknown name")??,
        None => e.statement(statement)?,
    };
    // Functions with parameters may use letters that only show up once they are opened.
    let opened = match &value {
        Value::Function(lambda) => match e.open(lambda) {
            Ok(opened) => opened,
            Err(problem) if statement.params.is_none() => return Err(problem),
            Err(problem) => return Err(problem),
        },
        other => other.clone(),
    };
    if statement.name.is_some() && statement.params.is_none() {
        // The named line was evaluated once for everyone, so ask again for its own letters.
        e.statement(statement)?;
    }
    line.kind = draw(e, &opened, &mut line.objects, 0)?;
    // f(x) = 5 and the tangent at a turning point are level lines, unlike a = 5.
    if let Value::Number(id) = opened.clone().bare()
        && e.graph.free(id) == 0
        && (statement.params.as_ref().is_some_and(|p| p.len() == 1) || is_tangent(&statement.body))
    {
        line.objects.push(function(e, id, Var::X));
        line.kind = Kind::Function;
    }
    // f(x, y) = x is a plane, unlike y = x.
    if let Value::Number(id) = opened.clone().bare()
        && Eval::is_height(&value)
        && line.kind != Kind::Surface
        && e.graph.condition(id).is_none()
    {
        let id = settled(e, &[id], X | Y)[0];
        line.objects = vec![Object::Surface(compile(&e.graph, &[id], &[Var::X, Var::Y]))];
        line.kind = Kind::Surface;
    }
    if let Value::Number(id) = opened.clone().bare() {
        line.number = e.graph.value(id);
    }
    if let (Body::Value(body), None) = (&statement.body, &statement.params) {
        line.slider = statement.name.is_some() && line.number.is_some() && is_number(body);
        if calls(body, &["angle"]) && line.number.is_some() && matches!(body, Expr::Call(..)) {
            line.kind = Kind::Angle;
        }
    }
    line.shown = shown(&e.graph, statement, &opened, line.kind);
    Ok(())
}

fn is_tangent(body: &Body) -> bool {
    matches!(body, Body::Value(Expr::Call(name, _)) if functions::first_name(name) == "tangent")
}

pub fn is_number(expr: &Expr) -> bool {
    match expr {
        Expr::Number(_) => true,
        Expr::Unary(Unary::Neg, inner) => matches!(**inner, Expr::Number(_)),
        _ => false,
    }
}

fn is_literal(expr: &Expr) -> bool {
    match expr {
        Expr::Tuple(items) | Expr::List(items) => {
            items.iter().all(|i| is_number(i) || is_literal(i))
        }
        Expr::Matrix(rows) => rows.iter().flatten().all(|i| is_number(i) || is_literal(i)),
        Expr::Name(name) => syntax::constant(name).is_some(),
        other => is_number(other),
    }
}

/// Whether one of these functions appears in the formula.
fn calls(expr: &Expr, names: &[&str]) -> bool {
    expr.any(
        &mut |e| matches!(e, Expr::Call(name, _) if names.contains(&functions::first_name(name))),
    )
}

/// The result to write after a line, unless it would only repeat the line.
fn shown(graph: &Graph, statement: &Statement, value: &Value, kind: Kind) -> Option<Expr> {
    let Body::Value(body) = &statement.body else {
        return None;
    };
    if is_literal(body) {
        return None;
    }
    let derived = body.any(&mut |e| match e {
        Expr::Prime(..) | Expr::Apply(..) => true,
        Expr::Call(name, _) => functions::find(name).is_some_and(|f| {
            matches!(
                f.group,
                Group::Calculus | Group::Data | Group::Shapes | Group::Vectors | Group::Matrices
            )
        }),
        _ => false,
    });
    let worth = match kind {
        Kind::Function | Kind::Surface | Kind::Field | Kind::Curve | Kind::Equation => derived,
        Kind::Region | Kind::Note | Kind::Empty | Kind::Truth => false,
        // A definition with parameters shows its formula, not a value.
        Kind::Definition | Kind::Matrix if statement.params.is_some() => false,
        _ => true,
    };
    if !worth {
        return None;
    }
    let result = match value.clone().bare() {
        Value::Number(id) if kind != Kind::Number => {
            // Formulas that come from rules read better when like terms are joined.
            print::formula(graph, id)?
        }
        other => print::value(graph, &other)?,
    };
    let repeats = match (body, &result) {
        // Without a closed form, these only come back with another symbol.
        (Expr::Call(a, before), Expr::Call(b, after))
            if matches!(b.as_str(), "integral" | "sum" | "product") =>
        {
            let usage = |name: &str| functions::find(name).map(|f| f.usage);
            usage(a) == usage(b) && before.len() == after.len()
        }
        _ => result == *body,
    };
    (!repeats).then_some(result)
}

/// Collects what a value draws and says what kind of thing it is.
fn draw(e: &mut Eval, value: &Value, out: &mut Vec<Object>, depth: usize) -> Result<Kind, String> {
    if out.len() > 400 {
        return Err("This list has too many items to draw".into());
    }
    Ok(match value {
        Value::Number(id) => number(e, *id, out)?,
        Value::Equation(gap) => equation(e, *gap, out)?,
        Value::Point(ids) => place(e, ids, true, out)?,
        Value::Vector(ids) => place(e, ids, false, out)?,
        Value::Matrix(m) => {
            let ids = settled(e, &m.data, 0);
            if m.is_square() && (2..=3).contains(&m.rows) && ids == m.data {
                out.push(Object::Matrix(Real {
                    rows: m.rows,
                    cols: m.cols,
                    data: e.all_known(&ids)?,
                }));
            }
            Kind::Matrix
        }
        Value::List(items) => {
            if depth > 3 {
                return Err("This list is nested too deeply".into());
            }
            let places: Option<Vec<Position>> = items
                .iter()
                .map(|item| match item {
                    Value::Point(p) if (2..=3).contains(&p.len()) => e.all_known(p).ok(),
                    _ => None,
                })
                .collect();
            match places {
                Some(places) if !places.is_empty() => out.push(Object::Points(places)),
                _ => {
                    for item in items {
                        // Numbers in a list are only listed.
                        let plain =
                            matches!(item, Value::Number(id) if e.graph.value(*id).is_some());
                        if !plain {
                            draw(e, item, out, depth + 1)?;
                        }
                    }
                }
            }
            Kind::List
        }
        Value::Function(lambda) => {
            let opened = e.open(lambda)?;
            draw(e, &opened, out, depth + 1)?
        }
        Value::Drawn(inner, shapes) => {
            for shape in shapes {
                out.push(shaped(e, shape));
            }
            match &**inner {
                Value::Nothing => match shapes.first() {
                    Some(Shape::Curve { .. } | Shape::Path(_) | Shape::Orbit(..)) => Kind::Curve,
                    Some(Shape::Patch { .. }) => Kind::Surface,
                    // One of several equations leaves the picture to another line.
                    Some(Shape::Slopes(_) | Shape::Flow(_)) | None => Kind::Field,
                    _ => Kind::Shape,
                },
                // The picture already shows vectors and numbers in place.
                Value::Vector(_) => Kind::Vector,
                Value::List(_) => Kind::List,
                Value::Number(id) if e.graph.value(*id).is_some() => Kind::Number,
                other => draw(e, other, out, depth + 1)?,
            }
        }
        Value::Nothing => Kind::Empty,
    })
}

fn compile(graph: &Graph, ids: &[Id], vars: &[Var]) -> Code {
    Arc::new(Program::new(graph, ids, vars))
}

/// The graph of a formula over one axis.
fn function(e: &Eval, f: Id, var: Var) -> Object {
    Object::Function {
        f: compile(&e.graph, &[f], &[var]),
        sideways: var == Var::Y,
    }
}

/// Symbols that a picture cannot use become sliders.
fn settled(e: &mut Eval, ids: &[Id], allowed: u64) -> Vec<Id> {
    let mut ids = ids.to_vec();
    for (var, name) in Var::NAMED {
        if var.mask() & allowed == 0 && ids.iter().any(|id| e.graph.depends(*id, var)) {
            let value = e.default(name);
            let Value::Number(unit) = value else { continue };
            for id in &mut ids {
                *id = e.graph.substitute(*id, var, unit);
            }
        }
    }
    ids
}

const X: u64 = 1 << 0;
const Y: u64 = 1 << 1;
const Z: u64 = 1 << 2;

fn number(e: &mut Eval, id: Id, out: &mut Vec<Object>) -> Result<Kind, String> {
    let free = e.graph.free(id);
    if let Some(strict) = e.graph.condition(id)
        && free & (X | Y | Z) != 0
    {
        if free & Z != 0 {
            return Err("Regions in space are not available, so use only x and y".into());
        }
        let margin = e.graph.margin(id);
        let margin = settled(e, &[margin], X | Y)[0];
        out.push(Object::Region {
            f: compile(&e.graph, &[margin], &[Var::X, Var::Y]),
            strict,
        });
        return Ok(Kind::Region);
    }
    if free == 0 {
        return Ok(if e.graph.condition(id).is_some() {
            Kind::Truth
        } else {
            Kind::Number
        });
    }
    if free & Z != 0 {
        if free & (X | Y) == 0 {
            let x = e.graph.var(Var::X);
            let id = e.graph.substitute(id, Var::Z, x);
            return number(e, id, out);
        }
        return Err("Add “= 0” to draw this as a surface in space".into());
    }
    if free & X != 0 && free & Y != 0 {
        let id = settled(e, &[id], X | Y)[0];
        out.push(Object::Surface(compile(&e.graph, &[id], &[Var::X, Var::Y])));
        return Ok(Kind::Surface);
    }
    if free == Var::THETA.mask() {
        return Ok(polar(e, id, out));
    }
    // Whatever single symbol the formula uses becomes the horizontal axis.
    let var = if free & X != 0 {
        Var::X
    } else {
        [Var::T, Var::U, Var::V, Var::Y, Var::THETA, Var::R]
            .into_iter()
            .find(|v| free & v.mask() != 0)
            .ok_or("This depends on an unknown symbol")?
    };
    let id = settled(e, &[id], var.mask())[0];
    out.push(function(e, id, var));
    Ok(Kind::Function)
}

fn equation(e: &mut Eval, gap: Id, out: &mut Vec<Object>) -> Result<Kind, String> {
    let mut gap = gap;
    let free = e.graph.free(gap);
    let round = Var::R.mask() | Var::THETA.mask();
    if free & round != 0 && free & (X | Y | Z) == 0 {
        if let Some(radius) = e.isolated(gap, Var::R)
            && !e.graph.depends(radius, Var::R)
        {
            let radius = settled(e, &[radius], Var::THETA.mask())[0];
            return Ok(polar(e, radius, out));
        }
        // Any other equation in r and θ becomes one in x and y.
        let (x, y) = (e.graph.var(Var::X), e.graph.var(Var::Y));
        let (r, turn) = (e.graph.two(Two::Hypot, x, y), e.graph.two(Two::Atan2, y, x));
        gap = e.graph.substitute(gap, Var::R, r);
        gap = e.graph.substitute(gap, Var::THETA, turn);
    }
    let free = e.graph.free(gap);
    if free & (X | Y | Z) == 0 {
        if free == 0 {
            return Ok(Kind::Truth);
        }
        return Err("This equation needs x or y".into());
    }
    gap = settled(e, &[gap], X | Y | Z)[0];
    if free & Z != 0 {
        out.push(match e.isolated(gap, Var::Z) {
            Some(f) => Object::Surface(compile(&e.graph, &[f], &[Var::X, Var::Y])),
            None => Object::Solid(compile(&e.graph, &[gap], &[Var::X, Var::Y, Var::Z])),
        });
        return Ok(Kind::Surface);
    }
    if let Some(f) = e.isolated(gap, Var::Y) {
        out.push(function(e, f, Var::X));
        return Ok(if free & X == 0 {
            Kind::Equation
        } else {
            Kind::Function
        });
    }
    if let Some(f) = e.isolated(gap, Var::X) {
        out.push(function(e, f, Var::Y));
        return Ok(Kind::Equation);
    }
    out.push(Object::Implicit(compile(
        &e.graph,
        &[gap],
        &[Var::X, Var::Y],
    )));
    Ok(Kind::Equation)
}

/// The polar curve r = f(θ).
fn polar(e: &mut Eval, radius: Id, out: &mut Vec<Object>) -> Kind {
    let turn = e.graph.var(Var::THETA);
    let (c, s) = (e.graph.one(One::Cos, turn), e.graph.one(One::Sin, turn));
    let parts = vec![
        e.graph.two(Two::Mul, radius, c),
        e.graph.two(Two::Mul, radius, s),
    ];
    let (low, high) = bounds(&e.graph, radius, Var::THETA);
    let f = compile(&e.graph, &parts, &[Var::THETA]);
    let from = low.unwrap_or(0.0);
    let to = high.unwrap_or_else(|| from + period(&f, from).unwrap_or(6.0 * TAU));
    out.push(Object::Curve { f, from, to });
    Kind::Curve
}

/// After how many whole turns a path repeats.
fn period(f: &Code, from: f64) -> Option<f64> {
    let count = 97;
    let sample = |shift: f64| {
        let at: Vec<f64> = (0..count)
            .map(|i| from + shift + 0.137 + i as f64 * 0.193)
            .collect();
        path(f, &at)
    };
    let first = sample(0.0);
    (1..=6).map(|turns| f64::from(turns) * TAU).find(|turns| {
        first.iter().zip(sample(*turns)).all(|(a, b)| {
            a.iter()
                .zip(b)
                .all(|(a, b)| a.is_nan() && b.is_nan() || (a - b).abs() <= 1e-7 * a.abs().max(1.0))
        })
    })
}

/// Every coordinate of a path at many positions.
pub fn path(f: &Code, at: &[f64]) -> Vec<Vec<f64>> {
    let mut columns = vec![vec![0.0; at.len()]; f.outputs()];
    let mut outputs: Vec<&mut [f64]> = columns.iter_mut().map(Vec::as_mut_slice).collect();
    crate::program::Machine::new(f.clone()).run(&[at], &mut outputs);
    (0..at.len())
        .map(|i| columns.iter().map(|c| c[i]).collect())
        .collect()
}

/// The bounds that a restriction such as {0 < t < 5} puts on a symbol.
fn bounds(graph: &Graph, id: Id, var: Var) -> (Option<f64>, Option<f64>) {
    fn collect(graph: &Graph, id: Id, var: Var, low: &mut Option<f64>, high: &mut Option<f64>) {
        match graph.node(id) {
            Node::Two(Two::And, a, b) => {
                collect(graph, a, var, low, high);
                collect(graph, b, var, low, high);
            }
            Node::Two(Two::Less | Two::LessEqual, a, b) => {
                if graph.node(b) == Node::Var(var)
                    && let Some(value) = graph.value(a)
                {
                    *low = Some(low.map_or(value, |l| l.max(value)));
                }
                if graph.node(a) == Node::Var(var)
                    && let Some(value) = graph.value(b)
                {
                    *high = Some(high.map_or(value, |h| h.min(value)));
                }
            }
            _ => {}
        }
    }
    let (mut low, mut high) = (None, None);
    let mut at = id;
    while let Node::If(condition, inner, hidden) = graph.node(at) {
        if graph.value(hidden).is_some_and(f64::is_nan) {
            collect(graph, condition, var, &mut low, &mut high);
        }
        at = inner;
    }
    (low, high)
}

/// A point, vector, path, field or surface, depending on the symbols of its coordinates.
fn place(e: &mut Eval, ids: &[Id], point: bool, out: &mut Vec<Object>) -> Result<Kind, String> {
    let kind = if point { Kind::Point } else { Kind::Vector };
    let free = ids.iter().fold(0, |mask, id| mask | e.graph.free(*id));
    if !(2..=3).contains(&ids.len()) {
        return Ok(kind);
    }
    if free == 0 {
        let to = e.all_known(ids)?;
        if to.iter().all(|v| v.is_finite()) {
            out.push(if point {
                Object::Point(to)
            } else {
                Object::Vector {
                    from: vec![0.0; to.len()],
                    to,
                }
            });
        }
        return Ok(kind);
    }
    let curved = |mask: u64| free & !mask == 0;
    let spatial = ids.len() == 3;
    // One symbol traces a path. In brackets, x and y describe a field instead.
    let single = [Var::T, Var::THETA, Var::U, Var::V, Var::X, Var::Y, Var::R]
        .into_iter()
        .find(|v| curved(v.mask()));
    if let Some(var) = single
        && (point || !matches!(var, Var::X | Var::Y))
    {
        trace(e, ids, var, out);
        return Ok(Kind::Curve);
    }
    let surface = Var::U.mask() | Var::V.mask();
    if spatial && (curved(surface) || point && curved(X | Y)) {
        let vars = if curved(surface) {
            [Var::U, Var::V]
        } else {
            [Var::X, Var::Y]
        };
        let mut ranges = [(0.0, TAU); 2];
        for (range, var) in ranges.iter_mut().zip(vars) {
            let found: Vec<_> = ids.iter().map(|id| bounds(&e.graph, *id, var)).collect();
            let wavy = ids.iter().any(|id| e.graph.is_wavy(*id, var));
            let default = if wavy {
                (0.0, TAU)
            } else if vars[0] == Var::X {
                (-5.0, 5.0)
            } else {
                (-2.0, 2.0)
            };
            range.0 = found.iter().filter_map(|b| b.0).fold(f64::NAN, f64::max);
            range.1 = found.iter().filter_map(|b| b.1).fold(f64::NAN, f64::min);
            if range.0.is_nan() {
                range.0 = default.0;
            }
            if range.1.is_nan() {
                range.1 = default.1;
            }
        }
        let f = compile(&e.graph, ids, &vars);
        out.push(Object::Patch {
            f,
            u: ranges[0],
            v: ranges[1],
        });
        return Ok(Kind::Surface);
    }
    if free & (X | Y | Z) != 0 {
        let vars = &[Var::X, Var::Y, Var::Z][..ids.len()];
        let allowed = if spatial { X | Y | Z } else { X | Y };
        let ids = settled(e, ids, allowed);
        out.push(Object::Field(compile(&e.graph, &ids, vars)));
        return Ok(Kind::Field);
    }
    // Several parameters: keep t and turn the others into sliders.
    let var = [Var::T, Var::U, Var::V]
        .into_iter()
        .find(|v| free & v.mask() != 0)
        .ok_or("This depends on too many symbols")?;
    let ids = settled(e, ids, var.mask());
    trace(e, &ids, var, out);
    Ok(Kind::Curve)
}

fn trace(e: &mut Eval, ids: &[Id], var: Var, out: &mut Vec<Object>) {
    let f = compile(&e.graph, ids, &[var]);
    let mut range = (None, None);
    for id in ids {
        let found = bounds(&e.graph, *id, var);
        range = (range.0.or(found.0), range.1.or(found.1));
    }
    let wavy = ids.iter().any(|id| e.graph.is_wavy(*id, var));
    let (from, to) = match range {
        (Some(from), Some(to)) => (from, to),
        (low, high) => {
            let start = low.unwrap_or(0.0);
            let default = match (var, wavy) {
                (Var::X | Var::Y, _) => {
                    e.follows_view = true;
                    e.ranges[usize::from(var == Var::Y)]
                }
                (_, true) => (start, start + period(&f, start).unwrap_or(4.0 * PI)),
                (_, false) => (-10.0, 10.0),
            };
            (
                low.unwrap_or(default.0.min(high.unwrap_or(f64::INFINITY) - 1.0)),
                high.unwrap_or(default.1.max(start + 1.0)),
            )
        }
    };
    out.push(Object::Curve { f, from, to });
}

fn shaped(e: &mut Eval, shape: &Shape) -> Object {
    let axes = |count: usize| &[Var::X, Var::Y, Var::Z][..count];
    match shape.clone() {
        Shape::Dot(p) => Object::Point(p),
        Shape::Segment(a, b) => Object::Segment(a, b),
        Shape::Arrow(from, to) => Object::Vector { from, to },
        Shape::Line(at, along) => Object::Line(at, along),
        Shape::Polygon(corners) => Object::Polygon(corners),
        Shape::Path(path) => Object::Path(path),
        Shape::Angle(at, from, to) => Object::Angle { at, from, to },
        Shape::Area {
            above,
            below,
            from,
            to,
        } => Object::Area {
            above: compile(&e.graph, &[above], &[Var::X]),
            below: compile(&e.graph, &[below], &[Var::X]),
            from,
            to,
        },
        Shape::Seam { gap, height } => {
            let parts = settled(e, &[gap, height], X | Y);
            let [gap, height] =
                [parts[0], parts[1]].map(|f| compile(&e.graph, &[f], &[Var::X, Var::Y]));
            Object::Seam { gap, height }
        }
        Shape::Bars(bars) => Object::Bars(bars),
        Shape::Slopes(f) => Object::Slopes(compile(&e.graph, &[f], &[Var::X, Var::Y])),
        Shape::Flow(parts) => {
            let axes = axes(parts.len());
            let allowed = axes.iter().fold(0, |mask, var| mask | var.mask());
            let parts = settled(e, &parts, allowed);
            Object::Flow(compile(&e.graph, &parts, axes))
        }
        Shape::Orbit(parts, start) => Object::Orbit {
            f: compile(&e.graph, &parts, axes(parts.len())),
            start,
        },
        Shape::Curve {
            parts,
            var,
            from,
            to,
        } => Object::Curve {
            f: compile(&e.graph, &parts, &[var]),
            from,
            to,
        },
        Shape::Patch { parts, u, v } => Object::Patch {
            f: compile(&e.graph, &parts, &[Var::U, Var::V]),
            u,
            v,
        },
    }
}

/// A line's result as text, for the command line and for copying.
pub fn text(line: &Line) -> String {
    match (&line.shown, line.number) {
        (Some(_), Some(value)) => crate::format::described(value),
        (Some(shown), None) => crate::write::plain(shown),
        (None, _) => String::new(),
    }
}
