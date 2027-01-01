//! What can be done with a line of the sheet. Every menu fits into the ring.
use crate::engine::{Row, SERIES_NAMES};
use plot_core::{
    numeric,
    program::Machine,
    sheet::{Kind, Line, Object},
    syntax::{self, Body, COORDINATES, Expr},
    view::Spot,
    write,
};
use std::{ops::Range, path::PathBuf};

/// New texts for some of the rows.
type Changes = Vec<(usize, String)>;

#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    /// Add lines below, after giving rows a name that they can refer to.
    Add {
        renamed: Changes,
        lines: Vec<String>,
    },
    /// Start a new line, with a part of it selected to be replaced.
    Write {
        text: String,
        select: Range<usize>,
    },
    /// Add a line for something that belongs where the ring was opened.
    Place(String),
    Open(Menu),
    Do(Command),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    Play,
    Range,
    Color(usize),
    Hide,
    Copy,
    CopyResult,
    CopyLatex,
    Duplicate,
    Remove,
    Fit,
    Reset,
    Deep,
    Pi,
    Paper,
    CopyPicture,
    Save(&'static str),
    New,
    Open,
    Browse,
    Sheet(PathBuf),
    Help,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Icon {
    /// A formula, written the way the sheet writes it.
    Formula(&'static str),
    /// Letters that stand for something else than a formula.
    Letters(&'static str),
    Drawn(Sign),
    Color(usize),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sign {
    Play,
    Pause,
    Range,
    Eye,
    Copy,
    Colors,
    Trash,
    More,
    Point,
    Vector,
    Area,
    Tangent,
    Crossing,
    Turning,
    Segment,
    Circle,
    Angle,
    Bars,
    Fit,
    Cube,
    Plane,
    Share,
    Picture,
    Page,
    Folder,
    Plus,
    Help,
    Home,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub label: String,
    /// A second, smaller line.
    pub status: String,
    pub icon: Icon,
    pub act: Act,
    pub active: bool,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Menu {
    /// A line of the sheet: a formula, or text in quotes.
    pub title: String,
    pub entries: Vec<Entry>,
}

fn entry(label: &str, icon: Icon, act: Act) -> Entry {
    Entry {
        label: label.into(),
        status: String::new(),
        icon,
        act,
        active: false,
    }
}
fn command(label: &str, sign: Sign, command: Command) -> Entry {
    entry(label, Icon::Drawn(sign), Act::Do(command))
}

/// What menus depend on, apart from the sheet.
#[derive(Clone, Copy, Debug, Default)]
pub struct State {
    /// The visible horizontal range.
    pub range: (f64, f64),
    /// The place on the plane that the ring was opened for, if there is one.
    pub place: Option<Spot>,
    pub deep: bool,
    pub pi: bool,
    pub paper: bool,
    pub playing: bool,
}

/// Names that no line uses, in the order people reach for them.
pub fn free<'a>(names: &[&'a str], rows: &[Row]) -> &'a str {
    let used = |name: &str| {
        rows.iter().any(|row| {
            let mut words = row.text.split(|c: char| !c.is_alphanumeric() && c != '_');
            words.any(|word| word == name)
        })
    };
    names.iter().copied().find(|n| !used(n)).unwrap_or("k_1")
}
const FUNCTIONS: [&str; 7] = ["f", "g", "h", "p", "q", "s", "w"];
const CURVES: [&str; 6] = ["c", "d", "l", "m", "n", "k"];
const POINTS: [&str; 7] = ["P", "Q", "R", "S", "T", "K", "L"];
const VECTORS: [&str; 6] = ["v", "w", "u", "a", "b", "c"];
const MATRICES: [&str; 6] = ["A", "B", "C", "M", "N", "D"];
const NUMBERS: [&str; 6] = ["a", "b", "c", "d", "k", "m"];

/// The line of a new point.
pub fn point(rows: &[Row], place: Spot) -> String {
    format!("{} = {}", free(&POINTS, rows), coordinates(place))
}
fn coordinates([x, y]: Spot) -> String {
    format!("({x}, {y})")
}

/// A line's text for a copy, which needs a name of its own.
pub fn renamed(rows: &[Row], row: usize, line: &Line) -> String {
    let text = &rows[row].text;
    let Some(name) = line.name() else {
        return text.clone();
    };
    let names: &[&str] = match line.kind {
        Kind::Function | Kind::Surface | Kind::Definition => &FUNCTIONS,
        Kind::Point => &POINTS,
        Kind::Vector => &VECTORS,
        Kind::Matrix => &MATRICES,
        _ => &NUMBERS,
    };
    text.trim_start().strip_prefix(name).map_or_else(
        || text.clone(),
        |rest| format!("{}{rest}", free(names, rows)),
    )
}

/// Formulas with other names in place of those that the sheet already gives a meaning.
pub fn distinct(rows: &[Row], mut formulas: Vec<String>) -> Vec<String> {
    let heads = rows.iter().filter_map(|row| syntax::head(&row.text));
    let taken: Vec<String> = heads.map(|head| head.name).collect();
    for i in 0..formulas.len() {
        let text = &formulas[i];
        let Some(head) = syntax::head(text).filter(|head| taken.contains(&head.name)) else {
            continue;
        };
        let is_upper = head.name.starts_with(char::is_uppercase);
        let names: &[&str] = match (head.function, is_upper, text.contains('[')) {
            (true, ..) => &FUNCTIONS,
            (_, true, true) => &MATRICES,
            (_, true, false) => &POINTS,
            _ if text.contains('{') => &NUMBERS,
            _ => &VECTORS,
        };
        let used: Vec<Row> = rows
            .iter()
            .cloned()
            .chain(formulas.iter().map(Row::new))
            .collect();
        let name = free(names, &used);
        for formula in &mut formulas {
            *formula = syntax::rename(formula, &head.name, name);
        }
    }
    formulas
}

/// A way to refer to a line, and its new text if it had no name before.
struct Subject {
    name: String,
    renamed: Option<String>,
}

fn subject(rows: &[Row], line: &Line, row: usize) -> Option<Subject> {
    if let Some(name) = line.name() {
        return Some(Subject {
            name: name.into(),
            renamed: None,
        });
    }
    let body = &line.statement.as_ref()?.body;
    let named = |names: &[&str], params: &str, text: &str| {
        let name = free(names, rows);
        Some(Subject {
            name: name.into(),
            renamed: Some(format!("{name}{params} = {text}")),
        })
    };
    let whole = rows[row].text.trim();
    if let Some((params, value)) = explicit(line) {
        return named(&FUNCTIONS, params, &write::plain(value));
    }
    match (line.kind, body) {
        (_, Body::Equation(..) | Body::Note(_)) => None,
        (Kind::Function | Kind::Equation | Kind::Surface, _) if is_equation(line) => {
            named(&CURVES, "", whole)
        }
        (Kind::Function, Body::Value(value)) => {
            // Without a coordinate, as in taylor(g, 0, 3), the value is a function itself.
            let var = COORDINATES
                .iter()
                .find(|name| value.any(&mut |e| matches!(e, Expr::Name(n) if n == *name)));
            let params = var.map_or(String::new(), |var| format!("({var})"));
            named(&FUNCTIONS, &params, whole)
        }
        (Kind::Surface, _) => named(&FUNCTIONS, "(x, y)", whole),
        (Kind::Point, _) => named(&POINTS, "", whole),
        (Kind::Vector, _) => named(&VECTORS, "", whole),
        (Kind::Matrix, _) => named(&MATRICES, "", whole),
        (Kind::Curve | Kind::List | Kind::Field | Kind::Number, _) => named(&NUMBERS, "", whole),
        _ => None,
    }
}

/// The parameters and the formula of the function in y = x² or z = x y.
fn explicit(line: &Line) -> Option<(&'static str, &Expr)> {
    let Body::Equation(left, right) = &line.statement.as_ref()?.body else {
        return None;
    };
    let (height, params) = match line.kind {
        Kind::Function => ("y", "(x)"),
        Kind::Surface => ("z", "(x, y)"),
        _ => return None,
    };
    let is_height = |side: &Expr| matches!(side, Expr::Name(name) if name == height);
    if is_height(left) {
        return Some((params, right));
    }
    is_height(right).then_some((params, left))
}

/// Whether a line stands for an equation, as x + y = 1 and circle(P, 2) do. Nothing can be
/// added to it, but it can meet other curves.
fn is_equation(line: &Line) -> bool {
    let body = line.statement.as_ref().map(|statement| &statement.body);
    matches!(line.shown, Some(Expr::Compare(..)))
        || matches!(body, Some(Body::Equation(..))) && explicit(line).is_none()
}

/// Whether a line is a function of x that can be calculated with.
fn is_upright(line: &Line) -> bool {
    let is_function = |o: &Object| matches!(o, Object::Function { sideways, .. } if !sideways);
    line.objects.last().is_some_and(is_function) && !is_equation(line)
}

/// What a function takes at a place, if it has a value there.
fn input(line: &Line, place: Spot) -> Option<f64> {
    let Some(Object::Function { f, sideways }) = line.objects.last() else {
        return None;
    };
    let input = place[usize::from(*sideways)];
    let value = Machine::new(f.clone()).at(&[input]);
    value.is_finite().then_some(input)
}

/// Whether a line is a function of x and y that can be calculated with.
fn is_height(line: &Line) -> bool {
    matches!(line.objects.last(), Some(Object::Surface(_))) && !is_equation(line)
}

/// Whether two surfaces meet in a curve that can be drawn, for which one has to say what z is.
fn can_meet(a: &Line, b: &Line) -> bool {
    let says = |l: &Line| matches!(l.objects.last(), Some(Object::Surface(_)));
    let fits = |l: &Line| says(l) || matches!(l.objects.last(), Some(Object::Solid(_)));
    fits(a) && fits(b) && (says(a) || says(b))
}

/// How to refer to several lines at once, and new texts for those that had no name before.
fn subjects(rows: &[Row], lines: &[Line], chosen: &[usize]) -> Option<(Vec<String>, Changes)> {
    let mut rows = rows.to_vec();
    let (mut names, mut renamed) = (vec![], vec![]);
    for &row in chosen {
        let line = &lines[row];
        let statement = line.statement.as_ref().filter(|_| line.problem.is_none())?;
        match subject(&rows, line, row) {
            Some(subject) => {
                if let Some(text) = subject.renamed {
                    rows[row].text.clone_from(&text);
                    renamed.push((row, text));
                }
                names.push(subject.name);
            }
            // Other equations have no name, so they are repeated.
            None if matches!(statement.body, Body::Equation(..)) => {
                names.push(rows[row].text.trim().into());
            }
            None => return None,
        }
    }
    Some((names, renamed))
}

/// The right side of a line that draws the slopes of y′ = f(x, y).
fn slope(line: &Line) -> Option<String> {
    let [Object::Slopes(_)] = line.objects[..] else {
        return None;
    };
    match &line.statement.as_ref()?.body {
        Body::Equation(_, f) => Some(write::plain(f)),
        Body::Value(Expr::Call(_, args)) => args.first().map(write::plain),
        _ => None,
    }
}

/// The equations of the flow that a line belongs to, as ode(…, P) takes them, and the number
/// of coordinates.
fn flow(rows: &[Row], lines: &[Line], row: usize) -> Option<(String, usize)> {
    let own = [row];
    let parts = match &lines[row].system[..] {
        [] => &own,
        parts => parts,
    };
    let texts: Vec<&str> = parts.iter().map(|row| rows[*row].text.trim()).collect();
    let mut objects = parts.iter().flat_map(|row| &lines[*row].objects);
    objects.find_map(|object| match object {
        Object::Flow(f) => Some((texts.join(", "), f.outputs())),
        _ => None,
    })
}

/// The closest other line of a kind, looking up first.
fn other(lines: &[Line], row: usize, fits: impl Fn(&Line) -> bool) -> Option<&str> {
    let before = lines[..row].iter().rev();
    before
        .chain(&lines[row + 1..])
        .filter(|l| l.problem.is_none() && fits(l))
        .find_map(Line::name)
}

fn size(line: &Line) -> usize {
    match line.objects.first() {
        Some(Object::Vector { to, .. }) => to.len(),
        Some(Object::Point(p)) => p.len(),
        Some(Object::Matrix(m)) => m.rows,
        _ => 0,
    }
}

/// The menu for a line, or for the whole sheet.
pub fn menu(rows: &[Row], lines: &[Line], row: Option<usize>, state: State) -> Menu {
    match row {
        Some(row) if row < lines.len() && !rows[row].text.trim().is_empty() => {
            about(rows, lines, row, state)
        }
        _ => new(rows, state),
    }
}

fn about(rows: &[Row], lines: &[Line], row: usize, state: State) -> Menu {
    let line = &lines[row];
    let mut entries = vec![];
    let solvable = slope(line).map(|f| (f, 2, "(0, 1)")).or_else(|| {
        let (equations, size) = flow(rows, lines, row)?;
        let usual = if size == 3 { "(2, 1, 1)" } else { "(2, 1)" };
        Some((equations, size, usual))
    });
    if let Some((equation, size, usual)) = solvable {
        let start = free(&POINTS, rows);
        let place = state.place.filter(|_| size == 2);
        let place = place.map_or_else(|| usual.into(), coordinates);
        let lines = vec![
            format!("ode({equation}, {start})"),
            format!("{start} = {place}"),
        ];
        entries.push(entry(
            "Solution",
            Icon::Drawn(Sign::Turning),
            Act::Add {
                renamed: vec![],
                lines,
            },
        ));
    }
    let subject = subject(rows, line, row).filter(|_| line.problem.is_none());
    if let Some(Subject { name, renamed }) = subject {
        let renamed: Changes = renamed.into_iter().map(|text| (row, text)).collect();
        let mut add = |label: &str, icon: Icon, lines: &[String]| {
            entries.push(entry(
                label,
                icon,
                Act::Add {
                    renamed: renamed.clone(),
                    lines: lines.to_vec(),
                },
            ));
        };
        let sign = Icon::Drawn;
        let mut occupied = rows.to_vec();
        occupied.extend(renamed.iter().map(|(_, text)| Row::new(text)));
        match line.kind {
            Kind::Function if !is_equation(line) => {
                let var = line
                    .statement
                    .as_ref()
                    .and_then(|s| s.params.as_ref()?.first().cloned());
                let var = var.unwrap_or_else(|| "x".into());
                let start = free(&NUMBERS, &occupied);
                occupied.push(Row::new(start));
                let end = free(&NUMBERS, &occupied);
                add(
                    "Derivative",
                    Icon::Formula("f'"),
                    &[format!("{name}'({var})")],
                );
                add(
                    "Integral",
                    Icon::Formula("integral(x)"),
                    &[format!("integral({name})")],
                );
                let area = [
                    format!("integral({name}, {start}, {end})"),
                    format!("{start} = 0"),
                    format!("{end} = 2"),
                ];
                add("Area", sign(Sign::Area), &area);
                add("Zeros", Icon::Formula("x_0"), &[format!("roots({name})")]);
                add(
                    "Extremes",
                    sign(Sign::Turning),
                    &[format!("extrema({name})")],
                );
                let touch = state.place.and_then(|place| input(line, place));
                let tangent = [
                    format!("tangent({name}, {start})"),
                    format!("{start} = {}", touch.unwrap_or(1.0)),
                ];
                add("Tangent", sign(Sign::Tangent), &tangent);
                if let Some(g) = other(lines, row, |l| l.kind == Kind::Function) {
                    add(
                        "Intersect",
                        sign(Sign::Crossing),
                        &[format!("intersect({name}, {g})")],
                    );
                } else {
                    add(
                        "Taylor",
                        Icon::Formula("T_n"),
                        &[format!("taylor({name}, 0, 3)")],
                    );
                }
            }
            Kind::Surface => {
                if let Some(g) = other(lines, row, |l| can_meet(line, l)) {
                    let curve = format!("intersect({name}, {g})");
                    add("Intersect", sign(Sign::Crossing), &[curve]);
                }
                let own = [
                    ("Along x", Icon::Formula("d_x"), format!("diff({name}, x)")),
                    ("Along y", Icon::Formula("d_y"), format!("diff({name}, y)")),
                    ("Gradient", Icon::Letters("∇f"), format!("grad({name})")),
                    (
                        "Laplacian",
                        Icon::Letters("∇²"),
                        format!("laplacian({name})"),
                    ),
                    ("Hessian", Icon::Formula("H"), format!("hessian({name})")),
                ];
                for (label, icon, text) in own.into_iter().filter(|_| is_height(line)) {
                    add(label, icon, &[text]);
                }
            }
            Kind::Field if !matches!(line.objects[..], [Object::Slopes(_)]) => {
                add(
                    "Divergence",
                    Icon::Letters("∇·F"),
                    &[format!("divergence({name})")],
                );
                add("Curl", Icon::Letters("∇×F"), &[format!("curl({name})")]);
                add(
                    "Jacobian",
                    Icon::Formula("J"),
                    &[format!("jacobian({name})")],
                );
                add("Flow lines", Icon::Formula("x'"), &[format!("x' = {name}")]);
            }
            Kind::Point => {
                let place = size(line);
                let near = |l: &Line| l.kind == Kind::Point && size(l) == place;
                if let Some(b) = other(lines, row, near) {
                    add(
                        "Segment",
                        sign(Sign::Segment),
                        &[format!("segment({name}, {b})")],
                    );
                    add("Line", sign(Sign::Tangent), &[format!("line({name}, {b})")]);
                    add(
                        "Vector",
                        sign(Sign::Vector),
                        &[format!("vector({name}, {b})")],
                    );
                    add(
                        "Midpoint",
                        sign(Sign::Point),
                        &[format!("midpoint({name}, {b})")],
                    );
                    let third = other(lines, row, |l| near(l) && l.name() != Some(b));
                    if let Some(c) = third.filter(|_| place == 2) {
                        add(
                            "Angle",
                            sign(Sign::Angle),
                            &[format!("angle({b}, {name}, {c})")],
                        );
                        add(
                            "Triangle",
                            sign(Sign::Plane),
                            &[format!("polygon({name}, {b}, {c})")],
                        );
                    }
                }
                let round = if place == 3 {
                    ("Sphere", "sphere")
                } else {
                    ("Circle", "circle")
                };
                add(
                    round.0,
                    sign(Sign::Circle),
                    &[format!("{}({name}, 2)", round.1)],
                );
            }
            Kind::Vector => {
                add("Length", Icon::Formula("||v||"), &[format!("norm({name})")]);
                add("Unit", Icon::Formula("e_v"), &[format!("unit({name})")]);
                if let Some(w) = other(lines, row, |l| {
                    l.kind == Kind::Vector && size(l) == size(line)
                }) {
                    add("Sum", Icon::Formula("u+v"), &[format!("{name} + {w}")]);
                    add(
                        "Dot product",
                        Icon::Formula("u·v"),
                        &[format!("dot({name}, {w})")],
                    );
                    if size(line) == 3 {
                        add(
                            "Cross product",
                            Icon::Formula("u×v"),
                            &[format!("cross({name}, {w})")],
                        );
                    }
                    add("Angle", sign(Sign::Angle), &[format!("angle({name}, {w})")]);
                    add(
                        "Projection",
                        sign(Sign::Vector),
                        &[format!("proj({name}, {w})")],
                    );
                    if size(line) == 2 {
                        add("Span", sign(Sign::Plane), &[format!("span({name}, {w})")]);
                    }
                } else if size(line) == 2 {
                    add(
                        "Components",
                        sign(Sign::Vector),
                        &[format!("components({name})")],
                    );
                    add(
                        "Perpendicular",
                        sign(Sign::Angle),
                        &[format!("perp({name})")],
                    );
                }
            }
            Kind::Matrix => {
                let square = matches!(line.objects.first(), Some(Object::Matrix(_)));
                if square {
                    add(
                        "Determinant",
                        Icon::Formula("|A|"),
                        &[format!("det({name})")],
                    );
                    add(
                        "Inverse",
                        Icon::Formula("inv(A)"),
                        &[format!("inv({name})")],
                    );
                }
                add(
                    "Transpose",
                    Icon::Formula("transpose(A)"),
                    &[format!("transpose({name})")],
                );
                if square {
                    add(
                        "Eigenvectors",
                        Icon::Letters("λ"),
                        &[format!("eigenvectors({name})")],
                    );
                }
                add(
                    "Row reduce",
                    Icon::Formula("[1, 0; 0, 1]"),
                    &[format!("rref({name})")],
                );
                let matching = |l: &Line| l.kind == Kind::Vector && square && size(l) == size(line);
                if let Some(v) = other(lines, row, matching) {
                    add("Apply", Icon::Formula("A v"), &[format!("{name} {v}")]);
                }
                if square {
                    add(
                        "Flow lines",
                        Icon::Formula("x'"),
                        &[format!("x' = {name} x")],
                    );
                }
            }
            Kind::List if !line.objects.is_empty() => {
                let points = match &line.objects[..] {
                    [Object::Points(all)] if all[0].len() == 2 => all.len(),
                    _ => 0,
                };
                let fits = [("Line fit", Sign::Tangent), ("Curve fit", Sign::Turning)];
                for (degree, (label, drawn)) in (1..points).zip(fits) {
                    add(label, sign(drawn), &[format!("fit({name}, {degree})")]);
                }
            }
            Kind::List if line.objects.is_empty() => {
                add("Mean", Icon::Formula("μ"), &[format!("mean({name})")]);
                add("Median", Icon::Formula("x_m"), &[format!("median({name})")]);
                add("Deviation", Icon::Formula("σ"), &[format!("std({name})")]);
                add("Sum", Icon::Letters("Σ"), &[format!("sum({name})")]);
                add(
                    "Histogram",
                    sign(Sign::Bars),
                    &[format!("histogram({name}, 8)")],
                );
            }
            _ => {}
        }
    }
    let plays = line.slider || matches!(line.objects.first(), Some(Object::Matrix(_)));
    if plays {
        let (label, sign) = if state.playing {
            ("Pause", Sign::Pause)
        } else {
            ("Play", Sign::Play)
        };
        entries.insert(0, command(label, sign, Command::Play));
    }
    if line.slider {
        entries.push(command("Range", Sign::Range, Command::Range));
    }
    let rest = common(rows, lines, &[row]);
    filled(rows[row].text.clone(), entries, rest)
}

/// A menu with the entries that fit into it, and another one with the rest.
fn filled(title: String, mut entries: Vec<Entry>, rest: Vec<Entry>) -> Menu {
    if entries.len() + rest.len() <= 8 {
        entries.extend(rest);
    } else {
        let mut more = entries.split_off(entries.len().min(7));
        more.extend(rest);
        let more = Menu {
            title: "More".into(),
            entries: more,
        };
        entries.push(entry("More", Icon::Drawn(Sign::More), Act::Open(more)));
    }
    Menu { title, entries }
}

/// What works for all lines. The rest is only for one at a time.
fn common(rows: &[Row], lines: &[Line], chosen: &[usize]) -> Vec<Entry> {
    let mut entries = vec![];
    if chosen.iter().all(|row| !lines[*row].objects.is_empty()) {
        let colors = SERIES_NAMES.iter().enumerate().map(|(i, name)| Entry {
            active: chosen.iter().all(|row| rows[*row].color == Some(i)),
            ..entry(name, Icon::Color(i), Act::Do(Command::Color(i)))
        });
        let colors = Menu {
            title: "Color".into(),
            entries: colors.collect(),
        };
        entries.push(entry("Color", Icon::Drawn(Sign::Colors), Act::Open(colors)));
        let hidden = chosen.iter().all(|row| rows[*row].hidden);
        entries.push(command(
            if hidden { "Show" } else { "Hide" },
            Sign::Eye,
            Command::Hide,
        ));
    }
    entries.push(command("Copy", Sign::Copy, Command::Copy));
    if let [row] = chosen {
        let line = &lines[*row];
        if line.shown.is_some() {
            entries.push(command("Copy result", Sign::Copy, Command::CopyResult));
        }
        if line.statement.is_some() {
            entries.push(entry(
                "LaTeX",
                Icon::Letters("TeX"),
                Act::Do(Command::CopyLatex),
            ));
        }
        entries.push(command("Duplicate", Sign::Plus, Command::Duplicate));
    }
    entries.push(command("Remove", Sign::Trash, Command::Remove));
    entries
}

/// The menu for several lines, in the order they were chosen.
pub fn together(rows: &[Row], lines: &[Line], chosen: &[usize], state: State) -> Menu {
    let picked: Vec<&Line> = chosen.iter().map(|row| &lines[*row]).collect();
    let (kind, size) = (picked[0].kind, size(picked[0]));
    let alike = picked
        .iter()
        .all(|l| l.kind == kind && self::size(l) == size);
    let mut entries = vec![];
    if let Some((names, renamed)) = subjects(rows, lines, chosen) {
        let mut occupied = rows.to_vec();
        occupied.extend(renamed.iter().map(|(_, text)| Row::new(text)));
        let numbers: Vec<&str> = names
            .iter()
            .map(|_| {
                let number = free(&NUMBERS, &occupied);
                occupied.push(Row::new(number));
                number
            })
            .collect();
        let ideas = match kind {
            Kind::Point if alike => points(&names, size),
            Kind::Vector if alike => vectors(&names, &numbers, size),
            Kind::Matrix if alike && size > 0 => matrices(&names),
            Kind::List if alike && picked.iter().all(|l| l.objects.is_empty()) => lists(&names),
            _ => [
                curves(&picked, &names, &numbers, state.range),
                mixed(rows, lines, chosen, &names),
            ]
            .concat(),
        };
        entries.extend(ideas.into_iter().map(|(label, icon, lines)| {
            let renamed = renamed.clone();
            entry(label, icon, Act::Add { renamed, lines })
        }));
    }
    let noun = match kind {
        Kind::Function if alike => "functions",
        Kind::Equation if alike => "equations",
        Kind::Surface if alike => "surfaces",
        Kind::Point if alike => "points",
        Kind::Vector if alike => "vectors",
        Kind::Matrix if alike => "matrices",
        _ => "formulas",
    };
    let title = format!("\"{} {noun}\"", chosen.len());
    filled(title, entries, common(rows, lines, chosen))
}

/// An entry's label and icon, and the lines that it adds.
type Idea = (&'static str, Icon, Vec<String>);

fn drawn(label: &'static str, sign: Sign, line: String) -> Idea {
    (label, Icon::Drawn(sign), vec![line])
}
fn written(label: &'static str, icon: &'static str, line: String) -> Idea {
    (label, Icon::Formula(icon), vec![line])
}

fn points(names: &[String], size: usize) -> Vec<Idea> {
    let all = names.join(", ");
    if names.len() == 2 {
        let round = if size == 3 {
            drawn("Sphere", Sign::Circle, format!("sphere({all})"))
        } else {
            drawn("Circle", Sign::Circle, format!("circle({all})"))
        };
        return vec![
            drawn("Segment", Sign::Segment, format!("segment({all})")),
            drawn("Line", Sign::Tangent, format!("line({all})")),
            drawn("Vector", Sign::Vector, format!("vector({all})")),
            drawn("Midpoint", Sign::Point, format!("midpoint({all})")),
            round,
        ];
    }
    let mut found = vec![];
    if names.len() == 3 {
        found.push(drawn("Triangle", Sign::Plane, format!("polygon({all})")));
        found.push(drawn("Angle", Sign::Angle, format!("angle({all})")));
        found.push(if size == 3 {
            drawn("Plane", Sign::Plane, format!("plane({all})"))
        } else {
            drawn("Circle", Sign::Circle, format!("circle({all})"))
        });
    } else {
        found.push(drawn("Polygon", Sign::Plane, format!("polygon({all})")));
    }
    let center = format!("({}) / {}", names.join(" + "), names.len());
    found.push(drawn("Center", Sign::Point, center));
    if size == 2 {
        found.push(drawn("Line fit", Sign::Tangent, format!("fit([{all}], 1)")));
        found.push(drawn(
            "Curve fit",
            Sign::Turning,
            format!("fit([{all}], 2)"),
        ));
    }
    found
}

fn vectors(names: &[String], numbers: &[&str], size: usize) -> Vec<Idea> {
    let all = names.join(", ");
    let mut found = vec![written("Sum", "u+v", names.join(" + "))];
    if names.len() == 2 {
        found.push(written("Difference", "u-v", names.join(" - ")));
        found.push(written("Dot product", "u·v", format!("dot({all})")));
        if size == 3 {
            found.push(written("Cross product", "u×v", format!("cross({all})")));
        }
        found.push(drawn("Angle", Sign::Angle, format!("angle({all})")));
        found.push(drawn("Projection", Sign::Vector, format!("proj({all})")));
        if size == 2 {
            found.push(drawn("Span", Sign::Plane, format!("span({all})")));
        }
    }
    let terms = numbers.iter().zip(names).map(|(a, v)| format!("{a} {v}"));
    let mut combination = vec![terms.collect::<Vec<_>>().join(" + ")];
    combination.extend(numbers.iter().map(|a| format!("{a} = 1")));
    found.push(("Combine", Icon::Drawn(Sign::Range), combination));
    if names.len() == size {
        // Its columns are the vectors.
        found.push(written("Matrix", "[a, b; c, d]", format!("[{all}]")));
    }
    found
}

fn matrices(names: &[String]) -> Vec<Idea> {
    let mut found = vec![
        written("Product", "A B", names.join(" ")),
        written("Sum", "A+B", names.join(" + ")),
    ];
    if let [a, b] = names {
        found.insert(1, written("Swapped", "B A", format!("{b} {a}")));
        found.push(written("Difference", "A-B", format!("{a} - {b}")));
    }
    found
}

fn lists(names: &[String]) -> Vec<Idea> {
    match names {
        [xs, ys] => vec![drawn("Points", Sign::Point, format!("points({xs}, {ys})"))],
        _ => vec![],
    }
}

fn curves(lines: &[&Line], names: &[String], numbers: &[&str], range: (f64, f64)) -> Vec<Idea> {
    let objects: Vec<&Object> = lines.iter().filter_map(|l| l.objects.last()).collect();
    if objects.len() < lines.len() {
        return vec![];
    }
    let all = |fits: fn(&Object) -> bool| objects.iter().all(|object| fits(object));
    let mut found = vec![];
    let flat = all(|o| matches!(o, Object::Function { .. } | Object::Implicit(_)));
    let pairs = |i: usize| lines[i + 1..].iter().map(move |other| (lines[i], *other));
    let deep = (0..lines.len())
        .flat_map(pairs)
        .all(|(a, b)| can_meet(a, b));
    if (flat || deep) && names.len() <= 4 {
        let pairs = names.iter().enumerate().flat_map(|(i, f)| {
            let others = names[i + 1..].iter();
            others.map(move |g| format!("intersect({f}, {g})"))
        });
        let label = "Intersect";
        found.push((label, Icon::Drawn(Sign::Crossing), pairs.collect()));
    }
    if let [
        Object::Function { f, sideways: false },
        Object::Function {
            f: g,
            sideways: false,
        },
    ] = objects[..]
    {
        let (all, a, b) = (names.join(", "), numbers[0], numbers[1]);
        // Curves that hardly meet enclose nothing without two sides.
        let area = if numeric::meetings(f, g, range.0, range.1).len() > 1 {
            vec![format!("area({all})")]
        } else {
            let line = format!("area({all}, {a}, {b})");
            vec![line, format!("{a} = 0"), format!("{b} = 2")]
        };
        found.push(("Area", Icon::Drawn(Sign::Area), area));
    }
    let args = if lines.iter().all(|line| is_height(line)) {
        "(x, y)"
    } else if lines.iter().all(|line| is_upright(line)) {
        "(x)"
    } else {
        return found;
    };
    let calls: Vec<String> = names.iter().map(|f| format!("{f}{args}")).collect();
    found.push(written("Sum", "f+g", calls.join(" + ")));
    if names.len() == 2 {
        found.push(written("Difference", "f-g", calls.join(" - ")));
    }
    found.push(written("Product", "f g", calls.join(" ")));
    if let [f, g] = names {
        found.push(written("Quotient", "f/g", calls.join(" / ")));
        if args == "(x)" {
            found.push(written("Compose", "f(g)", format!("{f}({g}(x))")));
        }
    }
    found
}

/// What two lines of different kinds make together. Their order does not matter.
fn mixed(rows: &[Row], lines: &[Line], chosen: &[usize], names: &[String]) -> Vec<Idea> {
    let ([a, b], [first, second]) = (chosen, names) else {
        return vec![];
    };
    let mut pair = [(*a, first), (*b, second)];
    pair.sort_by_key(|(row, _)| match lines[*row].kind {
        Kind::Point => 4,
        Kind::Vector => 3,
        Kind::Function => 2,
        Kind::Matrix => 1,
        _ => 0,
    });
    let [(row, f), (other, at)] = pair;
    let (line, other) = (&lines[row], &lines[other]);
    let (same, plane) = (size(line) == size(other), size(other) == 2);
    let path = |label, equation: &str| {
        let line = format!("ode({equation}, {at})");
        vec![drawn(label, Sign::Turning, line)]
    };
    match (line.kind, other.kind) {
        (Kind::Vector, Kind::Point) if same => vec![
            drawn("Arrow", Sign::Vector, format!("vector({at}, {at} + {f})")),
            drawn("Line", Sign::Tangent, format!("line({at}, {at} + {f})")),
            written("Sum", "P+v", format!("{at} + {f}")),
        ],
        (Kind::Matrix, Kind::Vector) if same => vec![
            written("Apply", "A v", format!("{f} {at}")),
            written("Solve", "A x=b", format!("solve({f}, {at})")),
        ],
        (Kind::Matrix, Kind::Point) if same => {
            let apply = written("Apply", "A v", format!("{f} {at}"));
            [vec![apply], path("Flow line", f)].concat()
        }
        (Kind::Matrix, Kind::Function) if size(line) == 2 && is_upright(other) => {
            vec![written("Apply", "A f", format!("{f} [t, {at}(t)]"))]
        }
        (Kind::Function, Kind::Point) if plane && is_upright(line) => {
            let tangent = format!("tangent({f}, {at})");
            vec![drawn("Tangent", Sign::Tangent, tangent)]
        }
        (_, Kind::Point) => {
            if let Some((equations, _)) = flow(rows, lines, row).filter(|f| f.1 == size(other)) {
                return path("Solution", &equations);
            }
            match (slope(line), line.objects.last()) {
                (Some(slope), _) if plane => path("Solution", &slope),
                (_, Some(Object::Field(field))) if field.outputs() == size(other) => {
                    path("Flow line", f)
                }
                _ => vec![],
            }
        }
        _ => vec![],
    }
}

/// Things to start with.
fn new(rows: &[Row], state: State) -> Menu {
    let write = |label: &str, icon: Icon, head: String, body: &str| {
        let start = head.len();
        entry(
            label,
            icon,
            Act::Write {
                text: format!("{head}{body}"),
                select: start..start + body.len(),
            },
        )
    };
    let put = |label: &str, sign: Sign, names: &[&str], place: Option<Spot>, usual: &str| {
        let head = format!("{} = ", free(names, rows));
        match place {
            Some(place) => {
                let line = head + &coordinates(place);
                entry(label, Icon::Drawn(sign), Act::Place(line))
            }
            None => write(label, Icon::Drawn(sign), head, usual),
        }
    };
    // An arrow to the origin would have no length.
    let tip = state.place.filter(|place| *place != [0.0; 2]);
    let f = free(&FUNCTIONS, rows);
    let entries = vec![
        write(
            "Function",
            Icon::Formula("f(x)"),
            format!("{f}(x) = "),
            "x^2",
        ),
        put("Vector", Sign::Vector, &VECTORS, tip, "(2, 1)"),
        write(
            "Matrix",
            Icon::Formula("[a, b; c, d]"),
            format!("{} = ", free(&MATRICES, rows)),
            "[1, 1; 0, 1]",
        ),
        put("Point", Sign::Point, &POINTS, state.place, "(1, 2)"),
        write(
            "Surface",
            Icon::Drawn(Sign::Cube),
            "z = ".into(),
            "x^2 - y^2",
        ),
        write("Field", Icon::Formula("F"), String::new(), "[-y, x]"),
        write(
            "Slider",
            Icon::Drawn(Sign::Range),
            format!("{} = ", free(&NUMBERS, rows)),
            "1",
        ),
        entry("View", Icon::Drawn(Sign::Plane), Act::Open(view(state))),
    ];
    Menu {
        title: "New".into(),
        entries,
    }
}

pub fn view(state: State) -> Menu {
    let (label, sign) = if state.deep {
        ("2D", Sign::Plane)
    } else {
        ("3D", Sign::Cube)
    };
    let pi = Entry {
        active: state.pi,
        ..entry("Count in π", Icon::Formula("π"), Act::Do(Command::Pi))
    };
    let entries = vec![
        command("Fit", Sign::Fit, Command::Fit),
        command("Reset", Sign::Home, Command::Reset),
        command(label, sign, Command::Deep),
        pi,
        entry("Export", Icon::Drawn(Sign::Share), Act::Open(export(state))),
        command("Open", Sign::Folder, Command::Open),
        command("Help", Sign::Help, Command::Help),
    ];
    Menu {
        title: "View".into(),
        entries,
    }
}

pub fn export(state: State) -> Menu {
    let paper = Entry {
        active: state.paper,
        status: if state.paper { "On" } else { "Off" }.into(),
        ..command("White paper", Sign::Page, Command::Paper)
    };
    let entries = vec![
        command("Copy picture", Sign::Copy, Command::CopyPicture),
        command("PNG", Sign::Picture, Command::Save("png")),
        command("SVG", Sign::Picture, Command::Save("svg")),
        command("PDF", Sign::Page, Command::Save("pdf")),
        command("Sheet", Sign::Page, Command::Save("plot")),
        paper,
    ];
    Menu {
        title: "Export".into(),
        entries,
    }
}

/// Sheets to open, by their first formulas.
pub fn open(recent: impl Iterator<Item = (PathBuf, Vec<Row>)>) -> Menu {
    let mut entries = vec![
        command("New", Sign::Plus, Command::New),
        command("Browse", Sign::Folder, Command::Browse),
    ];
    entries.extend(recent.take(6).map(|(path, rows)| {
        let label = rows.first().map_or(String::new(), |r| r.text.clone());
        let status = match rows.len() {
            0 | 1 => String::new(),
            count => format!("and {} more", count - 1),
        };
        Entry {
            status,
            ..entry(
                &label,
                Icon::Drawn(Sign::Page),
                Act::Do(Command::Sheet(path)),
            )
        }
    }));
    Menu {
        title: "Open".into(),
        entries,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use plot_core::sheet::evaluate;

    fn read(rows: &[Row]) -> Vec<Line> {
        let texts: Vec<String> = rows.iter().map(|r| r.text.clone()).collect();
        evaluate(&texts, [(-10.0, 10.0); 3], false)
    }
    fn rows(texts: &[&str]) -> Vec<Row> {
        texts.iter().map(|t| Row::new(*t)).collect()
    }
    /// Every entry of a menu and of the menus inside.
    fn all(menu: &Menu) -> Vec<Entry> {
        let mut found = vec![];
        for entry in &menu.entries {
            if let Act::Open(inner) = &entry.act {
                found.extend(all(inner));
            }
            found.push(entry.clone());
        }
        found
    }

    /// Add what each entry of a menu adds. Returns how many entries do.
    fn try_all(sheet: &[Row], menu: &Menu) -> usize {
        assert!(menu.entries.len() <= 8, "{}", menu.title);
        let mut count = 0;
        for entry in all(menu) {
            if let Icon::Formula(text) = entry.icon {
                assert!(crate::ring::read(text).is_some(), "{text}");
            }
            let Act::Add { renamed, lines } = &entry.act else {
                continue;
            };
            count += 1;
            let mut after = sheet.to_vec();
            for (row, text) in renamed {
                after[*row].text.clone_from(text);
            }
            after.extend(lines.iter().map(Row::new));
            for (row, line) in after.iter().zip(read(&after)) {
                let about = format!("{} {}: {}", menu.title, entry.label, row.text);
                assert_eq!(line.problem, None, "{about}");
                assert!(line.missing.is_empty(), "{about}: {:?}", line.missing);
            }
        }
        count
    }

    #[test]
    fn everything_that_the_ring_adds_works() {
        for (sheet, least) in [
            (&["sin(x)"][..], 7),
            (&["f(x) = x^3 - x", "g(x) = x"], 7),
            (&["y = x^2 - 3"], 7),
            (&["x^2 - 2 = y"], 7),
            (&["cos(t) + 1"], 7),
            (&["z = x^2 - y^2"], 5),
            (&["f(x, y) = x y"], 5),
            (&["x y + 1"], 5),
            (&["z = x y", "f(x, y) = x + y"], 6),
            (
                &["plane((0, 0, 1), (1, 1, 1))", "s = sphere((0, 0, 0), 3)"],
                1,
            ),
            (&["sphere((0, 0, 0), 3)", "s = sphere((1, 0, 0), 3)"], 0),
            (&["[-y, x]"], 4),
            (&["F(x, y, z) = [y, z, x]"], 4),
            (&["y' = x - y"], 1),
            (&["x' = [0, 1; -1, 0] x"], 1),
            (&["x' = A x", "A = [1, 2, 0; 0, 1, 0; 3, 0, 1]"], 1),
            (&["dv/dt = [v_2, -v_1]"], 1),
            (&["(x', y') = (y, -x)"], 1),
            (&["x' = y, y' = -x"], 1),
            (&["ω' = -sin(θ)", "θ' = ω"], 1),
            (&["x' = x (3 - y)", "y'(t) = y(t) (x(t) - 2)"], 1),
            (&["y' = -x", "x' = y"], 1),
            (&["y' = x y", "x' = [y, -x]"], 1),
            (&["slopefield(x y)", "P = (1, 1)"], 1),
            (&["P = (1, 2)"], 1),
            (&["(1, 2)", "Q = (3, 1)", "R = (0, 0)"], 7),
            (&["P = (1, 2, 3)", "Q = (1, 0, 0)"], 5),
            (&["v = (2, 1)"], 4),
            (&["[2; 1]", "u = (1, 1)"], 7),
            (&["v = (2, 1, 0)", "w = (0, 1, 1)"], 6),
            (&["[2, 1; 1, 3]", "v = (1, 1)"], 7),
            (&["A = [2, 1; 1, 3]"], 6),
            (&["A = [1, 2, 3; 4, 5, 6]"], 2),
            (&["{(0, 1), (1, 2), (2, 5)}"], 2),
            (&["{1, 2, 2, 5}"], 5),
        ] {
            let sheet = rows(sheet);
            let lines = read(&sheet);
            for place in [None, Some([0.5, -1.25])] {
                let state = State {
                    place,
                    ..State::default()
                };
                let menu = menu(&sheet, &lines, Some(0), state);
                let added = try_all(&sheet, &menu);
                let fits = if least == 0 {
                    added == 0
                } else {
                    added >= least
                };
                assert!(fits, "{} at {place:?}: {added}", sheet[0].text);
            }
        }
    }

    #[test]
    fn everything_that_several_lines_offer_works() {
        for (sheet, count) in [
            (&["sin(x)", "x/2"][..], 7),
            (&["f(x) = x^2", "g(x) = x + 2"], 7),
            (&["y = x^2 - 3", "cos(t) + 1"], 7),
            (&["f(x) = x^3", "taylor(f, 1, 2)"], 7),
            (&["f(x) = x^3", "tangent(f, 1)"], 7),
            (&["sin(x)", "cos(x)", "x/3"], 3),
            (&["line((0, 0), (1, 2))", "x^2"], 2),
            (&["x^2 + y^2 = 4", "y = x"], 1),
            (&["circle((0, 0), 2)", "x = 1", "x^2/2"], 1),
            (&["x = y^2", "g(y) = y + 1"], 1),
            (&["z = x y", "x^2 + y^2"], 5),
            (&["f(x, y) = x y", "z = 2", "z = x"], 3),
            (&["x^2 + y^2 + z^2 = 9", "x + y + z = 1"], 1),
            (&["sphere((0, 0, 0), 3)", "plane((0, 0, 1), (1, 1, 1))"], 1),
            (&["sphere((0, 0, 0), 3)", "sphere((1, 0, 0), 3)"], 0),
            (&["(1, 2)", "Q = (3, 1)"], 5),
            (&["P = (1, 2, 3)", "(0, 1, 1)"], 5),
            (&["P = (1, 2)", "(3, 1)", "(0, 0)"], 6),
            (&["(1, 2, 0)", "(3, 1, 1)", "(0, 0, 2)"], 4),
            (&["(1, 2)", "(3, 1)", "(0, 0)", "(-1, 3)"], 4),
            (&["v = [1, 2]", "[3, 1]"], 8),
            (&["[1; 2; 0]", "[3; 1; 1]"], 7),
            (&["[1; 2; 0]", "[3; 1; 1]", "[0; 1; 0]"], 3),
            (&["[2, 1; 1, 3]", "[0, 1; -1, 0]"], 4),
            (&["[2, 1; 1, 3]", "[1; 1]"], 2),
            (&["[2, 1; 1, 3]", "P = (1, 1)"], 2),
            (&["[2, 1; 1, 3]", "sin(x)"], 1),
            (&["(1, 1)", "[2; 1]"], 3),
            (&["(1, 1, 0)", "[2; 1; 1]"], 3),
            (&["x^2", "(1, 1)"], 1),
            (&["x' = y, y' = -x", "P = (1, 1)"], 1),
            (&["x' = [0, 1; -1, 0] x", "(1, 1)"], 1),
            (&["y' = x - y", "(1, 1)"], 1),
            (&["[-y, x]", "(1, 1)"], 1),
            (&["{1, 2, 3}", "{2, 5, 4}"], 1),
            (&["a = 1", "b = 2"], 0),
            (&["a = 1", "a x^2", "x + a"], 0),
            (&["(1, 1)", "[1; 2; 3]"], 0),
            (&["sin(", "x"], 0),
        ] {
            let sheet = rows(sheet);
            let lines = read(&sheet);
            let state = State {
                range: (-10.0, 10.0),
                ..State::default()
            };
            let mut chosen: Vec<usize> = (0..sheet.len()).collect();
            for _ in 0..2 {
                let menu = together(&sheet, &lines, &chosen, state);
                let texts: Vec<_> = chosen.iter().map(|row| &sheet[*row].text).collect();
                assert_eq!(try_all(&sheet, &menu), count, "{texts:?}");
                assert!(all(&menu).contains(&command("Remove", Sign::Trash, Command::Remove)));
                chosen.reverse();
            }
        }
    }

    #[test]
    fn any_two_lines_only_offer_what_works() {
        const LINES: &str = "sin(x) | f(x) = x^2 | y = x^2 - 3 | x + y = 1 | x = y^2 | x = 1 | y = 2
            | g(y) = y + 1 | cos(t) + 1 | f(x) = 3 | x^2 + y^2 = 4 | circle((0, 0), 2)
            | line((0, 0), (1, 2)) | tangent(x^2, 1) | r = 1 + cos(θ) | y > x
            | z = x y | x^2 + y^2 | f(x, y) = x | z = 2 | x + y + z = 1 | x^2 + y^2 + z^2 = 9
            | sphere((0, 0, 0), 3) | plane((0, 0, 1), (1, 1, 1)) | z^2 = 4
            | (cos(u) sin(v), sin(u) sin(v), cos(v)) | (1, 2) | P = (3, 1) | (1, 2, 3) | Q = (0, 1, 1)
            | [1, 2] | v = [3, 1] | [1; 2; 0] | w = (1, 0, 2) | [2, 1; 1, 3] | A = [1, 1; 0, 2]
            | [1, 0, 0; 0, 2, 0; 0, 1, 1] | B = [1, 2, 3; 4, 5, 6] | {1, 2, 3}
            | d = {(1, 1), (2, 3), (3, 4)} | {(1, 2, 3), (0, 1, 1)} | [-y, x] | F(x, y, z) = [y, z, x]
            | y' = x - y | x' = [0, 1; -1, 0] x | x' = y, y' = -x | (3cos(t), 2sin(t))
            | (cos(t), sin(t), t) | segment((0, 0), (1, 1)) | angle((1, 0), (0, 1))
            | integral(x^2, 0, 1) | area(x^2, x) | intersect(x^2, x) | intersect(z = x y, z = 1)
            | a = 2 | 2 + 3 | 3 = 3 | # note |";
        let all: Vec<&str> = LINES.split('|').map(str::trim).collect();
        let state = State {
            range: (-10.0, 10.0),
            ..State::default()
        };
        for a in &all {
            for b in all.iter().filter(|b| *b != a) {
                let sheet = rows(&[a, b]);
                let lines = read(&sheet);
                // Some of them have the same name.
                if lines.iter().any(|line| line.problem.is_some()) {
                    continue;
                }
                try_all(&sheet, &menu(&sheet, &lines, Some(0), state));
                try_all(&sheet, &together(&sheet, &lines, &[0, 1], state));
            }
        }
    }

    #[test]
    fn several_lines_are_combined_in_the_order_they_were_chosen() {
        let sheet = rows(&["x^2", "a = 1", "x - 1", "x^2 + y^2 = 9"]);
        let add = |chosen: &[usize], label: &str| {
            let menu = together(&sheet, &read(&sheet), chosen, State::default());
            let found = all(&menu).into_iter().find(|entry| entry.label == label);
            match found.map(|entry| entry.act) {
                Some(Act::Add { renamed, lines }) => (renamed, lines),
                other => panic!("{label}: {other:?}"),
            }
        };
        let named = |row: usize, text: &str| (row, text.to_owned());
        assert_eq!(
            add(&[2, 0], "Compose"),
            (
                vec![named(2, "f(x) = x - 1"), named(0, "g(x) = x^2")],
                vec!["f(g(x))".into()]
            )
        );
        assert_eq!(
            add(&[3, 0], "Intersect"),
            (
                vec![named(0, "f(x) = x^2")],
                vec!["intersect(x^2 + y^2 = 9, f)".into()]
            )
        );
        assert_eq!(
            add(&[0, 2], "Area").1,
            ["area(f, g, b, c)", "b = 0", "c = 2"],
            "a is taken, and these two never meet"
        );
    }

    #[test]
    fn templates_work_and_select_what_to_replace() {
        let sheet = rows(&["f(x) = 1", "v = (1, 1)", "a = 2"]);
        let menu = menu(&sheet, &read(&sheet), None, State::default());
        assert_eq!(menu.entries.len(), 8);
        for entry in &menu.entries {
            let Act::Write { text, select } = &entry.act else {
                continue;
            };
            let mut after = sheet.clone();
            after.push(Row::new(text));
            let line = read(&after).pop().unwrap();
            assert_eq!(line.problem, None, "{text}");
            assert!(text.ends_with(&text[select.clone()]) && !select.is_empty());
        }
    }

    #[test]
    fn broken_lines_still_offer_the_common_actions() {
        let sheet = rows(&["sin(", "foo(3)"]);
        for row in 0..2 {
            let menu = menu(&sheet, &read(&sheet), Some(row), State::default());
            assert!(
                menu.entries
                    .iter()
                    .any(|e| e.act == Act::Do(Command::Remove))
            );
            assert!(
                !menu
                    .entries
                    .iter()
                    .any(|e| matches!(e.act, Act::Add { .. }))
            );
        }
    }
}
