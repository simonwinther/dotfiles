//! What formulas evaluate to. Numbers are nodes of a graph, so a value may depend on x.
use crate::{
    functions::Function,
    graph::{Graph, Id, Var},
    linalg::Matrix,
    syntax::Expr,
};
use std::rc::Rc;

#[derive(Clone, Debug)]
pub enum Value {
    Number(Id),
    Point(Vec<Id>),
    Vector(Vec<Id>),
    Matrix(Matrix<Id>),
    List(Vec<Value>),
    Function(Rc<Lambda>),
    /// Everything where this formula is zero.
    Equation(Id),
    /// A value that brings its own picture, such as an area or an angle.
    Drawn(Box<Value>, Vec<Shape>),
    /// Only a picture.
    Nothing,
}

#[derive(Debug)]
pub enum Lambda {
    User {
        name: String,
        params: Vec<String>,
        body: Expr,
    },
    Builtin(&'static Function),
    /// A value whose symbols are its parameters.
    Derived {
        params: Vec<Var>,
        body: Value,
    },
}

pub type Position = Vec<f64>;

#[derive(Clone, Debug)]
pub enum Shape {
    Dot(Position),
    Segment(Position, Position),
    Arrow(Position, Position),
    /// A straight line in space, through a position along a direction.
    Line(Position, Position),
    Polygon(Vec<Position>),
    Path(Vec<Position>),
    /// The corner, and the directions in radians between which the arc runs.
    Angle(Position, f64, f64),
    /// Between two formulas in x, or under one.
    Area {
        above: Id,
        below: Id,
        from: f64,
        to: f64,
    },
    /// Where two surfaces meet: above the places in the plane where the gap between them is zero.
    Seam {
        gap: Id,
        height: Id,
    },
    /// Left edge, right edge and height.
    Bars(Vec<(f64, f64, f64)>),
    Slopes(Id),
    /// Everything moves with this velocity.
    Flow(Vec<Id>),
    /// The path of what starts at a position and moves with this velocity.
    Orbit(Vec<Id>, Position),
    Curve {
        parts: Vec<Id>,
        var: Var,
        from: f64,
        to: f64,
    },
    Patch {
        parts: Vec<Id>,
        u: (f64, f64),
        v: (f64, f64),
    },
}

impl Value {
    /// The value without its picture.
    pub fn bare(self) -> Self {
        match self {
            Value::Drawn(value, _) => value.bare(),
            other => other,
        }
    }

    pub fn describe(&self) -> String {
        match self {
            Value::Number(_) => "a number".into(),
            Value::Point(p) => format!("a point with {} coordinates", p.len()),
            Value::Vector(v) => format!("a vector with {} entries", v.len()),
            Value::Matrix(m) => format!("a {} × {} matrix", m.rows, m.cols),
            Value::List(_) => "a list".into(),
            Value::Function(_) => "a function".into(),
            Value::Equation(_) => "an equation".into(),
            Value::Drawn(value, _) => value.describe(),
            Value::Nothing => "a drawing".into(),
        }
    }

    /// Every number inside, for looking at their symbols together.
    pub fn numbers(&self) -> Vec<Id> {
        match self {
            Value::Number(id) | Value::Equation(id) => vec![*id],
            Value::Point(ids) | Value::Vector(ids) => ids.clone(),
            Value::Matrix(m) => m.data.clone(),
            Value::List(items) => items.iter().flat_map(Value::numbers).collect(),
            Value::Drawn(value, _) => value.numbers(),
            Value::Function(_) | Value::Nothing => vec![],
        }
    }
    pub fn free(&self, graph: &Graph) -> u64 {
        self.numbers()
            .into_iter()
            .fold(0, |mask, id| mask | graph.free(id))
    }

    /// The same value with each number replaced.
    pub fn map(self, f: &mut impl FnMut(Id) -> Id) -> Self {
        let mut all = |ids: Vec<Id>| ids.into_iter().map(&mut *f).collect::<Vec<_>>();
        match self {
            Value::Number(id) => Value::Number(f(id)),
            Value::Equation(id) => Value::Equation(f(id)),
            Value::Point(ids) => Value::Point(all(ids)),
            Value::Vector(ids) => Value::Vector(all(ids)),
            Value::Matrix(m) => Value::Matrix(Matrix {
                data: all(m.data),
                ..m
            }),
            Value::List(items) => Value::List(items.into_iter().map(|v| v.map(f)).collect()),
            Value::Drawn(value, _) => value.map(f),
            other => other,
        }
    }
}
