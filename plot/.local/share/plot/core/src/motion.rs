//! Differential equations: y′ = f(x, y) for curves, and x′ = A x for everything that moves.
use crate::{
    eval::{Eval, Outcome, is_equation},
    functions,
    graph::{Id, Var},
    program::{Machine, Program},
    syntax::{Binary, Body, COORDINATES, Expr},
    value::{Shape, Value},
};
use std::sync::Arc;

const VARS: [Var; 3] = [Var::X, Var::Y, Var::Z];
const AXES: [&str; 3] = ["x", "y", "z"];

/// What differential equations say about every position.
enum Motion {
    /// The slope of the curves that solve them.
    Slope(Id),
    /// The velocity along each axis.
    Velocity(Vec<Id>),
}

/// x′ = A x for one letter, or (x′, y′) = (y, −x) for several.
struct Equation<'a> {
    letters: Vec<&'a str>,
    right: &'a Expr,
}
type Names = Vec<(String, Value)>;

fn rate(expr: &Expr) -> Option<&str> {
    match expr {
        Expr::Prime(of, 1) => match &**of {
            Expr::Name(name) => Some(name),
            _ => None,
        },
        _ => None,
    }
}
fn equation<'a>(left: &'a Expr, right: &'a Expr) -> Option<Equation<'a>> {
    let letters = match left {
        Expr::Tuple(all) => all.iter().map(rate).collect(),
        Expr::Matrix(rows) => rows.iter().flatten().map(rate).collect(),
        one => rate(one).map(|letter| vec![letter]),
    }?;
    Some(Equation { letters, right })
}
/// An equation in a list or among the arguments of a function.
fn listed(expr: &Expr) -> Option<Equation<'_>> {
    match expr {
        Expr::Compare(left, chain) if is_equation(expr) => equation(left, &chain[0].1),
        _ => None,
    }
}
/// The letter x and the right side of a line like x′ = A x.
pub fn single(body: &Body) -> Option<(&str, &Expr)> {
    match body {
        Body::Equation(left, right) => rate(left).zip(Some(right)),
        _ => None,
    }
}
fn mentions(expr: &Expr, letter: &str) -> bool {
    expr.any(&mut |e| matches!(e, Expr::Name(name) if name == letter))
}

/// x′ stands on the left, and never within another formula.
fn check(e: &Eval, letters: &[&str], right: &Expr) -> Result<(), String> {
    let known = e.rates.iter().map(|(letter, _)| letter);
    for letter in known.chain(letters) {
        if right.any(&mut |part| rate(part) == Some(letter)) {
            return Err(format!("{letter}′ may only stand on the left"));
        }
    }
    Ok(())
}

fn usage(name: &str) -> String {
    format!("Write {}", functions::find(name).map_or(name, |f| f.usage))
}
fn crowded() -> String {
    "At most 3 equations can belong together".into()
}

/// What a line of differential equations draws, if it is one.
pub fn line(e: &mut Eval, body: &Body) -> Result<Option<Value>, String> {
    let equations: Option<Vec<_>> = match body {
        Body::Equation(left, right) => equation(left, right).map(|one| vec![one]),
        Body::Value(Expr::Tuple(all) | Expr::List(all)) => all.iter().map(listed).collect(),
        _ => None,
    };
    let Some(equations) = equations.filter(|all| !all.is_empty()) else {
        return Ok(None);
    };
    let mut letters = equations.iter().flat_map(|one| &one.letters);
    if !letters.all(|letter| e.is_moving(letter)) {
        return Ok(None);
    }
    let missing = e.missing.clone();
    let shapes = match &equations[..] {
        [one] if one.letters.len() == 1 => shapes(e, one.letters[0], one.right),
        all => system(e, all).map(|parts| vec![Shape::Flow(parts)]),
    };
    if shapes.is_err() {
        // The ω in θ′ = ω may still get an equation of its own, so it is no slider yet.
        e.missing = missing;
    }
    Ok(Some(Value::Drawn(Box::new(Value::Nothing), shapes?)))
}
fn shapes(e: &mut Eval, letter: &str, right: &Expr) -> Result<Vec<Shape>, String> {
    if let Some(shapes) = together(e, letter, right)? {
        return Ok(shapes);
    }
    Ok(vec![match alone(e, letter, right)? {
        Motion::Slope(f) => Shape::Slopes(f),
        Motion::Velocity(parts) => Shape::Flow(parts),
    }])
}

/// The base and the number of a letter like x_1.
fn numbered(letter: &str) -> Option<(&str, usize)> {
    let (base, number) = letter.rsplit_once('_')?;
    let axis = ["1", "2", "3"].iter().position(|n| *n == number)?;
    Some((base, axis))
}
/// The axis of each letter. The axes of x, y and z are clear, as are those of x_1, x_2 and x_3,
/// and other letters take what is left.
fn axes(letters: &[&str]) -> Vec<usize> {
    let mut free: Vec<usize> = (0..letters.len()).collect();
    let own: Vec<Option<usize>> = letters
        .iter()
        .map(|letter| {
            let axis = AXES.iter().position(|name| name == letter);
            let axis = axis.or_else(|| numbered(letter).map(|(_, axis)| axis))?;
            let at = free.iter().position(|other| *other == axis)?;
            Some(free.remove(at))
        })
        .collect();
    let mut free = free.into_iter();
    own.into_iter()
        .map(|axis| axis.or_else(|| free.next()).unwrap_or_default())
        .collect()
}

/// The equations that make one system with a letter's, line by line: those for x and y, and
/// those that use each other's letters.
fn group<'a, 'b: 'a>(
    e: &mut Eval<'b>,
    letter: &'a str,
    right: &'a Expr,
) -> Vec<(&'a str, &'a Expr)> {
    let mut all: Vec<(&str, &Expr)> = e.rates.clone();
    all.retain(|(other, _)| e.is_moving(other));
    for (other, line) in &mut all {
        if *other == letter {
            *line = right;
        }
    }
    let has = |letter: &str| all.iter().any(|(other, _)| *other == letter);
    let kin = |a: &str, b: &str| {
        let axes = [a, b].iter().all(|letter| AXES.contains(letter));
        match (numbered(a), numbered(b)) {
            (Some((a, _)), Some((b, _))) => {
                a == b && has(&format!("{a}_1")) && has(&format!("{a}_2"))
            }
            _ => axes && has("x") && has("y"),
        }
    };
    let mut found: Vec<usize> = all
        .iter()
        .position(|(l, _)| *l == letter)
        .into_iter()
        .collect();
    let mut at = 0;
    while let Some(&(letter, line)) = found.get(at).map(|row| &all[*row]) {
        for (row, (other, theirs)) in all.iter().enumerate() {
            let joined = kin(letter, other) || mentions(line, other) || mentions(theirs, letter);
            if joined && !found.contains(&row) {
                found.push(row);
            }
        }
        at += 1;
    }
    found.sort_unstable();
    found.into_iter().map(|row| all[row]).collect()
}

/// What a line draws for the system that it makes with others, such as x′ = y and y′ = −x.
fn together(e: &mut Eval, letter: &str, right: &Expr) -> Result<Option<Vec<Shape>>, String> {
    let group = group(e, letter, right);
    if group.len() < 2 {
        return Ok(None);
    }
    if group.len() > 3 {
        let whole = alone(e, letter, right);
        return whole.map(|_| None).map_err(|_| crowded());
    }
    let letters: Vec<&str> = group.iter().map(|(letter, _)| *letter).collect();
    let axes = axes(&letters);
    let names = coordinates(e, &letters, &axes);
    let missing = e.missing.clone();
    let mut parts = vec![None; group.len()];
    for ((other, line), axis) in group.iter().zip(&axes) {
        let clean = check(e, &letters, line);
        match clean.and_then(|()| read(e, names.clone(), line)) {
            Ok(Value::Number(id)) => parts[*axis] = Some(id),
            // One of them is a system of its own.
            _ if alone(e, other, line).is_ok() => {
                e.missing = missing;
                return Ok(None);
            }
            _ if *other != letter => return Err(format!("{other}′ has a problem")),
            Ok(value) => {
                return Err(format!(
                    "This needs a number instead of {}",
                    value.describe()
                ));
            }
            Err(problem) => return Err(problem),
        }
    }
    e.system = vec![String::new(); group.len()];
    for (letter, axis) in letters.iter().zip(&axes) {
        e.system[*axis] = (*letter).into();
    }
    // One line draws the picture for all of them.
    let parts: Vec<Id> = parts.into_iter().flatten().collect();
    let first = e.system[0] == letter;
    Ok(Some(
        first.then_some(Shape::Flow(parts)).into_iter().collect(),
    ))
}

/// The velocity that several equations in one place give.
fn system(e: &mut Eval, equations: &[Equation]) -> Result<Vec<Id>, String> {
    let all = equations.iter().flat_map(|one| &one.letters);
    let all: Vec<&str> = all.copied().collect();
    if all.len() > 3 {
        return Err(crowded());
    }
    for (i, letter) in all.iter().enumerate() {
        if all[..i].contains(letter) {
            return Err(format!("There are two equations for {letter}′"));
        }
    }
    let axes = axes(&all);
    let names = coordinates(e, &all, &axes);
    let mut parts = vec![None; all.len()];
    let mut axes = axes.into_iter();
    for Equation { letters, right } in equations {
        check(e, &all, right)?;
        // One letter stands for a number, and several stand for a vector.
        let count = letters.len();
        let before = std::mem::replace(&mut e.moving, if count > 1 { count } else { 0 });
        let value = read(e, names.clone(), right);
        e.moving = before;
        let ids = match value? {
            Value::Number(id) if count == 1 => vec![id],
            Value::Vector(v) | Value::Point(v) if count > 1 && v.len() == count => v,
            other => {
                let wanted = match count {
                    1 => "a number".into(),
                    _ => format!("a vector with {count} entries"),
                };
                return Err(format!(
                    "This needs {wanted} instead of {}",
                    other.describe()
                ));
            }
        };
        for (id, axis) in ids.into_iter().zip(&mut axes) {
            parts[axis] = Some(id);
        }
    }
    let parts: Vec<Id> = parts.into_iter().flatten().collect();
    if parts.len() < 2 {
        return Err("Write these equations as x′ = … and y′ = …".into());
    }
    Ok(parts)
}

/// Read a formula in which some letters have a meaning of their own.
fn read(e: &mut Eval, names: Names, expr: &Expr) -> Outcome {
    let value = e.with(names, |e| e.eval(expr))?;
    e.plain(value)
}
fn coordinates(e: &mut Eval, letters: &[&str], axes: &[usize]) -> Names {
    let named = letters.iter().zip(axes);
    named
        .map(|(letter, axis)| {
            let var = e.graph.var(VARS[*axis]);
            ((*letter).into(), Value::Number(var))
        })
        .collect()
}
/// The names v_1, v_2 and v_3 for the parts of a position v, unless they mean something else.
fn components(e: &mut Eval, letter: &str) -> Names {
    let mut names = vec![];
    for (i, var) in VARS.into_iter().enumerate() {
        let name = format!("{letter}_{}", i + 1);
        if e.global(&name).is_none() {
            names.push((name, Value::Number(e.graph.var(var))));
        }
    }
    names
}

/// What one equation says without others.
fn alone(e: &mut Eval, letter: &str, right: &Expr) -> Result<Motion, String> {
    check(e, &[letter], right)?;
    let missing = e.missing.clone();
    let mut number = false;
    if AXES.contains(&letter) {
        // In x′ = [y, −x], the letters are coordinates.
        let names = components(e, letter);
        let value = read(e, names, right);
        match value {
            Ok(Value::Vector(v) | Value::Point(v)) if (2..=3).contains(&v.len()) => {
                return Ok(Motion::Velocity(v));
            }
            Ok(Value::Number(f)) if letter == "y" => return slope(e, f),
            _ => {}
        }
        number = matches!(value, Ok(Value::Number(_)));
        let plane = AXES
            .iter()
            .any(|axis| *axis != letter && mentions(right, axis));
        match value {
            _ if !plane => {}
            Err(problem) => return Err(problem),
            Ok(_) if number => return Err(incomplete(e, letter, right)),
            Ok(other) => return Err(unfit(&other)),
        }
        e.missing = missing;
    }
    position(e, letter, right).map_err(|problem| {
        if number {
            incomplete(e, letter, right)
        } else {
            problem
        }
    })
}
fn unfit(value: &Value) -> String {
    let value = value.describe();
    format!("This needs a vector with 2 or 3 entries instead of {value}")
}
/// What to say about an equation like x′ = y, which needs another one.
fn incomplete(e: &Eval, letter: &str, right: &Expr) -> String {
    let used = |name: &&str| *name != "t" && *name != letter && mentions(right, name);
    let kin = match numbered(letter) {
        Some((base, 0)) => Some(format!("{base}_2")),
        Some((base, _)) => Some(format!("{base}_1")),
        None if letter == "x" => Some("y".into()),
        None => AXES.contains(&letter).then(|| "x".into()),
    };
    let other = COORDINATES.into_iter().find(used).map(str::to_string);
    let unknown = || match &e.missing[..] {
        [one] => one.split(' ').next().map(str::to_string),
        _ => None,
    };
    match other.or(kin).or_else(unknown) {
        Some(other) => format!("Add {other}′ = … as well"),
        None => "Add the other equation as well".into(),
    }
}

/// The velocity when a letter stands for the position (x, y) or (x, y, z), as in x′ = A x.
fn position(e: &mut Eval, letter: &str, right: &Expr) -> Result<Motion, String> {
    let square = "This needs a matrix with 2 or 3 rows and as many columns";
    let missing = e.missing.clone();
    // Problems that have nothing to do with the number of coordinates help the most.
    let mut problem = (0, String::new());
    for count in [2, 3] {
        e.missing.clone_from(&missing);
        let place = VARS[..count].iter().map(|var| e.graph.var(*var)).collect();
        let mut names = components(e, letter);
        names.push((letter.into(), Value::Vector(place)));
        let before = std::mem::replace(&mut e.moving, count);
        let found = read(e, names, right);
        e.moving = before;
        let (weight, text) = match found {
            Ok(Value::Vector(v) | Value::Point(v)) if v.len() == count => {
                return Ok(Motion::Velocity(v));
            }
            Ok(Value::Vector(v)) if (2..=3).contains(&v.len()) => (1, square.into()),
            Ok(Value::Number(_)) => (3, incomplete(e, letter, right)),
            Ok(other) => (3, unfit(&other)),
            Err(text) if text.ends_with(&format!("by a vector with {count} entries")) => {
                (1, square.into())
            }
            Err(text) if text.contains("entries") => (2, text),
            Err(text) => (3, text),
        };
        if weight > problem.0 {
            problem = (weight, text);
        }
    }
    Err(problem.1)
}

fn slope(e: &mut Eval, f: Id) -> Result<Motion, String> {
    let free = e.graph.free(f);
    // Over time, t takes the place of x.
    let f = if free & Var::T.mask() != 0 && free & Var::X.mask() == 0 {
        let x = e.graph.var(Var::X);
        e.graph.substitute(f, Var::T, x)
    } else {
        f
    };
    if e.graph.free(f) & !(Var::X.mask() | Var::Y.mask()) != 0 {
        return Err("This needs a function of x and y".into());
    }
    Ok(Motion::Slope(f))
}

pub fn slope_field(e: &mut Eval, args: &[Expr]) -> Outcome {
    let [f] = args else {
        return Err(usage("slopefield"));
    };
    let f = e.numeric(f)?;
    let Motion::Slope(f) = slope(e, f)? else {
        return Err(usage("slopefield"));
    };
    Ok(Value::Drawn(
        Box::new(Value::Nothing),
        vec![Shape::Slopes(f)],
    ))
}

/// Follow a differential equation both ways from a point.
pub fn ode(e: &mut Eval, args: &[Expr]) -> Outcome {
    let [given @ .., start] = args else {
        return Err(usage("ode"));
    };
    let equations: Option<Vec<Equation>> = given.iter().map(listed).collect();
    let motion = match (given, equations) {
        ([], _) => return Err(usage("ode")),
        ([_], Some(one)) if one[0].letters.len() == 1 => alone(e, one[0].letters[0], one[0].right)?,
        (_, Some(all)) => Motion::Velocity(system(e, &all)?),
        ([one], None) if !is_equation(one) => right_side(e, one)?,
        _ => return Err("Write this equation as x′ = A x or y′ = f(x, y)".into()),
    };
    let (count, usual) = match &motion {
        Motion::Slope(_) => (2, &[0.0, 1.0][..]),
        Motion::Velocity(parts) => (parts.len(), &[2.0, 1.0, 1.0][..parts.len()]),
    };
    let start = match start {
        Expr::Name(name) if e.is_unknown(name) => {
            e.stand_in(name, usual);
            usual.to_vec()
        }
        start => e.position(start)?,
    };
    if start.len() != count {
        return Err(format!("This needs a point with {count} coordinates"));
    }
    let path = match motion {
        Motion::Slope(f) => Shape::Path(solution(e, f, &start)),
        Motion::Velocity(parts) => {
            let axes = VARS[..count].iter().fold(0, |mask, var| mask | var.mask());
            if parts.iter().any(|part| e.graph.free(*part) & !axes != 0) {
                let axes = if count == 2 { "x and y" } else { "x, y and z" };
                return Err(format!("This may only depend on {axes}"));
            }
            Shape::Orbit(parts, start.clone())
        }
    };
    Ok(Value::Drawn(
        Box::new(Value::Nothing),
        vec![path, Shape::Dot(start)],
    ))
}
/// An equation without its left side: f(x, y) for y′, a matrix A for x′ = A x, or a velocity.
fn right_side(e: &mut Eval, expr: &Expr) -> Result<Motion, String> {
    let missing = e.missing.clone();
    let names = components(e, "x");
    let before = std::mem::replace(&mut e.moving, 2);
    let value = read(e, names, expr);
    e.moving = before;
    match value {
        Ok(Value::Number(f)) => slope(e, f),
        Ok(Value::Matrix(_)) => {
            e.missing = missing;
            let position = Expr::Name("x".into());
            let product = Expr::Binary(Binary::Mul, Box::new(expr.clone()), Box::new(position));
            alone(e, "x", &product)
        }
        Ok(Value::Vector(v) | Value::Point(v)) if (2..=3).contains(&v.len()) => {
            Ok(Motion::Velocity(v))
        }
        Ok(other) => Err(unfit(&other)),
        Err(problem) => Err(problem),
    }
}

/// Follow y′ = f(x, y) both ways from a point.
fn solution(e: &mut Eval, f: Id, start: &[f64]) -> Vec<Vec<f64>> {
    let mut machine = Machine::new(Arc::new(Program::new(&e.graph, &[f], &[Var::X, Var::Y])));
    e.follows_view = true;
    let ((left, right), (low, high)) = (e.ranges[0], e.ranges[1]);
    let (width, height) = (right - left, high - low);
    let mut path = vec![];
    for (end, forward) in [(left - 0.1 * width, false), (right + 0.1 * width, true)] {
        let mut half = vec![(start[0], start[1])];
        let (mut x, mut y) = (start[0], start[1]);
        let step = (end - x) / 1_500.0;
        if (step > 0.0) != forward {
            continue;
        }
        let mut slope = |x: f64, y: f64| machine.at(&[x, y]);
        for _ in 0..1_500 {
            let a = slope(x, y);
            let b = slope(x + step / 2.0, y + step / 2.0 * a);
            let c = slope(x + step / 2.0, y + step / 2.0 * b);
            let d = slope(x + step, y + step * c);
            y += step / 6.0 * (a + 2.0 * b + 2.0 * c + d);
            x += step;
            if !y.is_finite() || y < low - 3.0 * height || y > high + 3.0 * height {
                break;
            }
            half.push((x, y));
        }
        if forward {
            path.extend(half);
        } else {
            half.reverse();
            half.pop();
            path.extend(half);
        }
    }
    path.into_iter().map(|(x, y)| vec![x, y]).collect()
}
