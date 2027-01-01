//! Vector and matrix functions.
use crate::{
    eval::{Eval, Outcome},
    graph::{Id, Var},
    linalg::{Matrix, Real},
    math::{One, Two},
    syntax::Expr,
    value::{Shape, Value},
};

type Ids = Matrix<Id>;

fn only<'e, const N: usize>(args: &'e [Expr], usage: &str) -> Result<&'e [Expr; N], String> {
    args.try_into().map_err(|_| format!("Write {usage}"))
}

impl Eval<'_> {
    pub fn dot(&mut self, a: &[Id], b: &[Id]) -> Id {
        let mut total = self.graph.constant(0.0);
        for (a, b) in a.iter().zip(b) {
            let part = self.graph.two(Two::Mul, *a, *b);
            total = self.graph.two(Two::Add, total, part);
        }
        total
    }
    pub fn length(&mut self, v: &[Id]) -> Id {
        let two = self.graph.constant(2.0);
        let mut total = self.graph.constant(0.0);
        for a in v {
            let square = self.graph.two(Two::Pow, *a, two);
            total = self.graph.two(Two::Add, total, square);
        }
        self.graph.one(One::Sqrt, total)
    }
    pub fn scaled(&mut self, v: &[Id], by: Id) -> Vec<Id> {
        v.iter().map(|a| self.graph.two(Two::Mul, by, *a)).collect()
    }

    pub fn times(&mut self, a: &Ids, b: &Ids) -> Result<Ids, String> {
        if a.cols != b.rows {
            return Err(format!(
                "A {} × {} matrix cannot be multiplied by a {} × {} matrix",
                a.rows, a.cols, b.rows, b.cols
            ));
        }
        let mut data = Vec::with_capacity(a.rows * b.cols);
        for r in 0..a.rows {
            let row = a.row(r);
            for c in 0..b.cols {
                data.push(self.dot(&row, &b.column(c)));
            }
        }
        Ok(Matrix {
            rows: a.rows,
            cols: b.cols,
            data,
        })
    }

    pub fn transposed(&mut self, value: Value) -> Outcome {
        match self.plain(value)? {
            Value::Matrix(m) if m.rows == 1 => Ok(Value::Vector(m.data)),
            Value::Matrix(m) => Ok(Value::Matrix(m.transposed())),
            Value::Vector(v) | Value::Point(v) => Ok(Value::Matrix(Matrix {
                rows: 1,
                cols: v.len(),
                data: v,
            })),
            other => Err(format!(
                "This needs a matrix instead of {}",
                other.describe()
            )),
        }
    }

    fn square(&self, m: &Ids) -> Result<(), String> {
        if m.is_square() {
            Ok(())
        } else {
            Err(format!(
                "This needs a square matrix, and this one is {} × {}",
                m.rows, m.cols
            ))
        }
    }

    /// Numbers when every entry is known.
    fn reals(&self, m: &Ids) -> Option<Real> {
        let data = self.all_known(&m.data).ok()?;
        Some(Matrix {
            rows: m.rows,
            cols: m.cols,
            data,
        })
    }

    pub fn determinant(&mut self, m: &Ids) -> Result<Id, String> {
        self.square(m)?;
        if let Some(real) = self.reals(m) {
            return Ok(self.graph.constant(real.determinant()));
        }
        if m.rows > 5 {
            return Err("Determinants with symbols work up to 5 × 5".into());
        }
        let whole = self.expanded(m);
        Ok(self.graph.simplify(whole))
    }

    /// Expansion along the first row.
    fn expanded(&mut self, m: &Ids) -> Id {
        match m.rows {
            0 => self.graph.constant(1.0),
            1 => m.at(0, 0),
            n => {
                let mut total = self.graph.constant(0.0);
                for c in 0..n {
                    let minor = self.minor(m, 0, c);
                    let part = self.graph.two(Two::Mul, m.at(0, c), minor);
                    let op = if c % 2 == 0 { Two::Add } else { Two::Sub };
                    total = self.graph.two(op, total, part);
                }
                total
            }
        }
    }
    fn minor(&mut self, m: &Ids, row: usize, col: usize) -> Id {
        let n = m.rows - 1;
        let minor = Matrix::new(n, n, |r, c| {
            m.at(r + usize::from(r >= row), c + usize::from(c >= col))
        });
        self.expanded(&minor)
    }

    fn inverted(&mut self, m: &Ids) -> Result<Ids, String> {
        self.square(m)?;
        if let Some(real) = self.reals(m) {
            let inverse = real
                .inverse()
                .ok_or("This matrix has no inverse, since its determinant is 0")?;
            return Ok(Matrix {
                rows: m.rows,
                cols: m.cols,
                data: self.constants(&inverse.data),
            });
        }
        if m.rows > 4 {
            return Err("Inverses with symbols work up to 4 × 4".into());
        }
        let whole = self.expanded(m);
        let mut data = vec![];
        for r in 0..m.rows {
            for c in 0..m.cols {
                let minor = self.minor(m, c, r);
                let signed = if (r + c) % 2 == 0 {
                    minor
                } else {
                    self.graph.one(One::Neg, minor)
                };
                let entry = self.graph.two(Two::Div, signed, whole);
                data.push(self.graph.simplify(entry));
            }
        }
        Ok(Matrix {
            rows: m.rows,
            cols: m.cols,
            data,
        })
    }

    pub fn matrix_power(&mut self, m: &Ids, power: f64) -> Result<Ids, String> {
        self.square(m)?;
        if power != power.trunc() || power.abs() > 1000.0 {
            return Err("A matrix needs a whole power".into());
        }
        let mut base = if power < 0.0 {
            self.inverted(m)?
        } else {
            m.clone()
        };
        let unit = Real::identity(m.rows);
        let mut result = Matrix {
            rows: m.rows,
            cols: m.cols,
            data: self.constants(&unit.data),
        };
        let mut left = power.abs() as u32;
        while left > 0 {
            if left & 1 == 1 {
                result = self.times(&result, &base)?;
            }
            left >>= 1;
            if left > 0 {
                base = self.times(&base, &base)?;
            }
        }
        Ok(result)
    }

    pub fn crossed(&mut self, a: &[Id], b: &[Id]) -> Outcome {
        let g = &mut self.graph;
        let mut part = |i: usize, j: usize| {
            let left = g.two(Two::Mul, a[i], b[j]);
            let right = g.two(Two::Mul, a[j], b[i]);
            g.two(Two::Sub, left, right)
        };
        match (a.len(), b.len()) {
            (3, 3) => Ok(Value::Vector(vec![part(1, 2), part(2, 0), part(0, 1)])),
            (2, 2) => Ok(Value::Number(part(0, 1))),
            _ => Err("The cross product needs two vectors with 3 entries".into()),
        }
    }

    pub fn solved(&mut self, m: &Ids, b: &[Id]) -> Outcome {
        if b.len() != m.rows {
            return Err(format!("The vector needs {} entries", m.rows));
        }
        if let (Some(m), Ok(b)) = (self.reals(m), self.all_known(b)) {
            let found = m
                .solve(&b)
                .ok_or("These equations have no single solution")?;
            return Ok(Value::Vector(self.constants(&found)));
        }
        let inverse = self.inverted(m)?;
        let column = Matrix {
            rows: b.len(),
            cols: 1,
            data: b.to_vec(),
        };
        Ok(Value::Vector(self.times(&inverse, &column)?.data))
    }
}

pub fn dot(e: &mut Eval, args: &[Expr]) -> Outcome {
    let [a, b] = only(args, "dot(u, v)")?;
    let (a, b) = (e.coordinates(a)?, e.coordinates(b)?);
    if a.len() != b.len() {
        return Err("Both vectors need the same number of entries".into());
    }
    Ok(Value::Number(e.dot(&a, &b)))
}
pub fn cross(e: &mut Eval, args: &[Expr]) -> Outcome {
    let [a, b] = only(args, "cross(u, v)")?;
    let (a, b) = (e.coordinates(a)?, e.coordinates(b)?);
    e.crossed(&a, &b)
}
pub fn norm(e: &mut Eval, args: &[Expr]) -> Outcome {
    let [v] = only(args, "norm(v)")?;
    let value = e.eval(v)?;
    let entries = match e.plain(value)? {
        Value::Number(number) => vec![number],
        Value::Matrix(m) => m.data,
        _ => e.coordinates(v)?,
    };
    Ok(Value::Number(e.length(&entries)))
}
/// Lists have a number of items instead, as in GeoGebra.
pub fn length(e: &mut Eval, args: &[Expr]) -> Outcome {
    let [v] = only(args, "length(v)")?;
    let value = e.eval(v)?;
    if matches!(e.plain(value)?, Value::List(_)) {
        return crate::geometry::count(e, args);
    }
    norm(e, args)
}
pub fn unit(e: &mut Eval, args: &[Expr]) -> Outcome {
    let [v] = only(args, "unit(v)")?;
    let v = e.coordinates(v)?;
    let length = e.length(&v);
    if e.graph.value(length) == Some(0.0) {
        return Err("A vector of length 0 has no direction".into());
    }
    Ok(Value::Vector(
        v.iter()
            .map(|a| e.graph.two(Two::Div, *a, length))
            .collect(),
    ))
}
pub fn project(e: &mut Eval, args: &[Expr]) -> Outcome {
    let [u, v] = only(args, "proj(u, v)")?;
    let (u, v) = (e.coordinates(u)?, e.coordinates(v)?);
    if u.len() != v.len() {
        return Err("Both vectors need the same number of entries".into());
    }
    let (along, size) = (e.dot(&u, &v), e.dot(&v, &v));
    let scale = e.graph.two(Two::Div, along, size);
    let shadow = e.scaled(&v, scale);
    let picture = match (e.all_known(&u), e.all_known(&shadow)) {
        (Ok(u), Ok(shadow)) if (2..=3).contains(&u.len()) => {
            let origin = vec![0.0; u.len()];
            vec![
                Shape::Arrow(origin, shadow.clone()),
                Shape::Segment(u, shadow),
            ]
        }
        _ => return Ok(Value::Vector(shadow)),
    };
    Ok(Value::Drawn(Box::new(Value::Vector(shadow)), picture))
}
pub fn perpendicular(e: &mut Eval, args: &[Expr]) -> Outcome {
    let [v] = only(args, "perp(v)")?;
    match e.coordinates(v)?[..] {
        [x, y] => Ok(Value::Vector(vec![e.graph.one(One::Neg, y), x])),
        _ => Err("Only a vector with 2 entries has one perpendicular direction".into()),
    }
}
pub fn softmax(e: &mut Eval, args: &[Expr]) -> Outcome {
    let [v] = only(args, "softmax(v)")?;
    let v = e.coordinates(v)?;
    let grown: Vec<_> = v.iter().map(|a| e.graph.one(One::Exp, *a)).collect();
    let mut total = e.graph.constant(0.0);
    for a in &grown {
        total = e.graph.two(Two::Add, total, *a);
    }
    Ok(Value::Vector(
        grown
            .iter()
            .map(|a| e.graph.two(Two::Div, *a, total))
            .collect(),
    ))
}

pub fn determinant(e: &mut Eval, args: &[Expr]) -> Outcome {
    let [m] = only(args, "det(A)")?;
    let m = e.matrix(m)?;
    let value = Value::Number(e.determinant(&m)?);
    // The parallelogram that the unit square turns into.
    match e.reals(&m) {
        Some(m) if m.rows == 2 => {
            let (a, b) = (m.column(0), m.column(1));
            let corner = vec![a[0] + b[0], a[1] + b[1]];
            Ok(Value::Drawn(
                Box::new(value),
                vec![Shape::Polygon(vec![vec![0.0, 0.0], a, corner, b])],
            ))
        }
        _ => Ok(value),
    }
}
pub fn inverse(e: &mut Eval, args: &[Expr]) -> Outcome {
    let [m] = only(args, "inv(A)")?;
    let m = e.matrix(m)?;
    Ok(Value::Matrix(e.inverted(&m)?))
}
pub fn transpose(e: &mut Eval, args: &[Expr]) -> Outcome {
    let [m] = only(args, "transpose(A)")?;
    let m = e.eval(m)?;
    e.transposed(m)
}
pub fn trace(e: &mut Eval, args: &[Expr]) -> Outcome {
    let [m] = only(args, "trace(A)")?;
    let m = e.matrix(m)?;
    e.square(&m)?;
    let mut total = e.graph.constant(0.0);
    for i in 0..m.rows {
        total = e.graph.two(Two::Add, total, m.at(i, i));
    }
    Ok(Value::Number(total))
}
pub fn rank(e: &mut Eval, args: &[Expr]) -> Outcome {
    let [m] = only(args, "rank(A)")?;
    let rank = e.real_matrix(m)?.rank();
    Ok(Value::Number(e.graph.constant(rank as f64)))
}
pub fn reduced(e: &mut Eval, args: &[Expr]) -> Outcome {
    let [m] = only(args, "rref(A)")?;
    let m = e.real_matrix(m)?.reduced().0;
    Ok(e.constant_matrix(&m))
}

/// Where several equations hold together.
fn system(e: &mut Eval, equations: &[Expr]) -> Outcome {
    let mut gaps = vec![];
    for equation in equations {
        if let Value::Equation(gap) = e.relation(equation)? {
            gaps.push(gap);
        }
    }
    let used = gaps.iter().fold(0, |all, gap| all | e.graph.free(*gap));
    let vars: Vec<Var> = Var::NAMED
        .iter()
        .map(|(var, _)| *var)
        .filter(|var| used & var.mask() != 0)
        .collect();
    let zero = e.graph.constant(0.0);
    let mut rows = Real::new(gaps.len(), vars.len() + 1, |_, _| 0.0);
    for (row, gap) in gaps.into_iter().enumerate() {
        let mut rest = gap;
        for (col, var) in vars.iter().enumerate() {
            let slope = e.graph.derivative(gap, *var)?;
            let Some(slope) = e.graph.value(slope) else {
                // Curves that are not straight can still meet in the plane.
                return match (equations.len(), &vars[..]) {
                    (2, [Var::X, Var::Y]) => crate::calculus::intersect(e, equations),
                    _ => Err(
                        "Several equations with powers or products need to be two, in x and y"
                            .into(),
                    ),
                };
            };
            rows.set(row, col, slope);
            rest = e.graph.substitute(rest, *var, zero);
        }
        rows.set(
            row,
            vars.len(),
            -e.graph
                .value(rest)
                .ok_or("These equations have an unknown symbol")?,
        );
    }
    let (reduced, pivots) = rows.reduced();
    if pivots.contains(&vars.len()) {
        return Err("These equations contradict each other".into());
    }
    if pivots.len() < vars.len() {
        return Err("These equations have more than one solution".into());
    }
    let found: Vec<f64> = (0..vars.len())
        .map(|row| reduced.at(row, vars.len()))
        .collect();
    let found = e.constants(&found);
    Ok(if let [only] = found[..] {
        Value::Number(only)
    } else {
        Value::Point(found)
    })
}

pub fn solve(e: &mut Eval, args: &[Expr]) -> Outcome {
    let equations = if let [Expr::List(items)] = args {
        items
    } else {
        args
    };
    if equations.len() > 1 && equations.iter().all(crate::eval::is_equation) {
        return system(e, equations);
    }
    // solve(x² = 4) and solve(x² = 4, x)
    if let Some(equation @ Expr::Compare(..)) = args.first()
        && let Value::Equation(gap) = e.relation(equation)?
    {
        let (gap, var) = e.formula_of(Value::Number(gap))?;
        let gap = e.number(gap)?;
        let found = crate::calculus::zeros(e, gap, var, None)?;
        return Ok(Value::List(
            found
                .iter()
                .map(|x| Value::Number(e.graph.constant(*x)))
                .collect(),
        ));
    }
    let [m, b] = only(args, "solve(A, b) or solve(x² = 4)")?;
    let m = e.matrix(m)?;
    let b = e.coordinates(b)?;
    e.solved(&m, &b)
}

fn square_reals(e: &mut Eval, expr: &Expr) -> Result<Real, String> {
    let m = e.matrix(expr)?;
    e.square(&m)?;
    Ok(Matrix {
        rows: m.rows,
        cols: m.cols,
        data: e.all_known(&m.data)?,
    })
}

pub fn eigenvalues(e: &mut Eval, args: &[Expr]) -> Outcome {
    let [m] = only(args, "eigenvalues(A)")?;
    let values = square_reals(e, m)?.eigenvalues();
    // Complex pairs are written as points in the complex plane.
    let complex = values.iter().any(|(_, im)| *im != 0.0);
    Ok(Value::List(
        values
            .into_iter()
            .map(|(re, im)| {
                if complex {
                    Value::Point(e.constants(&[re, im]))
                } else {
                    Value::Number(e.graph.constant(re))
                }
            })
            .collect(),
    ))
}
pub fn eigenvectors(e: &mut Eval, args: &[Expr]) -> Outcome {
    let [m] = only(args, "eigenvectors(A)")?;
    let found = square_reals(e, m)?.eigenvectors();
    if found.is_empty() {
        return Err("This matrix turns every direction, so it has no real eigenvectors".into());
    }
    let vectors = found.into_iter().flat_map(|(_, directions)| directions);
    Ok(Value::List(
        vectors.map(|v| Value::Vector(e.constants(&v))).collect(),
    ))
}
pub fn null_space(e: &mut Eval, args: &[Expr]) -> Outcome {
    let [m] = only(args, "nullspace(A)")?;
    let found = e.real_matrix(m)?.null_space();
    if found.is_empty() {
        return Err("Only the zero vector is sent to zero".into());
    }
    Ok(Value::List(
        found
            .iter()
            .map(|v| Value::Vector(e.constants(v)))
            .collect(),
    ))
}

pub fn lu(e: &mut Eval, args: &[Expr]) -> Outcome {
    let [m] = only(args, "lu(A)")?;
    let (p, l, u, _) = e.real_matrix(m)?.lu();
    Ok(Value::List(
        [p, l, u].iter().map(|m| e.constant_matrix(m)).collect(),
    ))
}
pub fn qr(e: &mut Eval, args: &[Expr]) -> Outcome {
    let [m] = only(args, "qr(A)")?;
    let (q, r) = e.real_matrix(m)?.qr();
    Ok(Value::List(
        [q, r].iter().map(|m| e.constant_matrix(m)).collect(),
    ))
}
pub fn svd(e: &mut Eval, args: &[Expr]) -> Outcome {
    let [m] = only(args, "svd(A)")?;
    let (u, s, v) = e.real_matrix(m)?.svd();
    let s = Real::new(s.len(), s.len(), |r, c| if r == c { s[r] } else { 0.0 });
    Ok(Value::List(
        [u, s, v].iter().map(|m| e.constant_matrix(m)).collect(),
    ))
}

pub fn identity(e: &mut Eval, args: &[Expr]) -> Outcome {
    let [n] = only(args, "identity(n)")?;
    let n = e.real(n)?;
    if !(1.0..=30.0).contains(&n) || n != n.trunc() {
        return Err("Choose a size from 1 to 30".into());
    }
    Ok(e.constant_matrix(&Real::identity(n as usize)))
}
pub fn diagonal(e: &mut Eval, args: &[Expr]) -> Outcome {
    let entries = match args {
        [one] => match e.coordinates(one) {
            Ok(entries) => entries,
            Err(_) => vec![e.numeric(one)?; 2],
        },
        _ => args
            .iter()
            .map(|a| e.numeric(a))
            .collect::<Result<_, _>>()?,
    };
    if entries.is_empty() {
        return Err("Write diag(a, b, …)".into());
    }
    let zero = e.graph.constant(0.0);
    let n = entries.len();
    Ok(Value::Matrix(Matrix::new(n, n, |r, c| {
        if r == c { entries[r] } else { zero }
    })))
}
pub fn rotation(e: &mut Eval, args: &[Expr]) -> Outcome {
    let [angle] = only(args, "rotation(angle)")?;
    let angle = e.numeric(angle)?;
    let (c, s) = (e.graph.one(One::Cos, angle), e.graph.one(One::Sin, angle));
    let minus = e.graph.one(One::Neg, s);
    Ok(Value::Matrix(Matrix {
        rows: 2,
        cols: 2,
        data: vec![c, minus, s, c],
    }))
}
pub fn reflection(e: &mut Eval, args: &[Expr]) -> Outcome {
    let [angle] = only(args, "reflection(angle)")?;
    let angle = e.numeric(angle)?;
    let two = e.graph.constant(2.0);
    let double = e.graph.two(Two::Mul, two, angle);
    let (c, s) = (e.graph.one(One::Cos, double), e.graph.one(One::Sin, double));
    let minus = e.graph.one(One::Neg, c);
    Ok(Value::Matrix(Matrix {
        rows: 2,
        cols: 2,
        data: vec![c, s, s, minus],
    }))
}
pub fn shear(e: &mut Eval, args: &[Expr]) -> Outcome {
    let [by] = only(args, "shear(a)")?;
    let by = e.numeric(by)?;
    let (zero, unit) = (e.graph.constant(0.0), e.graph.constant(1.0));
    Ok(Value::Matrix(Matrix {
        rows: 2,
        cols: 2,
        data: vec![unit, by, zero, unit],
    }))
}

/// The symbols of a field or function of several variables.
pub fn axes(count: usize) -> &'static [Var] {
    &[Var::X, Var::Y, Var::Z][..count.min(3)]
}
