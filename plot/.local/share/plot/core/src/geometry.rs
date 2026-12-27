//! Shapes, measurements and lists of data.
use crate::{
    calculus::parameter,
    eval::{Eval, Outcome},
    functions,
    graph::{Id, Var},
    linalg::Matrix,
    math::{One, Two},
    syntax::Expr,
    value::{Shape, Value},
};
use std::f64::consts::PI;

fn usage(name: &str) -> String {
    format!("Write {}", functions::find(name).map_or(name, |f| f.usage))
}
fn drawn(value: Value, shapes: Vec<Shape>) -> Outcome {
    Ok(Value::Drawn(Box::new(value), shapes))
}
fn number(e: &mut Eval, value: f64) -> Value {
    Value::Number(e.graph.constant(value))
}
fn less(a: &[f64], b: &[f64]) -> Vec<f64> {
    a.iter().zip(b).map(|(a, b)| a - b).collect()
}
fn length(v: &[f64]) -> f64 {
    v.iter().map(|x| x * x).sum::<f64>().sqrt()
}
fn alike(points: &[Vec<f64>]) -> Result<usize, String> {
    let size = points.first().map_or(0, Vec::len);
    if points.iter().all(|p| p.len() == size) {
        Ok(size)
    } else {
        Err("These points have different numbers of coordinates".into())
    }
}

pub fn point(e: &mut Eval, args: &[Expr]) -> Outcome {
    match args {
        [one] => Ok(Value::Point(e.coordinates(one)?)),
        _ => args
            .iter()
            .map(|a| e.numeric(a))
            .collect::<Result<_, _>>()
            .map(Value::Point),
    }
}
pub fn vector(e: &mut Eval, args: &[Expr]) -> Outcome {
    if let [one] = args
        && let Value::Point(p) | Value::Vector(p) = e.eval(one)?.bare()
    {
        return Ok(Value::Vector(p));
    }
    let [a, b] = args else {
        return args
            .iter()
            .map(|a| e.numeric(a))
            .collect::<Result<_, _>>()
            .map(Value::Vector);
    };
    let (first, second) = (e.eval(a)?.bare(), e.eval(b)?.bare());
    match (first, second) {
        (Value::Number(a), Value::Number(b)) => Ok(Value::Vector(vec![a, b])),
        (Value::Point(from) | Value::Vector(from), second) => {
            // vector(A, v) places v at A, and vector(A, B) leads from A to B.
            let (to, moves) = match second {
                Value::Point(to) => (to, false),
                Value::Vector(v) => (v, true),
                other => {
                    return Err(format!(
                        "This needs a point instead of {}",
                        other.describe()
                    ));
                }
            };
            if from.len() != to.len() {
                return Err("Both ends need the same number of coordinates".into());
            }
            let v: Vec<Id> = if moves {
                to.clone()
            } else {
                to.iter()
                    .zip(&from)
                    .map(|(b, a)| e.graph.two(Two::Sub, *b, *a))
                    .collect()
            };
            let (start, step) = (e.all_known(&from)?, e.all_known(&v)?);
            let end = start.iter().zip(&step).map(|(a, b)| a + b).collect();
            drawn(Value::Vector(v), vec![Shape::Arrow(start, end)])
        }
        _ => Err(usage("vector")),
    }
}

/// Between two vectors, or at the middle one of three points.
pub fn angle(e: &mut Eval, args: &[Expr]) -> Outcome {
    let (corner, a, b) = match args {
        [v] => {
            let v = e.position(v)?;
            let mut axis = vec![0.0; v.len()];
            axis[0] = 1.0;
            (vec![0.0; v.len()], axis, v)
        }
        [a, b] => {
            let (a, b) = (e.position(a)?, e.position(b)?);
            (vec![0.0; a.len()], a, b)
        }
        [a, corner, b] => {
            let (a, corner, b) = (e.position(a)?, e.position(corner)?, e.position(b)?);
            alike(&[a.clone(), corner.clone(), b.clone()])?;
            let (a, b) = (less(&a, &corner), less(&b, &corner));
            (corner, a, b)
        }
        _ => return Err(usage("angle")),
    };
    alike(&[a.clone(), b.clone()])?;
    let size = length(&a) * length(&b);
    if size == 0.0 {
        return Err("A vector of length 0 has no direction".into());
    }
    let along: f64 = a.iter().zip(&b).map(|(a, b)| a * b).sum();
    let turn = (along / size).clamp(-1.0, 1.0).acos();
    let value = number(e, turn);
    if a.len() != 2 {
        return Ok(value);
    }
    let start = a[1].atan2(a[0]);
    let sweep = if a[0] * b[1] - a[1] * b[0] >= 0.0 {
        turn
    } else {
        -turn
    };
    drawn(value, vec![Shape::Angle(corner, start, start + sweep)])
}

pub fn components(e: &mut Eval, args: &[Expr]) -> Outcome {
    let [v] = args else {
        return Err(usage("components"));
    };
    let v = e.position(v)?;
    let mut corner = vec![0.0; v.len()];
    let mut shapes = vec![];
    let mut parts = vec![];
    for i in 0..v.len() {
        let mut next = corner.clone();
        next[i] = v[i];
        if v[i] != 0.0 {
            shapes.push(Shape::Arrow(corner.clone(), next.clone()));
        }
        corner = next;
        let mut part = vec![0.0; v.len()];
        part[i] = v[i];
        parts.push(Value::Vector(e.constants(&part)));
    }
    drawn(Value::List(parts), shapes)
}

pub fn span(e: &mut Eval, args: &[Expr]) -> Outcome {
    let [u, v] = args else {
        return Err(usage("span"));
    };
    let (u, v) = (e.position(u)?, e.position(v)?);
    let size = alike(&[u.clone(), v.clone()])?;
    let area = if size == 2 {
        (u[0] * v[1] - u[1] * v[0]).abs()
    } else {
        length(&[
            u[1] * v[2] - u[2] * v[1],
            u[2] * v[0] - u[0] * v[2],
            u[0] * v[1] - u[1] * v[0],
        ])
    };
    let far = u.iter().zip(&v).map(|(a, b)| a + b).collect();
    let value = number(e, area);
    drawn(
        value,
        vec![Shape::Polygon(vec![vec![0.0; size], u, far, v])],
    )
}

pub fn segment(e: &mut Eval, args: &[Expr]) -> Outcome {
    let [a, b] = args else {
        return Err(usage("segment"));
    };
    let (a, b) = (e.position(a)?, e.position(b)?);
    alike(&[a.clone(), b.clone()])?;
    let value = number(e, length(&less(&b, &a)));
    drawn(value, vec![Shape::Segment(a, b)])
}
pub fn midpoint(e: &mut Eval, args: &[Expr]) -> Outcome {
    let [a, b] = args else {
        return Err(usage("midpoint"));
    };
    let (a, b) = (e.coordinates(a)?, e.coordinates(b)?);
    if a.len() != b.len() {
        return Err("Both points need the same number of coordinates".into());
    }
    let two = e.graph.constant(2.0);
    let middle = a.iter().zip(&b).map(|(a, b)| {
        let sum = e.graph.two(Two::Add, *a, *b);
        e.graph.two(Two::Div, sum, two)
    });
    Ok(Value::Point(middle.collect()))
}

/// line(A, B) and line(A, v)
pub fn line(e: &mut Eval, args: &[Expr]) -> Outcome {
    let [a, b] = args else {
        return Err(usage("line"));
    };
    let second = e.eval(b)?.bare();
    let (a, b) = (e.position(a)?, e.position(b)?);
    alike(&[a.clone(), b.clone()])?;
    let direction = if matches!(second, Value::Vector(_)) {
        b
    } else {
        less(&b, &a)
    };
    if length(&direction) == 0.0 {
        return Err("A line needs two different points".into());
    }
    if a.len() == 3 {
        return drawn(Value::Nothing, vec![Shape::Line(a, direction)]);
    }
    if direction[0] == 0.0 {
        let (x, at) = (e.graph.var(Var::X), e.graph.constant(a[0]));
        return Ok(Value::Equation(e.graph.two(Two::Sub, x, at)));
    }
    let slope = e.graph.constant(direction[1] / direction[0]);
    let offset = e.graph.constant(a[1] - a[0] * direction[1] / direction[0]);
    let (x, y) = (e.graph.var(Var::X), e.graph.var(Var::Y));
    let rise = e.graph.two(Two::Mul, slope, x);
    let height = e.graph.two(Two::Add, rise, offset);
    Ok(Value::Equation(e.graph.two(Two::Sub, y, height)))
}

/// circle(A, radius) and circle(A, B), and the same for spheres
/// The center of the circle through three points in the plane.
fn center_between(e: &mut Eval, points: [&Expr; 3]) -> Result<Vec<Id>, String> {
    let mut sides = [vec![], vec![], vec![]];
    for (point, side) in points.into_iter().zip(&mut sides) {
        *side = e.coordinates(point)?;
        if side.len() != 2 {
            return Err("A circle goes through three points in the plane".into());
        }
    }
    let [a, b, c] = &sides;
    let g = &mut e.graph;
    // The lines halfway between A and the others are where p · q = |q|² / 2, seen from A.
    let mut from_a = |p: &[Id]| {
        let q = [0, 1].map(|k| g.two(Two::Sub, p[k], a[k]));
        let squares = q.map(|q| g.two(Two::Mul, q, q));
        let half = g.constant(0.5);
        let square = g.two(Two::Add, squares[0], squares[1]);
        (q, g.two(Two::Mul, half, square))
    };
    let ((b, half_b), (c, half_c)) = (from_a(b), from_a(c));
    let mut crossed = |a, b, c, d| {
        let (left, right) = (g.two(Two::Mul, a, d), g.two(Two::Mul, b, c));
        g.two(Two::Sub, left, right)
    };
    let whole = crossed(b[0], b[1], c[0], c[1]);
    let parts = [
        crossed(half_b, b[1], half_c, c[1]),
        crossed(b[0], half_b, c[0], half_c),
    ];
    if g.value(whole) == Some(0.0) {
        return Err("These points lie on one line".into());
    }
    let place = |k: usize| {
        let way = g.two(Two::Div, parts[k], whole);
        g.two(Two::Add, a[k], way)
    };
    Ok([0, 1].map(place).to_vec())
}

pub fn circle(e: &mut Eval, args: &[Expr]) -> Outcome {
    let (center, radius) = match args {
        [center, radius] => (e.coordinates(center)?, radius),
        [a, b, c] => (center_between(e, [a, b, c])?, a),
        _ => return Err(usage("circle")),
    };
    if !(2..=3).contains(&center.len()) {
        return Err("The center needs 2 or 3 coordinates".into());
    }
    let radius = match e.eval(radius)?.bare() {
        Value::Point(b) | Value::Vector(b) if b.len() == center.len() => {
            let way: Vec<Id> = b
                .iter()
                .zip(&center)
                .map(|(b, a)| e.graph.two(Two::Sub, *b, *a))
                .collect();
            e.length(&way)
        }
        other => e.number(other)?,
    };
    let two = e.graph.constant(2.0);
    let mut total = e.graph.constant(0.0);
    for (var, at) in [Var::X, Var::Y, Var::Z].into_iter().zip(&center) {
        let var = e.graph.var(var);
        let distance = e.graph.two(Two::Sub, var, *at);
        let square = e.graph.two(Two::Pow, distance, two);
        total = e.graph.two(Two::Add, total, square);
    }
    let square = e.graph.two(Two::Pow, radius, two);
    Ok(Value::Equation(e.graph.two(Two::Sub, total, square)))
}

pub fn polygon(e: &mut Eval, args: &[Expr]) -> Outcome {
    let corners = match args {
        [one] => match e.eval(one)?.bare() {
            Value::List(items) => items
                .iter()
                .map(|i| e.all_known(&i.numbers()))
                .collect::<Result<Vec<_>, _>>()?,
            _ => return Err(usage("polygon")),
        },
        // As in GeoGebra, a number asks for equal sides.
        [a, b, count] if matches!(e.eval(count)?.bare(), Value::Number(_)) => {
            let (a, b, count) = (e.position(a)?, e.position(b)?, e.real(count)?);
            if a.len() != 2 || b.len() != 2 || !(3.0..=100.0).contains(&count) {
                return Err("Write polygon(A, B, n) with two points in the plane and n ≥ 3".into());
            }
            let (sin, cos) = (std::f64::consts::TAU / count.trunc()).sin_cos();
            let mut way = [b[0] - a[0], b[1] - a[1]];
            let mut corners = vec![a, b];
            while corners.len() < count as usize {
                way = [cos * way[0] - sin * way[1], sin * way[0] + cos * way[1]];
                let last = &corners[corners.len() - 1];
                corners.push(vec![last[0] + way[0], last[1] + way[1]]);
            }
            corners
        }
        _ => args
            .iter()
            .map(|a| e.position(a))
            .collect::<Result<Vec<_>, _>>()?,
    };
    if corners.len() < 3 {
        return Err("A polygon needs at least 3 points".into());
    }
    alike(&corners)?;
    // The area vector covers flat polygons in space too.
    let at = |i: usize, k: usize| corners[i % corners.len()].get(k).copied().unwrap_or(0.0);
    let turn = |a: usize, b: usize| {
        (0..corners.len())
            .map(|i| at(i, a) * at(i + 1, b) - at(i + 1, a) * at(i, b))
            .sum::<f64>()
            / 2.0
    };
    let area = length(&[turn(0, 1), turn(1, 2), turn(2, 0)]);
    let value = number(e, area);
    drawn(value, vec![Shape::Polygon(corners)])
}

pub fn plane(e: &mut Eval, args: &[Expr]) -> Outcome {
    let (at, normal) = match args {
        [a, n] => (e.position(a)?, e.position(n)?),
        [a, b, c] => {
            let (a, b, c) = (e.position(a)?, e.position(b)?, e.position(c)?);
            if [&a, &b, &c].iter().any(|p| p.len() != 3) {
                return Err("A plane needs points with 3 coordinates".into());
            }
            let (u, v) = (less(&b, &a), less(&c, &a));
            let n = vec![
                u[1] * v[2] - u[2] * v[1],
                u[2] * v[0] - u[0] * v[2],
                u[0] * v[1] - u[1] * v[0],
            ];
            (a, n)
        }
        _ => return Err(usage("plane")),
    };
    if at.len() != 3 || normal.len() != 3 {
        return Err("A plane needs points with 3 coordinates".into());
    }
    if length(&normal) == 0.0 {
        return Err("These points lie on one line, so they fix no plane".into());
    }
    if normal[2] == 0.0 {
        // An upright plane has no z, so its equation would read as a line.
        let size = length(&normal);
        let mut parts = vec![];
        for (at, along) in [(at[0], -normal[1] / size), (at[1], normal[0] / size)] {
            let (at, along, u) = (
                e.graph.constant(at),
                e.graph.constant(along),
                e.graph.var(Var::U),
            );
            let step = e.graph.two(Two::Mul, along, u);
            parts.push(e.graph.two(Two::Add, at, step));
        }
        parts.push(e.graph.var(Var::V));
        let far = 100.0;
        return drawn(
            Value::Nothing,
            vec![Shape::Patch {
                parts,
                u: (-far, far),
                v: (-far, far),
            }],
        );
    }
    let mut total = e.graph.constant(0.0);
    for (i, var) in [Var::X, Var::Y, Var::Z].into_iter().enumerate() {
        let var = e.graph.var(var);
        let n = e.graph.constant(normal[i]);
        let part = e.graph.two(Two::Mul, n, var);
        total = e.graph.two(Two::Add, total, part);
    }
    let level = e
        .graph
        .constant(at.iter().zip(&normal).map(|(a, n)| a * n).sum());
    Ok(Value::Equation(e.graph.two(Two::Sub, total, level)))
}

fn parts(e: &mut Eval, expr: &Expr, vars: &[Var]) -> Result<Vec<Id>, String> {
    let parts = match e.eval(expr)?.bare() {
        Value::Function(f) => e.open(&f)?.numbers(),
        other => other.numbers(),
    };
    let known = vars.iter().fold(0, |mask, v| mask | v.mask());
    if parts.iter().any(|p| e.graph.free(*p) & !known != 0) {
        return Err("Only the named parameters may appear here".into());
    }
    Ok(parts)
}
/// GeoGebra lists the coordinates one by one, which are a tuple here.
fn gathered(args: &[Expr], count: usize) -> Option<(Expr, &[Expr])> {
    let (body, rest) = args.split_at_checked(args.len().checked_sub(count)?)?;
    match body {
        [] => None,
        [body] => Some((body.clone(), rest)),
        parts => Some((Expr::Tuple(parts.to_vec()), rest)),
    }
}

pub fn curve(e: &mut Eval, args: &[Expr]) -> Outcome {
    let Some((body, [var, from, to])) = gathered(args, 3) else {
        return Err(usage("curve"));
    };
    let (var, from, to) = (parameter(var)?, e.real(from)?, e.real(to)?);
    let parts = parts(e, &body, &[var])?;
    if !(2..=3).contains(&parts.len()) {
        return Err("The moving point needs 2 or 3 coordinates".into());
    }
    drawn(
        Value::Nothing,
        vec![Shape::Curve {
            parts,
            var,
            from: from.min(to),
            to: from.max(to),
        }],
    )
}
pub fn surface(e: &mut Eval, args: &[Expr]) -> Outcome {
    let Some((body, [u, a, b, v, c, d])) = gathered(args, 6) else {
        return Err(usage("surface"));
    };
    let vars = [parameter(u)?, parameter(v)?];
    let ranges = ((e.real(a)?, e.real(b)?), (e.real(c)?, e.real(d)?));
    let parts = parts(e, &body, &vars)?;
    if parts.len() != 3 {
        return Err("A surface needs 3 coordinates".into());
    }
    // Shapes always use u and v, going through symbols that no formula has.
    let mut parts = parts;
    for (from, to) in [
        (vars[0], Var(56)),
        (vars[1], Var(57)),
        (Var(56), Var::U),
        (Var(57), Var::V),
    ] {
        let to = e.graph.var(to);
        parts = parts
            .iter()
            .map(|p| e.graph.substitute(*p, from, to))
            .collect();
    }
    drawn(
        Value::Nothing,
        vec![Shape::Patch {
            parts,
            u: ranges.0,
            v: ranges.1,
        }],
    )
}

/// Every number in the arguments: a list, a vector, or the arguments themselves.
fn items(e: &mut Eval, args: &[Expr], name: &str) -> Result<Vec<Id>, String> {
    let mut found = vec![];
    for arg in args {
        let value = e.eval(arg)?;
        match e.plain(value)? {
            Value::Number(id) => found.push(id),
            Value::Vector(v) | Value::Point(v) => found.extend(v),
            Value::Matrix(m) => found.extend(m.data),
            Value::List(list) => {
                for item in list {
                    found.push(e.number(item)?);
                }
            }
            other => return Err(format!("This needs a list instead of {}", other.describe())),
        }
    }
    if found.is_empty() {
        Err(usage(name))
    } else {
        Ok(found)
    }
}
fn extreme(e: &mut Eval, args: &[Expr], op: Two, name: &str) -> Outcome {
    // Several lists compare item by item, as numpy's minimum and maximum do.
    if args.len() == 2 {
        let (a, b) = (e.eval(&args[0])?, e.eval(&args[1])?);
        return e.zip(a, b, &mut |g, a, b| g.two(op, a, b));
    }
    let found = items(e, args, name)?;
    let first = found[0];
    Ok(Value::Number(
        found[1..].iter().fold(first, |a, b| e.graph.two(op, a, *b)),
    ))
}
pub fn least(e: &mut Eval, args: &[Expr]) -> Outcome {
    extreme(e, args, Two::Min, "min")
}
pub fn most(e: &mut Eval, args: &[Expr]) -> Outcome {
    extreme(e, args, Two::Max, "max")
}

fn average(e: &mut Eval, items: &[Id]) -> Id {
    let mut total = e.graph.constant(0.0);
    for item in items {
        total = e.graph.two(Two::Add, total, *item);
    }
    let count = e.graph.constant(items.len() as f64);
    e.graph.two(Two::Div, total, count)
}
pub fn mean(e: &mut Eval, args: &[Expr]) -> Outcome {
    let items = items(e, args, "mean")?;
    Ok(Value::Number(average(e, &items)))
}
fn spread(e: &mut Eval, args: &[Expr], name: &str) -> Result<Id, String> {
    let items = items(e, args, name)?;
    let middle = average(e, &items);
    let two = e.graph.constant(2.0);
    let squares: Vec<_> = items
        .iter()
        .map(|item| {
            let gap = e.graph.two(Two::Sub, *item, middle);
            e.graph.two(Two::Pow, gap, two)
        })
        .collect();
    Ok(average(e, &squares))
}
pub fn variance(e: &mut Eval, args: &[Expr]) -> Outcome {
    spread(e, args, "variance").map(Value::Number)
}
pub fn deviation(e: &mut Eval, args: &[Expr]) -> Outcome {
    let variance = spread(e, args, "std")?;
    Ok(Value::Number(e.graph.one(One::Sqrt, variance)))
}
fn sorted(e: &mut Eval, args: &[Expr], name: &str) -> Result<Vec<f64>, String> {
    let ids = items(e, args, name)?;
    let mut values = e.all_known(&ids)?;
    values.sort_by(f64::total_cmp);
    Ok(values)
}
pub fn median(e: &mut Eval, args: &[Expr]) -> Outcome {
    let values = sorted(e, args, "median")?;
    let middle = values.len() / 2;
    let value = if values.len() % 2 == 1 {
        values[middle]
    } else {
        0.5 * (values[middle - 1] + values[middle])
    };
    Ok(number(e, value))
}
pub fn sort(e: &mut Eval, args: &[Expr]) -> Outcome {
    let values = sorted(e, args, "sort")?;
    Ok(Value::List(
        values.into_iter().map(|v| number(e, v)).collect(),
    ))
}
pub fn count(e: &mut Eval, args: &[Expr]) -> Outcome {
    let [list] = args else {
        return Err(usage("count"));
    };
    let value = e.eval(list)?;
    let count = match e.plain(value)? {
        Value::List(items) => items.len(),
        other => other.numbers().len(),
    };
    Ok(number(e, count as f64))
}
pub fn element(e: &mut Eval, args: &[Expr]) -> Outcome {
    let [list, at @ ..] = args else {
        return Err(usage("element"));
    };
    if at.is_empty() {
        return Err(usage("element"));
    }
    e.eval(&Expr::Index(Box::new(list.clone()), at.to_vec()))
}
pub fn histogram(e: &mut Eval, args: &[Expr]) -> Outcome {
    let (list, bins) = match args {
        [list] => (list, None),
        [list, bins] => (list, Some(e.real(bins)?)),
        _ => return Err(usage("histogram")),
    };
    let values = sorted(e, std::slice::from_ref(list), "histogram")?;
    let bins = bins
        .unwrap_or((values.len() as f64).sqrt().ceil())
        .clamp(1.0, 500.0) as usize;
    let (low, high) = (values[0], values[values.len() - 1]);
    let width = if high > low {
        (high - low) / bins as f64
    } else {
        1.0
    };
    let mut heights = vec![0.0; bins];
    for value in &values {
        heights[(((value - low) / width) as usize).min(bins - 1)] += 1.0;
    }
    let bars = heights.into_iter().enumerate().map(|(i, h)| {
        let left = low + width * i as f64;
        (left, left + width, h)
    });
    drawn(Value::Nothing, vec![Shape::Bars(bars.collect())])
}
pub fn linspace(e: &mut Eval, args: &[Expr]) -> Outcome {
    let [a, b, n] = args else {
        return Err(usage("linspace"));
    };
    let (a, b, n) = (e.real(a)?, e.real(b)?, e.real(n)?);
    if !(1.0..=2_000.0).contains(&n) {
        return Err("A list can have 1 to 2000 items".into());
    }
    let last = (n - 1.0).max(1.0);
    Ok(Value::List(
        (0..n as usize)
            .map(|i| number(e, a + (b - a) * i as f64 / last))
            .collect(),
    ))
}

/// Points from a list, from a matrix with one point per row, or from two lists.
fn scattered(e: &mut Eval, args: &[Expr], name: &str) -> Result<Vec<Vec<Id>>, String> {
    match args {
        [one] => {
            let value = e.eval(one)?;
            match e.plain(value)? {
                Value::List(items) => Ok(items.iter().map(Value::numbers).collect()),
                Value::Matrix(m) if (2..=3).contains(&m.cols) => {
                    Ok((0..m.rows).map(|r| m.row(r)).collect())
                }
                other => Err(format!(
                    "This needs a list of points instead of {}",
                    other.describe()
                )),
            }
        }
        [xs, ys] => {
            let (xs, ys) = (
                items(e, std::slice::from_ref(xs), name)?,
                items(e, std::slice::from_ref(ys), name)?,
            );
            if xs.len() != ys.len() {
                return Err("Both lists need the same length".into());
            }
            Ok(xs.into_iter().zip(ys).map(|(x, y)| vec![x, y]).collect())
        }
        _ => Err(usage(name)),
    }
}
pub fn points(e: &mut Eval, args: &[Expr]) -> Outcome {
    Ok(Value::List(
        scattered(e, args, "points")?
            .into_iter()
            .map(Value::Point)
            .collect(),
    ))
}

pub fn fit(e: &mut Eval, args: &[Expr]) -> Outcome {
    let (data, degree) = match args {
        [data] => (data, 1.0),
        [data, degree] => (data, e.real(degree)?),
        _ => return Err(usage("fit")),
    };
    let points = scattered(e, std::slice::from_ref(data), "fit")?;
    let points = points
        .iter()
        .map(|p| e.all_known(p))
        .collect::<Result<Vec<_>, _>>()?;
    let size = degree as usize + 1;
    if !(0.0..=12.0).contains(&degree) || points.len() < size || points.iter().any(|p| p.len() != 2)
    {
        return Err(format!(
            "A polynomial of degree {degree} needs at least {size} points in the plane"
        ));
    }
    // Centered and scaled positions keep high powers accurate.
    let middle = points.iter().map(|p| p[0]).sum::<f64>() / points.len() as f64;
    let scale = points
        .iter()
        .map(|p| (p[0] - middle).abs())
        .fold(0.0, f64::max)
        .max(1e-300);
    let m = Matrix::new(points.len(), size, |r, c| {
        ((points[r][0] - middle) / scale).powi(c as i32)
    });
    let (q, r) = m.qr();
    let target = q
        .transposed()
        .apply(&points.iter().map(|p| p[1]).collect::<Vec<_>>());
    let weights = r
        .solve(&target)
        .ok_or("Several points share the same x, so choose a lower degree")?;
    // Expand (x − middle) / scale again so the result reads as an ordinary polynomial.
    let mut plain = vec![0.0; size];
    for (k, weight) in weights.iter().enumerate() {
        let mut ways = 1.0;
        for j in (0..=k).rev() {
            plain[j] += weight / scale.powi(k as i32) * ways * (-middle).powi((k - j) as i32);
            ways *= j as f64 / (k - j + 1) as f64;
        }
    }
    let x = e.graph.var(Var::X);
    let mut total = e.graph.constant(0.0);
    for (k, weight) in plain.iter().enumerate().rev() {
        let (weight, exponent) = (
            e.graph.constant(crate::linalg::tidy(*weight)),
            e.graph.constant(k as f64),
        );
        let power = e.graph.two(Two::Pow, x, exponent);
        let term = e.graph.two(Two::Mul, weight, power);
        total = e.graph.two(Two::Add, total, term);
    }
    Ok(Value::Number(total))
}

/// An angle in radians for reading: exact where possible, and in degrees.
pub fn degrees(turn: f64) -> f64 {
    turn * 180.0 / PI
}
