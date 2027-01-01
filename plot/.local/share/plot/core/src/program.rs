//! Formulas compiled for drawing: a list of steps that runs on many positions at once.
use crate::{
    graph::{Graph, Id, Node, Var, is_endless},
    math::{self, Area, One, Two},
};
use std::{
    cell::RefCell,
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

/// Ends work whose result is no longer wanted. What it leaves behind is incomplete, so whoever
/// raises it throws the result away.
#[derive(Clone, Debug, Default)]
pub struct Stop(Arc<AtomicBool>);

thread_local! {
    static LISTENING: RefCell<Stop> = RefCell::default();
}

impl Stop {
    pub fn raise(&self) {
        self.0.store(true, Ordering::Relaxed);
    }
    pub fn lower(&self) {
        self.0.store(false, Ordering::Relaxed);
    }
    pub fn is_raised(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
    /// Let this end the work on the current thread.
    pub fn listen(&self) {
        LISTENING.set(self.clone());
    }
    /// What ends the work on the current thread, to pass it on to threads that help.
    pub fn current() -> Self {
        LISTENING.with_borrow(Self::clone)
    }
}

pub fn stopped() -> bool {
    LISTENING.with_borrow(Stop::is_raised)
}

/// How many positions one pass evaluates.
pub const LANES: usize = 64;
type Lane = [f64; LANES];
type Register = u32;

#[derive(Clone, Debug, PartialEq)]
enum Step {
    One(One, Register),
    Two(Two, Register, Register),
    Square(Register),
    Cube(Register),
    Power(Register, i32),
    If(Register, Register, Register),
    Integral {
        inner: usize,
        from: Register,
        to: Register,
    },
    Fold {
        product: bool,
        inner: usize,
        from: Register,
        to: Register,
    },
}

/// The body of an integral or sum. Its first input is the bound symbol.
#[derive(Clone, Debug, PartialEq)]
struct Inner {
    program: Arc<Program>,
    captured: Vec<Register>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Program {
    inputs: usize,
    registers: usize,
    /// Registers that keep one value, by its bits so equal programs compare equal.
    constants: Vec<(Register, u64)>,
    steps: Vec<(Step, Register)>,
    outputs: Vec<Register>,
    inner: Vec<Inner>,
}

impl Program {
    pub fn new(graph: &Graph, outputs: &[Id], inputs: &[Var]) -> Self {
        let mut order = vec![];
        let mut seen = HashMap::new();
        for id in outputs {
            visit(graph, *id, &mut seen, &mut order);
        }
        // The last step that reads each node decides when its register is free again.
        let mut last = HashMap::new();
        for (at, id) in order.iter().enumerate() {
            for child in children(graph, *id) {
                last.insert(child, at);
            }
        }
        for id in outputs {
            last.insert(*id, usize::MAX);
        }
        let mut program = Self {
            inputs: inputs.len(),
            registers: inputs.len(),
            constants: vec![],
            steps: vec![],
            outputs: vec![],
            inner: vec![],
        };
        let mut place: HashMap<Id, Register> = HashMap::new();
        for id in &order {
            match graph.node(*id) {
                Node::Var(var) => {
                    let register = match inputs.iter().position(|input| *input == var) {
                        Some(index) => index as Register,
                        // A symbol that nobody supplies is undefined.
                        None => program.constant(f64::NAN),
                    };
                    place.insert(*id, register);
                }
                Node::Const(bits) => {
                    let register = program.constant(f64::from_bits(bits));
                    place.insert(*id, register);
                }
                _ => {}
            }
        }
        let mut vacant: Vec<Register> = vec![];
        for (at, id) in order.iter().enumerate() {
            let r = |id: &Id| place[id];
            let step = match graph.node(*id) {
                Node::Const(_) | Node::Var(_) => continue,
                Node::One(op, a) => Step::One(op, r(&a)),
                Node::Two(Two::Pow, a, b) => match graph.value(b) {
                    Some(2.0) => Step::Square(r(&a)),
                    Some(3.0) => Step::Cube(r(&a)),
                    Some(p) if p == p.trunc() && p.abs() <= 64.0 => Step::Power(r(&a), p as i32),
                    _ => Step::Two(Two::Pow, r(&a), r(&b)),
                },
                Node::Two(op, a, b) => Step::Two(op, r(&a), r(&b)),
                Node::If(c, a, b) => Step::If(r(&c), r(&a), r(&b)),
                Node::Integral {
                    body,
                    var,
                    from,
                    to,
                } => {
                    let inner = program.nested(graph, body, var, &place);
                    Step::Integral {
                        inner,
                        from: r(&from),
                        to: r(&to),
                    }
                }
                Node::Fold {
                    product,
                    body,
                    var,
                    from,
                    to,
                } => {
                    let inner = program.nested(graph, body, var, &place);
                    Step::Fold {
                        product,
                        inner,
                        from: r(&from),
                        to: r(&to),
                    }
                }
            };
            for child in children(graph, *id) {
                let computed = !matches!(graph.node(child), Node::Const(_) | Node::Var(_));
                if computed && last.get(&child) == Some(&at) {
                    vacant.push(place[&child]);
                    last.remove(&child);
                }
            }
            let register = vacant.pop().unwrap_or_else(|| program.register());
            place.insert(*id, register);
            program.steps.push((step, register));
        }
        program.outputs = outputs.iter().map(|id| place[id]).collect();
        program
    }

    pub fn inputs(&self) -> usize {
        self.inputs
    }
    pub fn outputs(&self) -> usize {
        self.outputs.len()
    }

    fn register(&mut self) -> Register {
        self.registers += 1;
        self.registers as Register - 1
    }
    fn constant(&mut self, value: f64) -> Register {
        let register = self.register();
        self.constants.push((register, value.to_bits()));
        register
    }
    fn nested(
        &mut self,
        graph: &Graph,
        body: Id,
        var: Var,
        place: &HashMap<Id, Register>,
    ) -> usize {
        let mut inputs = vec![var];
        let mut captured = vec![];
        for (id, register) in place {
            if let Node::Var(other) = graph.node(*id)
                && other != var
                && graph.depends(body, other)
            {
                inputs.push(other);
                captured.push(*register);
            }
        }
        // Hash maps have no order, but equal formulas should give equal programs.
        let mut pairs: Vec<_> = inputs[1..].iter().copied().zip(captured).collect();
        pairs.sort();
        let inputs: Vec<_> = [var].into_iter().chain(pairs.iter().map(|p| p.0)).collect();
        self.inner.push(Inner {
            program: Arc::new(Program::new(graph, &[body], &inputs)),
            captured: pairs.into_iter().map(|p| p.1).collect(),
        });
        self.inner.len() - 1
    }
}

fn children(graph: &Graph, id: Id) -> Vec<Id> {
    match graph.node(id) {
        Node::Const(_) | Node::Var(_) => vec![],
        Node::One(_, a) => vec![a],
        Node::Two(_, a, b) => vec![a, b],
        Node::If(a, b, c) => vec![a, b, c],
        Node::Integral { from, to, .. } | Node::Fold { from, to, .. } => vec![from, to],
    }
}

/// Children before parents, without recursion so that long formulas cannot overflow.
fn visit(graph: &Graph, id: Id, seen: &mut HashMap<Id, ()>, order: &mut Vec<Id>) {
    let mut stack = vec![(id, false)];
    while let Some((id, expanded)) = stack.pop() {
        if expanded {
            order.push(id);
            continue;
        }
        if seen.insert(id, ()).is_some() {
            continue;
        }
        stack.push((id, true));
        for child in children(graph, id).into_iter().rev() {
            stack.push((child, false));
        }
        if let Node::Integral { body, var, .. } | Node::Fold { body, var, .. } = graph.node(id) {
            // Symbols that the body captures must have registers here.
            let mut inside = vec![];
            visit(graph, body, &mut HashMap::new(), &mut inside);
            for inner in inside {
                if let Node::Var(other) = graph.node(inner)
                    && other != var
                    && graph.depends(body, other)
                {
                    stack.push((inner, false));
                }
            }
        }
    }
}

/// A program with the memory it needs to run.
pub struct Machine {
    program: Arc<Program>,
    registers: Vec<Lane>,
    inner: Vec<Machine>,
    latest: Option<Latest>,
}

/// An integral that is known. Along a curve, the next one only adds a short stretch to it.
struct Latest {
    captured: Vec<f64>,
    from: f64,
    to: f64,
    area: Area,
}

impl Machine {
    pub fn new(program: Arc<Program>) -> Self {
        let mut registers = vec![[0.0; LANES]; program.registers];
        for (register, bits) in &program.constants {
            registers[*register as usize] = [f64::from_bits(*bits); LANES];
        }
        let inner = program
            .inner
            .iter()
            .map(|i| Machine::new(i.program.clone()))
            .collect();
        Self {
            program,
            registers,
            inner,
            latest: None,
        }
    }

    pub fn program(&self) -> &Program {
        &self.program
    }

    /// Evaluate every position. Each input and output holds one value per position.
    pub fn run(&mut self, inputs: &[&[f64]], outputs: &mut [&mut [f64]]) {
        let total = outputs.first().map_or(0, |o| o.len());
        let mut start = 0;
        while start < total {
            let count = LANES.min(total - start);
            for (register, input) in inputs.iter().enumerate() {
                self.registers[register][..count].copy_from_slice(&input[start..start + count]);
            }
            self.pass(count);
            for (output, register) in outputs.iter_mut().zip(&self.program.outputs) {
                output[start..start + count]
                    .copy_from_slice(&self.registers[*register as usize][..count]);
            }
            start += count;
        }
    }

    /// The first output at one position.
    pub fn at(&mut self, inputs: &[f64]) -> f64 {
        let mut out = [f64::NAN; 1];
        self.point(inputs, &mut out);
        out[0]
    }

    /// All outputs at one position.
    pub fn point(&mut self, inputs: &[f64], outputs: &mut [f64]) {
        for (register, input) in inputs.iter().enumerate() {
            self.registers[register][0] = *input;
        }
        self.pass(1);
        for (output, register) in outputs.iter_mut().zip(&self.program.outputs) {
            *output = self.registers[*register as usize][0];
        }
    }

    fn pass(&mut self, n: usize) {
        let program = self.program.clone();
        for (step, target) in &program.steps {
            let mut out = [0.0; LANES];
            let get = |register: &Register| &self.registers[*register as usize][..n];
            match step {
                Step::One(One::Neg, a) => each(&mut out, get(a), |a| -a),
                Step::One(One::Abs, a) => each(&mut out, get(a), f64::abs),
                Step::One(One::Sqrt, a) => each(&mut out, get(a), f64::sqrt),
                Step::One(op, a) => each(&mut out, get(a), |a| math::one(*op, a)),
                Step::Two(Two::Add, a, b) => pair(&mut out, get(a), get(b), |a, b| a + b),
                Step::Two(Two::Sub, a, b) => pair(&mut out, get(a), get(b), |a, b| a - b),
                Step::Two(Two::Mul, a, b) => pair(&mut out, get(a), get(b), |a, b| a * b),
                Step::Two(Two::Div, a, b) => pair(&mut out, get(a), get(b), |a, b| a / b),
                Step::Two(op, a, b) => pair(&mut out, get(a), get(b), |a, b| math::two(*op, a, b)),
                Step::Square(a) => each(&mut out, get(a), |a| a * a),
                Step::Cube(a) => each(&mut out, get(a), |a| a * a * a),
                Step::Power(a, p) => each(&mut out, get(a), |a| a.powi(*p)),
                Step::If(c, a, b) => {
                    let (c, a, b) = (get(c), get(a), get(b));
                    for i in 0..n {
                        out[i] = if c[i] != 0.0 { a[i] } else { b[i] };
                    }
                }
                Step::Integral { inner, from, to } => {
                    let (from, to) = (lane(get(from)), lane(get(to)));
                    for i in 0..n {
                        let captured = self.captured(&program.inner[*inner], i);
                        out[i] = self.inner[*inner].integral(captured, from[i], to[i]);
                    }
                }
                Step::Fold {
                    product,
                    inner,
                    from,
                    to,
                } => {
                    let (from, to) = (lane(get(from)), lane(get(to)));
                    for i in 0..n {
                        let captured = self.captured(&program.inner[*inner], i);
                        out[i] = self.inner[*inner].fold(*product, &captured, from[i], to[i]);
                    }
                }
            }
            self.registers[*target as usize][..n].copy_from_slice(&out[..n]);
        }
    }

    fn captured(&self, inner: &Inner, lane: usize) -> Vec<f64> {
        inner
            .captured
            .iter()
            .map(|r| self.registers[*r as usize][lane])
            .collect()
    }

    fn hold(&mut self, captured: &[f64]) {
        for (i, value) in captured.iter().enumerate() {
            self.registers[i + 1] = [*value; LANES];
        }
    }

    /// Integrate the first output over the first input.
    pub(crate) fn integral(&mut self, captured: Vec<f64>, from: f64, to: f64) -> f64 {
        if stopped() {
            return f64::NAN;
        }
        let near = self.latest.as_ref().filter(|latest| {
            latest.from == from
                && latest.captured == captured
                && (to - latest.to).abs() < (to - from).abs()
        });
        let (start, known) = match near {
            Some(latest) if !latest.area.value().is_nan() => (latest.to, latest.area),
            // Whatever has no area up to there has none further on either.
            Some(latest) if (from.min(to)..=from.max(to)).contains(&latest.to) => return f64::NAN,
            _ => (from, Area::default()),
        };
        self.hold(&captured);
        let output = self.program.outputs[0] as usize;
        let mut values = |points: &mut [f64; 15]| {
            self.registers[0][..15].copy_from_slice(points);
            self.pass(15);
            points.copy_from_slice(&self.registers[output][..15]);
        };
        let area = math::integrate(&mut values, start, to, known);
        if !stopped() {
            self.latest = Some(Latest {
                captured,
                from,
                to,
                area,
            });
        }
        area.value()
    }

    /// Sum up or multiply the first output while the first input counts from one end to the other.
    pub(crate) fn fold(&mut self, product: bool, captured: &[f64], from: f64, to: f64) -> f64 {
        if is_endless(from, to) {
            return f64::NAN;
        }
        self.hold(captured);
        let output = self.program.outputs[0] as usize;
        let count = ((to - from + 1e-9).floor() + 1.0).max(0.0) as usize;
        let mut total = if product { 1.0 } else { 0.0 };
        let mut done = 0;
        while done < count {
            if stopped() {
                return f64::NAN;
            }
            let n = LANES.min(count - done);
            for i in 0..n {
                self.registers[0][i] = from + (done + i) as f64;
            }
            self.pass(n);
            for value in &self.registers[output][..n] {
                if product {
                    total *= value;
                } else {
                    total += value;
                }
            }
            done += n;
        }
        total
    }
}

/// Copy a register, so that nested programs can run while its values are used.
fn lane(values: &[f64]) -> Lane {
    let mut lane = [0.0; LANES];
    lane[..values.len()].copy_from_slice(values);
    lane
}

#[inline(always)]
fn each(out: &mut Lane, a: &[f64], f: impl Fn(f64) -> f64) {
    for (out, a) in out.iter_mut().zip(a) {
        *out = f(*a);
    }
}
#[inline(always)]
fn pair(out: &mut Lane, a: &[f64], b: &[f64], f: impl Fn(f64, f64) -> f64) {
    for ((out, a), b) in out.iter_mut().zip(a).zip(b) {
        *out = f(*a, *b);
    }
}
