//! Derivatives, integrals, special points and fields.
use crate::{
    algebra::axes,
    eval::{Eval, Outcome},
    functions,
    graph::{Graph, Id, Var, is_endless},
    linalg::Matrix,
    math::{One, Two},
    numeric::{self, Turn},
    program::{Machine, Program},
    syntax::{COORDINATES, Expr},
    value::{Lambda, Shape, Value},
};
use std::{f64::consts::PI, rc::Rc, sync::Arc};

fn usage(name: &str) -> String {
    format!("Write {}", functions::find(name).map_or(name, |f| f.usage))
}

fn number(e: &mut Eval, value: f64) -> Id {
    e.graph.constant(value)
}

pub fn log(e: &mut Eval, args: &[Expr]) -> Outcome {
    match args {
        [x] => {
            let x = e.eval(x)?;
            e.each(x, &mut |g, a| g.one(One::Ln, a))
        }
        [base, x] => {
            let (base, x) = (e.eval(base)?, e.eval(x)?);
            e.zip(x, base, &mut |g, x, base| match g.value(base) {
                Some(2.0) => g.one(One::Log2, x),
                Some(10.0) => g.one(One::Log10, x),
                _ => {
                    let (above, below) = (g.one(One::Ln, x), g.one(One::Ln, base));
                    g.two(Two::Div, above, below)
                }
            })
        }
        _ => Err(usage("log")),
    }
}
pub fn root(e: &mut Eval, args: &[Expr]) -> Outcome {
    let [x, n] = args else {
        // GeoGebra's Root(f) asks where f is zero.
        return roots(e, args);
    };
    let (x, n) = (e.eval(x)?, e.eval(n)?);
    e.zip(x, n, &mut |g, x, n| {
        let unit = g.constant(1.0);
        let power = g.two(Two::Div, unit, n);
        g.two(Two::Pow, x, power)
    })
}
pub fn round(e: &mut Eval, args: &[Expr]) -> Outcome {
    let (x, digits) = match args {
        [x] => (x, 0.0),
        [x, digits] => (x, e.real(digits)?),
        _ => return Err(usage("round")),
    };
    let scale = 10f64.powf(digits);
    let x = e.eval(x)?;
    e.each(x, &mut |g, a| {
        let scale = g.constant(scale);
        let up = g.two(Two::Mul, a, scale);
        let whole = g.one(One::Round, up);
        g.two(Two::Div, whole, scale)
    })
}
pub fn clamp(e: &mut Eval, args: &[Expr]) -> Outcome {
    let [x, low, high] = args else {
        return Err(usage("clamp"));
    };
    let (x, low, high) = (e.eval(x)?, e.numeric(low)?, e.numeric(high)?);
    e.each(x, &mut |g, a| {
        let above = g.two(Two::Max, a, low);
        g.two(Two::Min, above, high)
    })
}
pub fn choose(e: &mut Eval, args: &[Expr]) -> Outcome {
    match args {
        [condition, a, b] => e.choice(condition, |e| e.eval(a), |e| e.eval(b)),
        [condition, a] => e.choice(
            condition,
            |e| e.eval(a),
            |e| Ok(Value::Number(e.graph.constant(f64::NAN))),
        ),
        _ => Err(usage("if")),
    }
}
pub fn lcm(e: &mut Eval, args: &[Expr]) -> Outcome {
    let [a, b] = args else {
        return Err(usage("lcm"));
    };
    let (a, b) = (e.eval(a)?, e.eval(b)?);
    e.zip(a, b, &mut |g, a, b| {
        let product = g.two(Two::Mul, a, b);
        let size = g.one(One::Abs, product);
        let shared = g.two(Two::Gcd, a, b);
        g.two(Two::Div, size, shared)
    })
}
pub fn heaviside(e: &mut Eval, args: &[Expr]) -> Outcome {
    let (x, middle) = match args {
        [x] => (x, e.graph.constant(1.0)),
        [x, middle] => (x, e.numeric(middle)?),
        _ => return Err(usage("heaviside")),
    };
    let x = e.eval(x)?;
    e.each(x, &mut |g, a| {
        let (zero, unit) = (g.constant(0.0), g.constant(1.0));
        let below = g.two(Two::Less, a, zero);
        let at = g.two(Two::Equal, a, zero);
        let rest = g.choose(at, middle, unit);
        g.choose(below, zero, rest)
    })
}
pub fn either(e: &mut Eval, args: &[Expr]) -> Outcome {
    let [a, b] = args else {
        return Err(usage("logical_xor"));
    };
    let (a, b) = (e.eval(a)?, e.eval(b)?);
    e.zip(a, b, &mut |g, a, b| {
        let (a, b) = (g.one(One::Not, a), g.one(One::Not, b));
        g.two(Two::Unequal, a, b)
    })
}
pub fn binomial(e: &mut Eval, args: &[Expr]) -> Outcome {
    let [n, k] = args else {
        return Err(usage("binomial"));
    };
    let (n, k) = (e.numeric(n)?, e.numeric(k)?);
    if let (Some(n), Some(k)) = (e.graph.value(n), e.graph.value(k))
        && n == n.trunc()
        && k == k.trunc()
        && k.abs() < 1e5
    {
        let k = if n >= 0.0 && k > n / 2.0 { n - k } else { k };
        let ways = if k < 0.0 {
            0.0
        } else {
            (0..k as u64).fold(1.0, |w, i| w * (n - i as f64) / (i as f64 + 1.0))
        };
        return Ok(Value::Number(number(e, ways.round())));
    }
    let g = &mut e.graph;
    let unit = g.constant(1.0);
    let rest = g.two(Two::Sub, n, k);
    let mut logs = [n, k, rest].map(|a| {
        let above = g.two(Two::Add, a, unit);
        g.one(One::LnGamma, above)
    });
    logs[0] = g.two(Two::Sub, logs[0], logs[1]);
    logs[0] = g.two(Two::Sub, logs[0], logs[2]);
    Ok(Value::Number(g.one(One::Exp, logs[0])))
}

/// (x − mean) / deviation, with the deviation.
fn standard(e: &mut Eval, args: &[Expr], name: &str) -> Result<(Id, Id), String> {
    if args.is_empty() || args.len() > 3 {
        return Err(usage(name));
    }
    let x = e.numeric(&args[0])?;
    let mean = args
        .get(1)
        .map_or(Ok(e.graph.constant(0.0)), |a| e.numeric(a))?;
    let deviation = args
        .get(2)
        .map_or(Ok(e.graph.constant(1.0)), |a| e.numeric(a))?;
    let distance = e.graph.two(Two::Sub, x, mean);
    Ok((e.graph.two(Two::Div, distance, deviation), deviation))
}
pub fn normal(e: &mut Eval, args: &[Expr]) -> Outcome {
    let (z, deviation) = standard(e, args, "normal")?;
    let g = &mut e.graph;
    let square = g.two(Two::Mul, z, z);
    let half = g.constant(-0.5);
    let inner = g.two(Two::Mul, half, square);
    let bell = g.one(One::Exp, inner);
    let scale = g.constant((2.0 * PI).sqrt());
    let below = g.two(Two::Mul, deviation, scale);
    Ok(Value::Number(g.two(Two::Div, bell, below)))
}
pub fn normal_share(e: &mut Eval, args: &[Expr]) -> Outcome {
    let (z, _) = standard(e, args, "normalcdf")?;
    Ok(Value::Number(functions::share(&mut e.graph, z)))
}

/// A symbol named as an argument.
fn symbol(expr: &Expr) -> Option<Var> {
    match expr {
        Expr::Name(name) => Var::named(name),
        _ => None,
    }
}

pub fn derivative(e: &mut Eval, args: &[Expr]) -> Outcome {
    let (f, var, order) = match args {
        [f] => (f, None, 1.0),
        [f, second] => match symbol(second) {
            Some(var) => (f, Some(var), 1.0),
            None => (f, None, e.real(second)?),
        },
        [f, var, order] => (
            f,
            Some(symbol(var).ok_or_else(|| usage("diff"))?),
            e.real(order)?,
        ),
        _ => return Err(usage("diff")),
    };
    if !(0.0..=20.0).contains(&order) || order != order.trunc() {
        return Err("The order of a derivative is a whole number up to 20".into());
    }
    let value = e.eval(f)?;
    let is_height = Eval::is_height(&value);
    let (mut value, natural) = e.formula_of(value)?;
    let var = var.unwrap_or(natural);
    for _ in 0..order as u32 {
        let mut problem = None;
        let graph = &mut e.graph;
        value = value.map(&mut |id| {
            graph.derivative(id, var).unwrap_or_else(|p| {
                problem = Some(p);
                id
            })
        });
        if let Some(problem) = problem {
            return Err(problem);
        }
    }
    if is_height {
        let params = vec![Var::X, Var::Y];
        return Ok(Value::Function(Rc::new(Lambda::Derived {
            params,
            body: value,
        })));
    }
    Ok(value)
}

pub fn integral(e: &mut Eval, args: &[Expr]) -> Outcome {
    // integral(f, a, b), integral(f, x, a, b) and the running integral(f)
    let (f, var, bounds) = match args {
        [f] => (f, None, None),
        [f, var] if symbol(var).is_some() => (f, symbol(var), None),
        [f, a, b] => (f, None, Some((a, b))),
        [f, var, a, b] => (
            f,
            Some(symbol(var).ok_or_else(|| usage("integral"))?),
            Some((a, b)),
        ),
        _ => return Err(usage("integral")),
    };
    let value = e.eval(f)?;
    let (value, natural) = e.formula_of(value)?;
    let f = e.number(value)?;
    let var = var.unwrap_or(natural);
    let ends = match bounds {
        Some((a, b)) => Some((e.numeric(a)?, e.numeric(b)?)),
        None => None,
    };
    if ends.is_none()
        && let Some(found) = e.graph.antiderivative(f, var)
    {
        return Ok(Value::Number(found));
    }
    let total = e.bind(|e, bound| {
        let symbol = e.graph.var(bound);
        let body = e.graph.substitute(f, var, symbol);
        let (from, to) = match ends {
            Some(ends) => ends,
            None => (e.graph.constant(0.0), e.graph.var(var)),
        };
        Ok(e.graph.integral(body, bound, from, to))
    })?;
    let value = Value::Number(total);
    let Some((from, to)) = ends else {
        return Ok(value);
    };
    match (e.graph.value(from), e.graph.value(to)) {
        (Some(from), Some(to)) if e.graph.free(f) & !var.mask() == 0 => {
            let x = e.graph.var(Var::X);
            let above = e.graph.substitute(f, var, x);
            let below = e.graph.constant(0.0);
            // "f − g" shades what lies between both curves.
            let (above, below) = match e.graph.node(above) {
                crate::graph::Node::Two(Two::Sub, a, b)
                    if matches!(args[0], Expr::Binary(crate::syntax::Binary::Sub, ..))
                        && e.graph.depends(b, Var::X) =>
                {
                    (a, b)
                }
                _ => (above, below),
            };
            let area = Shape::Area {
                above,
                below,
                from: from.min(to),
                to: from.max(to),
            };
            Ok(Value::Drawn(Box::new(value), vec![area]))
        }
        _ => Ok(value),
    }
}

fn compiled(e: &Eval, f: Id, var: Var) -> Arc<Program> {
    Arc::new(Program::new(&e.graph, &[f], &[var]))
}

/// Everything about the formula must be known except its symbol.
fn single(e: &Eval, f: Id, var: Var) -> Result<(), String> {
    if e.graph.free(f) & !var.mask() == 0 {
        Ok(())
    } else {
        Err("This needs a function of one variable".into())
    }
}

/// Write every formula of a value in another way.
fn rewritten(
    e: &mut Eval,
    args: &[Expr],
    name: &str,
    mut way: impl FnMut(&mut Graph, Id) -> Id,
) -> Outcome {
    let [f] = args else { return Err(usage(name)) };
    let value = e.relation(f)?;
    let value = e.plain(value)?;
    Ok(value.map(&mut |id| way(&mut e.graph, id)))
}
pub fn simplify(e: &mut Eval, args: &[Expr]) -> Outcome {
    rewritten(e, args, "simplify", Graph::simplify)
}
pub fn expand(e: &mut Eval, args: &[Expr]) -> Outcome {
    rewritten(e, args, "expand", Graph::expanded)
}
pub fn factor(e: &mut Eval, args: &[Expr]) -> Outcome {
    let [f] = args else {
        return Err(usage("factor"));
    };
    let (f, var) = e.formula(f)?;
    let factored = e
        .graph
        .factored(f, var)
        .ok_or("Only polynomials with one symbol can be factored")?;
    Ok(Value::Number(factored))
}

/// A formula and what follows it, without a symbol in between as in limit(f, x, a).
fn without_symbol<'e>(
    e: &mut Eval,
    args: &'e [Expr],
    name: &str,
) -> Result<(Id, Var, &'e [Expr]), String> {
    let [f, rest @ ..] = args else {
        return Err(usage(name));
    };
    let (f, var) = e.formula(f)?;
    let named = rest
        .first()
        .and_then(symbol)
        .is_some_and(|s| s == var || e.graph.free(f) == 0);
    Ok((f, var, if named { &rest[1..] } else { rest }))
}

pub fn limit(e: &mut Eval, args: &[Expr]) -> Outcome {
    let (f, var, rest) = without_symbol(e, args, "limit")?;
    let [at] = rest else {
        return Err(usage("limit"));
    };
    let at = e.real(at)?;
    single(e, f, var)?;
    match numeric::limit(&compiled(e, f, var), at) {
        Some(value) => Ok(Value::Number(number(e, value))),
        None => Err("The function does not approach one value there".into()),
    }
}

/// The value of a formula at a position, followed by its derivatives there.
fn slopes(e: &mut Eval, f: Id, var: Var, at: Id, count: usize) -> Result<Vec<Id>, String> {
    let mut slope = f;
    let mut found = vec![];
    for k in 0..count {
        if k > 0 {
            slope = e.graph.derivative(slope, var)?;
        }
        found.push(e.graph.substitute(slope, var, at));
        if e.graph.value(found[k]).is_some_and(|v| !v.is_finite()) {
            let crossed = slopes_across_gap(&mut e.graph, f, var, at, count)
                .ok_or("The function has no finite slope there")?;
            return Ok(crossed.into_iter().map(|v| number(e, v)).collect());
        }
    }
    Ok(found)
}

/// The same for quotients such as sin(x)/x where both parts are zero, by dividing power series.
fn slopes_across_gap(graph: &mut Graph, f: Id, var: Var, at: Id, count: usize) -> Option<Vec<f64>> {
    const MOST_ZEROS: usize = 8;
    let powers = |graph: &mut Graph, f: Id, count: usize| {
        let (mut slope, mut scale) = (f, 1.0);
        let mut found = vec![];
        for k in 0..count {
            if k > 0 {
                slope = graph.derivative(slope, var).ok()?;
                scale *= k as f64;
            }
            let value = graph.substitute(slope, var, at);
            found.push(graph.value(value).filter(|v| v.is_finite())? / scale);
        }
        Some(found)
    };
    let is_zero = |power: &f64| power.abs() < 1e-12;
    let mut total = vec![0.0; count];
    for (above, below) in graph.quotients(f) {
        let zeros = powers(graph, below, MOST_ZEROS + 1)?
            .iter()
            .position(|p| !is_zero(p))?;
        let above = powers(graph, above, zeros + count)?;
        let below = powers(graph, below, zeros + count)?;
        if !above[..zeros].iter().all(is_zero) {
            return None;
        }
        let mut divided = vec![];
        for k in 0..count {
            let known: f64 = (0..k).map(|i| divided[i] * below[zeros + k - i]).sum();
            divided.push((above[zeros + k] - known) / below[zeros]);
            total[k] += divided[k];
        }
    }
    let mut scale = 1.0;
    for (k, power) in total.iter_mut().enumerate().skip(1) {
        scale *= k as f64;
        *power *= scale;
    }
    Some(total)
}

pub fn tangent(e: &mut Eval, args: &[Expr]) -> Outcome {
    let [f, at] = args else {
        return Err(usage("tangent"));
    };
    // GeoGebra names the place first.
    let is_formula = |e: &Eval, value: Value| match value {
        Value::Function(_) | Value::Equation(_) => true,
        Value::Number(number) => e.graph.free(number) != 0,
        _ => false,
    };
    let (first, second) = (e.relation(f)?, e.relation(at)?);
    let is_swapped = !is_formula(e, first) && is_formula(e, second);
    let (f, at) = if is_swapped { (at, f) } else { (f, at) };
    let (f, var) = e.formula(f)?;
    // tangent(f, A) uses the point's first coordinate.
    let at = match e.eval(at)?.bare() {
        Value::Point(p) | Value::Vector(p) if !p.is_empty() => p[0],
        other => e.number(other)?,
    };
    let found = slopes(e, f, var, at, 2)?;
    let (height, slope) = (found[0], found[1]);
    let x = e.graph.var(Var::X);
    let distance = e.graph.two(Two::Sub, x, at);
    let rise = e.graph.two(Two::Mul, slope, distance);
    let line = e.graph.two(Two::Add, height, rise);
    let dots = match (e.graph.value(at), e.graph.value(height)) {
        (Some(x), Some(y)) if y.is_finite() => vec![Shape::Dot(vec![x, y])],
        _ => vec![],
    };
    // Written as y = m x + b.
    let shift = e.graph.two(Two::Mul, slope, at);
    let offset = e.graph.two(Two::Sub, height, shift);
    let line = if e.graph.value(slope).is_some() {
        let climb = e.graph.two(Two::Mul, slope, x);
        e.graph.two(Two::Add, climb, offset)
    } else {
        line
    };
    Ok(Value::Drawn(Box::new(Value::Number(line)), dots))
}

pub fn taylor(e: &mut Eval, args: &[Expr]) -> Outcome {
    let (f, var, rest) = without_symbol(e, args, "taylor")?;
    let [at, degree] = rest else {
        return Err(usage("taylor"));
    };
    let (at, degree) = (e.numeric(at)?, e.real(degree)?);
    if !(0.0..=20.0).contains(&degree) || degree != degree.trunc() {
        return Err("Choose a degree from 0 to 20".into());
    }
    let x = e.graph.var(Var::X);
    let distance = e.graph.two(Two::Sub, x, at);
    let mut total = e.graph.constant(0.0);
    let mut scale = 1.0;
    for (k, height) in slopes(e, f, var, at, degree as usize + 1)?
        .into_iter()
        .enumerate()
    {
        if k > 0 {
            scale *= k as f64;
        }
        // Small fractions such as x³/6 stay exact.
        let (above, below) = match e.graph.value(height).and_then(crate::format::fraction) {
            Some((above, below)) => {
                let below = below * scale;
                let shared = crate::math::two(Two::Gcd, above, below).max(1.0);
                (e.graph.constant(above / shared), below / shared)
            }
            None => (height, scale),
        };
        let below = e.graph.constant(below);
        let exponent = e.graph.constant(k as f64);
        let power = e.graph.two(Two::Pow, distance, exponent);
        let term = e.graph.two(Two::Mul, above, power);
        let term = e.graph.two(Two::Div, term, below);
        total = e.graph.two(Two::Add, total, term);
    }
    Ok(Value::Number(total))
}

/// The range that an answer covers: the given one, or what is in view.
fn range(e: &mut Eval, ends: Option<(&Expr, &Expr)>) -> Result<(f64, f64), String> {
    match ends {
        Some((a, b)) => {
            let (a, b) = (e.real(a)?, e.real(b)?);
            Ok((a.min(b), a.max(b)))
        }
        None => {
            e.follows_view = true;
            Ok(e.ranges[0])
        }
    }
}

pub fn zeros(
    e: &mut Eval,
    f: Id,
    var: Var,
    ends: Option<(&Expr, &Expr)>,
) -> Result<Vec<f64>, String> {
    single(e, f, var)?;
    let (from, to) = range(e, ends)?;
    Ok(numeric::roots(&compiled(e, f, var), from, to))
}

fn ends(rest: &[Expr]) -> Option<Option<(&Expr, &Expr)>> {
    match rest {
        [] => Some(None),
        [a, b] => Some(Some((a, b))),
        _ => None,
    }
}

fn dots(e: &mut Eval, found: &[(f64, f64)]) -> Value {
    Value::List(
        found
            .iter()
            .map(|(x, y)| Value::Point(e.constants(&[*x, *y])))
            .collect(),
    )
}

pub fn roots(e: &mut Eval, args: &[Expr]) -> Outcome {
    let (f, rest) = args.split_first().ok_or_else(|| usage("roots"))?;
    let ends = ends(rest).ok_or_else(|| usage("roots"))?;
    let (f, var) = e.formula(f)?;
    let found: Vec<_> = zeros(e, f, var, ends)?
        .into_iter()
        .map(|x| (x, 0.0))
        .collect();
    Ok(dots(e, &found))
}

pub fn extrema(e: &mut Eval, args: &[Expr]) -> Outcome {
    let (f, rest) = args.split_first().ok_or_else(|| usage("extrema"))?;
    let ends = ends(rest).ok_or_else(|| usage("extrema"))?;
    let (f, var) = e.formula(f)?;
    let found = turning_points(e, f, var, ends)?;
    Ok(dots(
        e,
        &found.iter().map(|(x, y, _)| (*x, *y)).collect::<Vec<_>>(),
    ))
}

fn turning_points(
    e: &mut Eval,
    f: Id,
    var: Var,
    ends: Option<(&Expr, &Expr)>,
) -> Result<Vec<(f64, f64, Turn)>, String> {
    single(e, f, var)?;
    let slope = e.graph.derivative(f, var)?;
    let (from, to) = range(e, ends)?;
    Ok(numeric::extrema(
        &compiled(e, f, var),
        &compiled(e, slope, var),
        from,
        to,
    ))
}

pub fn inflections(e: &mut Eval, args: &[Expr]) -> Outcome {
    let (f, rest) = args.split_first().ok_or_else(|| usage("inflections"))?;
    let ends = ends(rest).ok_or_else(|| usage("inflections"))?;
    let (f, var) = e.formula(f)?;
    // The bending changes side where the slope has an extreme.
    let slope = e.graph.derivative(f, var)?;
    let found = turning_points(e, slope, var, ends)?;
    let mut machine = Machine::new(compiled(e, f, var));
    let found: Vec<_> = found
        .iter()
        .map(|(x, ..)| (*x, machine.at(&[*x])))
        .collect();
    Ok(dots(e, &found))
}

pub fn intersect(e: &mut Eval, args: &[Expr]) -> Outcome {
    let [a, b] = args else {
        return Err(usage("intersect"));
    };
    let (a, b) = (e.relation(a)?, e.relation(b)?);
    if let Some(curve) = seam(e, [&a, &b])? {
        return Ok(curve);
    }
    let mut gaps = vec![];
    let mut explicit = vec![];
    for value in [a, b] {
        let gap = match value {
            Value::Equation(gap) => gap,
            other => {
                let (value, var) = e.formula_of(other)?;
                let f = e.number(value)?;
                let (x, y) = (e.graph.var(Var::X), e.graph.var(Var::Y));
                let f = e.graph.substitute(f, var, x);
                e.graph.two(Two::Sub, y, f)
            }
        };
        if e.graph.free(gap) & !(Var::X.mask() | Var::Y.mask()) != 0 {
            return Err("This needs two curves in the plane".into());
        }
        explicit.extend(e.explicit(gap));
        gaps.push(gap);
    }
    if let [f, g] = explicit[..] {
        let gap = e.graph.two(Two::Sub, f, g);
        let mut machine = Machine::new(compiled(e, f, Var::X));
        let found: Vec<_> = zeros(e, gap, Var::X, None)?
            .into_iter()
            .map(|x| (x, machine.at(&[x])))
            .collect();
        return Ok(dots(e, &found));
    }
    e.follows_view = true;
    let found = crate::field::crossings(&e.graph, gaps[0], gaps[1], e.ranges[0], e.ranges[1]);
    Ok(dots(e, &found))
}

/// The curve in space where two surfaces meet, or nothing when neither is a surface.
fn seam(e: &mut Eval, sides: [&Value; 2]) -> Result<Option<Value>, String> {
    let floor = Var::X.mask() | Var::Y.mask();
    let z = e.graph.var(Var::Z);
    let (mut gaps, mut is_deep) = (vec![], false);
    for side in sides {
        let gap = if let Value::Equation(gap) = side {
            *gap
        } else {
            let height = e.number(side.clone())?;
            is_deep |= Eval::is_height(side) || e.graph.free(height) & floor == floor;
            e.graph.two(Two::Sub, z, height)
        };
        is_deep |= matches!(side, Value::Equation(_)) && e.graph.depends(gap, Var::Z);
        gaps.push(gap);
    }
    if !is_deep {
        return Ok(None);
    }
    let mut heights = gaps.iter().map(|gap| e.isolated(*gap, Var::Z));
    let (height, other) = match (heights.next().flatten(), heights.next().flatten()) {
        (Some(height), _) => (height, gaps[1]),
        (None, Some(height)) => (height, gaps[0]),
        (None, None) => return Err("One of these has to say what z is, such as z = x + y".into()),
    };
    let gap = e.graph.substitute(other, Var::Z, height);
    if (e.graph.free(gap) | e.graph.free(height)) & !floor != 0 {
        return Err("This needs two surfaces in x, y and z".into());
    }
    let shape = Shape::Seam { gap, height };
    Ok(Some(Value::Drawn(Box::new(Value::Nothing), vec![shape])))
}

/// The area between two curves. Without ends, it is what they enclose.
pub fn area(e: &mut Eval, args: &[Expr]) -> Outcome {
    let (curves, ends) = match args {
        [f, g] => ([f, g], None),
        [f, g, a, b] => ([f, g], Some((a, b))),
        _ => return Err(usage("area")),
    };
    let x = e.graph.var(Var::X);
    let mut heights = vec![];
    for curve in curves {
        let (f, var) = e.formula(curve)?;
        single(e, f, var)?;
        heights.push(e.graph.substitute(f, var, x));
    }
    let gap = e.graph.two(Two::Sub, heights[0], heights[1]);
    let mut places = zeros(e, gap, Var::X, ends)?;
    if ends.is_some() {
        let (from, to) = range(e, ends)?;
        places.retain(|x| from < *x && *x < to);
        places.insert(0, from);
        places.push(to);
    }
    let [from, .., to] = places[..] else {
        return Err("These meet less than twice in view, so write area(f, g, a, b)".into());
    };
    // Both sides of a crossing count, so they must not cancel out.
    let mut total = 0.0;
    for part in places.windows(2) {
        let [a, b] = [part[0], part[1]].map(|v| e.graph.constant(v));
        let part = e.graph.integral(gap, Var::X, a, b);
        total += e.graph.value(part).unwrap_or(f64::NAN).abs();
    }
    let area = Shape::Area {
        above: heights[0],
        below: heights[1],
        from,
        to,
    };
    let total = Value::Number(e.graph.constant(total));
    Ok(Value::Drawn(Box::new(total), vec![area]))
}

fn folded(e: &mut Eval, args: &[Expr], product: bool) -> Outcome {
    let name = if product { "product" } else { "sum" };
    match args {
        [list] => {
            let value = e.eval(list)?;
            let items = match e.plain(value)? {
                Value::List(items) => items,
                Value::Vector(v) => v.into_iter().map(Value::Number).collect(),
                Value::Matrix(m) => m.data.into_iter().map(Value::Number).collect(),
                other => return Err(format!("This needs a list instead of {}", other.describe())),
            };
            let mut total: Option<Value> = None;
            let op = if product {
                crate::syntax::Binary::Mul
            } else {
                crate::syntax::Binary::Add
            };
            for item in items {
                total = Some(match total {
                    None => item,
                    Some(total) => e.binary(op, total, item)?,
                });
            }
            total.ok_or_else(|| "This list is empty".into())
        }
        [body, Expr::Name(index), from, to] => {
            let (from, to) = (e.numeric(from)?, e.numeric(to)?);
            if let (Some(a), Some(b)) = (e.graph.value(from), e.graph.value(to))
                && is_endless(a, b)
            {
                return Err("This has more than a million terms, so choose a lower end".into());
            }
            e.bind(|e, bound| {
                let symbol = Value::Number(e.graph.var(bound));
                let body = e.with([(index.clone(), symbol)], |e| e.eval(body))?;
                let body = e.plain(body)?;
                let graph = &mut e.graph;
                Ok(body.map(&mut |id| graph.fold(product, id, bound, from, to)))
            })
        }
        _ => Err(usage(name)),
    }
}
pub fn sum(e: &mut Eval, args: &[Expr]) -> Outcome {
    folded(e, args, false)
}
pub fn product(e: &mut Eval, args: &[Expr]) -> Outcome {
    folded(e, args, true)
}

pub fn sequence(e: &mut Eval, args: &[Expr]) -> Outcome {
    let (body, index, from, to, step) = match args {
        [body, Expr::Name(index), from, to] => (body, index, e.real(from)?, e.real(to)?, 1.0),
        [body, Expr::Name(index), from, to, step] => {
            (body, index, e.real(from)?, e.real(to)?, e.real(step)?)
        }
        _ => return Err(usage("seq")),
    };
    let count = ((to - from) / step + 1e-9).floor() + 1.0;
    if !(1.0..=2_000.0).contains(&count) {
        return Err("A list can have 1 to 2000 items".into());
    }
    (0..count as usize)
        .map(|i| {
            let k = Value::Number(e.graph.constant(from + step * i as f64));
            e.with([(index.clone(), k)], |e| e.eval(body))
        })
        .collect::<Result<_, _>>()
        .map(Value::List)
}

pub fn arc_length(e: &mut Eval, args: &[Expr]) -> Outcome {
    let [f, a, b] = args else {
        return Err(usage("arclength"));
    };
    let value = e.eval(f)?;
    let (value, var) = e.formula_of(value)?;
    let (from, to) = (e.numeric(a)?, e.numeric(b)?);
    let parts = match value {
        Value::Number(f) => vec![e.graph.var(var), f],
        Value::Point(p) | Value::Vector(p) => p,
        other => {
            return Err(format!(
                "This needs a curve instead of {}",
                other.describe()
            ));
        }
    };
    let slopes = parts
        .iter()
        .map(|p| e.graph.derivative(*p, var))
        .collect::<Result<Vec<_>, _>>()?;
    let speed = e.length(&slopes);
    e.bind(|e, bound| {
        let symbol = e.graph.var(bound);
        let body = e.graph.substitute(speed, var, symbol);
        Ok(Value::Number(e.graph.integral(body, bound, from, to)))
    })
}

/// A function of position, with the axes that it uses.
fn scalar_field(e: &mut Eval, expr: &Expr) -> Result<(Id, &'static [Var]), String> {
    let f = e.numeric(expr)?;
    let count = if e.graph.depends(f, Var::Z) { 3 } else { 2 };
    Ok((f, axes(count)))
}
fn vector_field(e: &mut Eval, expr: &Expr) -> Result<(Vec<Id>, &'static [Var]), String> {
    let parts = e.coordinates(expr)?;
    let count = parts.len();
    if !(2..=3).contains(&count) {
        return Err("This needs a field with 2 or 3 entries".into());
    }
    Ok((parts, axes(count)))
}
/// Look at a result at one position when a point follows the function.
fn at_point(e: &mut Eval, value: Value, point: Option<&Expr>, vars: &[Var]) -> Outcome {
    let Some(point) = point else {
        return Ok(value);
    };
    let point = e.coordinates(point)?;
    let mut value = value;
    for (var, by) in vars.iter().zip(&point) {
        let graph = &mut e.graph;
        value = value.map(&mut |id| graph.substitute(id, *var, *by));
    }
    // A slope is easiest to read where it applies.
    if let Value::Vector(v) = &value
        && let (Ok(from), Ok(v)) = (e.all_known(&point), e.all_known(v))
        && from.len() == v.len()
    {
        let to = from.iter().zip(&v).map(|(a, b)| a + b).collect();
        return Ok(Value::Drawn(Box::new(value), vec![Shape::Arrow(from, to)]));
    }
    Ok(value)
}

pub fn gradient(e: &mut Eval, args: &[Expr]) -> Outcome {
    let (f, point) = args.split_first().ok_or_else(|| usage("grad"))?;
    let (f, vars) = scalar_field(e, f)?;
    let parts = vars
        .iter()
        .map(|v| e.graph.derivative(f, *v))
        .collect::<Result<_, _>>()?;
    at_point(e, Value::Vector(parts), point.first(), vars)
}
pub fn divergence(e: &mut Eval, args: &[Expr]) -> Outcome {
    let (f, point) = args.split_first().ok_or_else(|| usage("divergence"))?;
    let (parts, vars) = vector_field(e, f)?;
    let mut total = e.graph.constant(0.0);
    for (part, var) in parts.iter().zip(vars) {
        let slope = e.graph.derivative(*part, *var)?;
        total = e.graph.two(Two::Add, total, slope);
    }
    let total = e.graph.simplify(total);
    at_point(e, Value::Number(total), point.first(), vars)
}
pub fn curl(e: &mut Eval, args: &[Expr]) -> Outcome {
    let (f, point) = args.split_first().ok_or_else(|| usage("curl"))?;
    let (parts, vars) = vector_field(e, f)?;
    let mut turn = |i: usize, j: usize| -> Result<Id, String> {
        let a = e.graph.derivative(parts[j], vars[i])?;
        let b = e.graph.derivative(parts[i], vars[j])?;
        let gap = e.graph.two(Two::Sub, a, b);
        Ok(e.graph.simplify(gap))
    };
    let value = if parts.len() == 2 {
        Value::Number(turn(0, 1)?)
    } else {
        Value::Vector(vec![turn(1, 2)?, turn(2, 0)?, turn(0, 1)?])
    };
    at_point(e, value, point.first(), vars)
}
pub fn laplacian(e: &mut Eval, args: &[Expr]) -> Outcome {
    let (f, point) = args.split_first().ok_or_else(|| usage("laplacian"))?;
    let (f, vars) = scalar_field(e, f)?;
    let mut total = e.graph.constant(0.0);
    for var in vars {
        let slope = e.graph.derivative(f, *var)?;
        let bend = e.graph.derivative(slope, *var)?;
        total = e.graph.two(Two::Add, total, bend);
    }
    let total = e.graph.simplify(total);
    at_point(e, Value::Number(total), point.first(), vars)
}
pub fn jacobian(e: &mut Eval, args: &[Expr]) -> Outcome {
    let (f, point) = args.split_first().ok_or_else(|| usage("jacobian"))?;
    let (parts, vars) = vector_field(e, f)?;
    let mut data = vec![];
    for part in &parts {
        for var in vars {
            data.push(e.graph.derivative(*part, *var)?);
        }
    }
    let m = Matrix {
        rows: parts.len(),
        cols: vars.len(),
        data,
    };
    at_point(e, Value::Matrix(m), point.first(), vars)
}
pub fn hessian(e: &mut Eval, args: &[Expr]) -> Outcome {
    let (f, point) = args.split_first().ok_or_else(|| usage("hessian"))?;
    let (f, vars) = scalar_field(e, f)?;
    let mut data = vec![];
    for a in vars {
        let slope = e.graph.derivative(f, *a)?;
        for b in vars {
            data.push(e.graph.derivative(slope, *b)?);
        }
    }
    let m = Matrix {
        rows: vars.len(),
        cols: vars.len(),
        data,
    };
    at_point(e, Value::Matrix(m), point.first(), vars)
}

/// Symbols that may name a parameter.
pub fn parameter(expr: &Expr) -> Result<Var, String> {
    match expr {
        Expr::Name(name) if COORDINATES.contains(&name.as_str()) => {
            Var::named(name).ok_or("Unknown symbol".into())
        }
        _ => Err("Name the parameter with one of t, u, v, x or y".into()),
    }
}
