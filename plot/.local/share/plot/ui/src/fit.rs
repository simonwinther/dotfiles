//! Finds the part of the plane or of space that shows a sheet well.
use crate::engine::{Row, Stage};
use plot_core::{
    flow, marks,
    mesh::{Space, body},
    numeric,
    program::{Machine, Program},
    sheet::{Kind, Line, Object},
    view::{Spot, View},
};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fit {
    /// A sheet that has just been opened, with a horizontal range if someone asked for one.
    First(Option<(f64, f64)>),
    /// A line that has just been written, unless it can already be seen.
    Line(usize),
    Everything,
}

/// What a view has to show.
#[derive(Clone, Copy, PartialEq)]
enum Want {
    /// Everything, unless the view already shows a fair part of it.
    Fair,
    /// One line, next to what can already be seen.
    Also(usize),
    All,
    /// Everything there is over exactly this horizontal range.
    Heights,
}

/// The part of a view that nothing covers, which reaches from the right and lower edges equally
/// far to the other side of its middle.
fn free(view: &View, middle: Spot) -> View {
    View {
        center: view.to_plane(middle),
        size: [0, 1].map(|k| 2.0 * (view.size[k] - middle[k])),
        ..*view
    }
}
/// The whole view around its free part.
pub fn spread(free: &View, middle: Spot, size: Spot) -> View {
    let off = [0, 1].map(|k| (middle[k] - size[k] / 2.0) / free.unit[k]);
    View {
        center: [free.center[0] - off[0], free.center[1] + off[1]],
        size,
        ..*free
    }
}

/// The stage that answers a request, or nothing when the current one is good enough. `middle`
/// is the middle of the part of the window that nothing covers.
pub fn find(fit: Fit, lines: &[Line], rows: &[Row], stage: &Stage, middle: Spot) -> Option<Stage> {
    let whole = |found: View, view: &View| Stage::Plane(spread(&found, middle, view.size));
    match (fit, stage) {
        (Fit::First(range), Stage::Plane(view)) => {
            let start = View::standard(free(view, middle).size);
            if is_deep(lines, rows) {
                return Some(Stage::Space(enclosing(lines, rows, &Space::default())));
            }
            let (start, want) = match range {
                Some(range) => (View::new(range, start.range(1), start.size), Want::Heights),
                None => (start, Want::Fair),
            };
            let found = fitted(lines, rows, &start, want).unwrap_or(start);
            Some(whole(found, view))
        }
        (Fit::First(_), Stage::Space(_)) => None,
        (Fit::Everything, Stage::Plane(view)) => {
            let part = free(view, middle);
            Some(whole(fitted(lines, rows, &part, Want::All)?, view))
        }
        (Fit::Everything, Stage::Space(space)) => Some(Stage::Space(enclosing(lines, rows, space))),
        (Fit::Line(row), stage) => {
            let (line, own) = (lines.get(row..=row)?, rows.get(row..=row)?);
            match stage {
                Stage::Plane(view) => {
                    let part = free(view, middle);
                    fitted(line, own, &part, Want::Fair)?;
                    Some(whole(fitted(lines, rows, &part, Want::Also(row))?, view))
                }
                Stage::Space(space) => {
                    let wanted = enclosing(line, own, space);
                    let inside = (0..3).all(|k| {
                        let ((low, high), (left, right)) = (space.range(k), wanted.range(k));
                        // Half of the box may be empty, which keeps one scale for several lines.
                        low <= left && high >= right && (k < 2 || right - left > 0.2 * (high - low))
                    });
                    (!inside).then(|| Stage::Space(enclosing(lines, rows, space)))
                }
            }
        }
    }
}

/// Whether a sheet is about space rather than the plane.
pub fn is_deep(lines: &[Line], rows: &[Row]) -> bool {
    lines
        .iter()
        .zip(rows)
        .filter(|(_, row)| !row.hidden)
        .any(|(line, _)| {
            line.objects.iter().any(|o| {
                o.is_spatial() || matches!(o, Object::Surface(_)) && line.kind == Kind::Surface
            })
        })
}

/// The heights of a function, from the lowest to the highest.
struct Heights {
    all: Vec<f64>,
    turns: Vec<f64>,
}

impl Heights {
    fn new(f: &Arc<Program>, (from, to): (f64, f64)) -> Option<Self> {
        let at: Vec<f64> = (0..=400)
            .map(|i| from + (to - from) * f64::from(i) / 400.0)
            .collect();
        let mut all = numeric::values(f, &at);
        all.retain(|y| y.is_finite());
        all.sort_by(f64::total_cmp);
        let turns = numeric::turns(f, from, to).into_iter().map(|turn| turn.1);
        (!all.is_empty()).then(|| Self {
            turns: turns.collect(),
            all,
        })
    }
    fn within(&self, (low, high): (f64, f64)) -> &[f64] {
        let first = self.all.partition_point(|y| *y < low);
        let last = self.all.partition_point(|y| *y <= high);
        &self.all[first..last.max(first)]
    }
    /// Whether these heights give an idea of the function, so that nothing close by is missing.
    fn is_clear(&self, (low, high): (f64, f64)) -> bool {
        let seen = |y: &f64| (low..=high).contains(y);
        let (least, most) = self
            .turns
            .iter()
            .fold((low, high), |(low, high), y| (low.min(*y), high.max(*y)));
        10 * self.within((low, high)).len() >= self.all.len()
            && (self.turns.iter().all(seen)
                || self.turns.iter().any(seen) && most - least > 4.0 * (high - low))
    }
    /// The heights that set the function apart.
    fn telling(&self) -> (f64, f64) {
        let (lowest, highest) = (self.all[0], self.all[self.all.len() - 1]);
        let (mut low, mut high) = self
            .turns
            .iter()
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), y| {
                (low.min(*y), high.max(*y))
            });
        if lowest < 0.0 && highest > 0.0 {
            (low, high) = (low.min(0.0), high.max(0.0));
        }
        // Beyond its turning points and zeros, show a bit of where it goes.
        let further = 0.5 * (high - low);
        (low, high) = ((low - further).max(lowest), (high + further).min(highest));
        if further > 0.0 && 10 * self.within((low, high)).len() >= self.all.len() {
            return (low, high);
        }
        // Leave out the steepest parts, which would flatten everything else.
        let pick = |share: f64| self.all[((self.all.len() - 1) as f64 * share) as usize];
        let (low, high) = (pick(0.25), pick(0.75));
        let further = 0.5 * (high - low);
        ((low - further).max(lowest), (high + further).min(highest))
    }
}

/// The part of the plane that shows what is wanted, or nothing when the view already does.
fn fitted(lines: &[Line], rows: &[Row], view: &View, want: Want) -> Option<View> {
    const ROOM: f64 = 0.12;
    let shown = || {
        lines
            .iter()
            .zip(rows)
            .enumerate()
            .filter(|(_, (_, row))| !row.hidden)
            .flat_map(|(row, (line, _))| line.objects.iter().map(move |object| (row, object)))
    };
    let mut bounds = marks::extent(shown().map(|(_, object)| object));
    let sized = bounds.is_some();
    if let Some((low, high)) = &mut bounds {
        // The origin gives positions and vectors their meaning.
        let alone = low == high;
        for k in 0..2 {
            let width = high[k] - low[k];
            let near = 2.0 * width + 1.0;
            if low[k] > 0.0 && (low[k] < near || alone) {
                low[k] = 0.0;
            } else if high[k] < 0.0 && (-high[k] < near || alone) {
                high[k] = 0.0;
            }
        }
    }
    let across = match bounds {
        Some((low, high)) if want != Want::Heights => (low[0], high[0]),
        _ => view.range(0),
    };
    for (row, object) in shown() {
        let Object::Function { f, sideways: false } = object else {
            continue;
        };
        let Some(heights) = Heights::new(f, across) else {
            continue;
        };
        let (low, high) = match want {
            Want::Fair if heights.is_clear(view.range(1)) => continue,
            Want::Also(new) if row != new => match heights.within(view.range(1)) {
                [] => continue,
                [only] => (*only, *only),
                [low, .., high] => (*low, *high),
            },
            _ => heights.telling(),
        };
        let (a, b) = bounds.get_or_insert(([across.0, low], [across.1, high]));
        a[1] = a[1].min(low);
        b[1] = b[1].max(high);
    }
    let (mut low, mut high) = bounds?;
    let inside = |p: Spot| (0..2).all(|k| (view.range(k).0..=view.range(k).1).contains(&p[k]));
    if want == Want::Fair && inside(low) && inside(high) {
        return None;
    }
    for k in 0..2 {
        let width = (high[k] - low[k])
            .max(1e-6 * (low[k].abs() + high[k].abs()))
            .max(1e-9);
        // Functions keep their horizontal range.
        let room = if k == 0 && !sized { 0.0 } else { ROOM * width };
        (low[k], high[k]) = (low[k] - room, high[k] + room);
    }
    if want == Want::Heights {
        return Some(View::new(across, (low[1], high[1]), view.size));
    }
    let mut fitted = View::new((low[0], high[0]), (low[1], high[1]), view.size);
    // Shapes and vectors need equal scales. Functions may be stretched when they are very flat or steep.
    let (a, b) = (fitted.unit[0], fitted.unit[1]);
    if sized || (0.25..4.0).contains(&(a / b)) {
        fitted.unit = [a.min(b); 2];
    }
    Some(fitted)
}

/// The box that shows everything in space.
pub fn enclosing(lines: &[Line], rows: &[Row], space: &Space) -> Space {
    let mut places = vec![];
    let (mut endless, mut flows, mut paths) = (false, false, false);
    for (line, _) in lines.iter().zip(rows).filter(|(_, row)| !row.hidden) {
        for object in &line.objects {
            match object {
                Object::Surface(_)
                | Object::Solid(_)
                | Object::Seam { .. }
                | Object::Field(_)
                | Object::Function { .. }
                | Object::Line(..) => {
                    endless = true;
                }
                Object::Flow(_) => flows = true,
                Object::Orbit { f, start } if start.len() == 3 => {
                    let corners = flow::reach(f, start).into_iter().flatten();
                    places.extend(corners.map(|p| [p[0], p[1], p[2]]));
                    paths = true;
                }
                _ => {
                    let body = body(
                        object,
                        &Space {
                            half: [1.0; 3],
                            center: [0.0; 3],
                            ..*space
                        },
                        1.0,
                    );
                    let ends = body.arrows.iter().flat_map(|a| [a.from, a.to]);
                    let points = body.dots.iter().copied().chain(ends);
                    let points =
                        points.chain(body.lines.iter().flat_map(|l| l.path.iter().copied()));
                    let points = points.chain(body.mesh.vertices.iter().map(|v| v.at));
                    places.extend(points.map(|p| p.map(f64::from)));
                }
            }
        }
    }
    let usual = Space {
        center: [0.0; 3],
        half: [5.0; 3],
        ..*space
    };
    if places.is_empty() {
        return raised(lines, rows, usual);
    }
    places.push([0.0; 3]);
    let mut around = usual.around(places.into_iter());
    if endless || flows && !paths {
        for k in 0..3 {
            let reach = (around.half[k] + around.center[k].abs()).max(5.0);
            (around.center[k], around.half[k]) = (0.0, reach);
        }
    }
    // Vectors and shapes need the same scale along every axis.
    let widest = around.half.into_iter().fold(0.0, f64::max);
    Space {
        half: [widest; 3],
        ..around
    }
}

/// The height that shows a fair part of the surfaces, or the same height when it already does.
fn raised(lines: &[Line], rows: &[Row], mut space: Space) -> Space {
    const SIDE: usize = 24;
    let (left, front) = (space.range(0), space.range(1));
    let at =
        |(low, high): (f64, f64), i: usize| low + (high - low) * (i as f64 + 0.5) / SIDE as f64;
    let (x, y): (Vec<f64>, Vec<f64>) = (0..SIDE * SIDE)
        .map(|i| (at(left, i % SIDE), at(front, i / SIDE)))
        .unzip();
    let shown = lines
        .iter()
        .zip(rows)
        .filter(|(_, row)| !row.hidden)
        .flat_map(|(line, _)| &line.objects);
    for object in shown {
        let Object::Surface(f) = object else { continue };
        let mut heights = vec![0.0; x.len()];
        Machine::new(f.clone()).run(&[&x, &y], &mut [&mut heights]);
        heights.retain(|z| z.is_finite());
        let (low, high) = space.range(2);
        let visible = heights.iter().filter(|z| (low..=high).contains(*z)).count();
        if visible * 6 >= heights.len() {
            continue;
        }
        heights.sort_by(f64::total_cmp);
        let pick = |share: f64| heights[((heights.len() - 1) as f64 * share) as usize];
        let (low, high) = (pick(0.03).min(0.0), pick(0.97).max(0.0));
        space.center[2] = 0.5 * (low + high);
        space.half[2] = 0.55 * (high - low).max(1e-6);
    }
    space
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The heights that a small window first shows for these formulas.
    fn first(texts: &[&str], range: Option<(f64, f64)>) -> ((f64, f64), (f64, f64)) {
        let rows: Vec<Row> = texts.iter().map(|text| Row::new(*text)).collect();
        let texts: Vec<String> = texts.iter().map(|text| text.to_string()).collect();
        let lines = plot_core::sheet::evaluate(&texts, [(-10.0, 10.0); 3], false);
        let size = [600.0, 320.0];
        let stage = Stage::Plane(View::standard(size));
        match find(Fit::First(range), &lines, &rows, &stage, [300.0, 160.0]) {
            Some(Stage::Plane(view)) => (view.range(0), view.range(1)),
            _ => panic!("not in the plane"),
        }
    }

    #[test]
    fn functions_that_can_be_recognized_keep_the_usual_view() {
        let usual = first(&["sin(x)"], None);
        for text in [
            "x^2",
            "x^3",
            "exp(x)",
            "ln(x)",
            "1/x",
            "tan(x)",
            "x^4 - 5x^2 + 4",
            "exp(x) sin(x)",
        ] {
            assert_eq!(first(&[text], None), usual, "{text}");
        }
        assert_eq!(first(&["x^2", "[1, 2]"], None), usual);
    }

    #[test]
    fn other_functions_move_the_view_to_their_turns() {
        for (text, low, high) in [
            ("x^3 - 12x", -16.0, 16.0),
            ("x^2 - 10", -10.0, 0.0),
            ("10 sin(x) + 10", 0.0, 20.0),
            ("x sin(x)", -4.8, 7.9),
            ("x^2 + 200", 200.0, 220.0),
            ("400 / (x - 3)", -60.0, 60.0),
        ] {
            let (_, (bottom, top)) = first(&[text], None);
            assert!(bottom <= low && top >= high, "{text}: {bottom} to {top}");
            assert!(
                top - bottom < 6.0 * (high - low),
                "{text}: {bottom} to {top}"
            );
        }
    }

    #[test]
    fn a_distant_point_is_shown_next_to_the_origin() {
        let (across, up) = first(&["(50, -30)"], None);
        assert!(across.0 < 0.0 && across.1 > 50.0 && up.0 < -30.0 && up.1 > 0.0);
        assert!(across.1 - across.0 < 200.0);
    }

    #[test]
    fn a_wanted_range_is_kept_exactly() {
        let (across, (low, high)) = first(&["sin(x)", "[2, 0]"], Some((0.0, 1.0)));
        assert!((across.0 - 0.0).abs() < 1e-9 && (across.1 - 1.0).abs() < 1e-9);
        assert!(
            (-0.2..0.0).contains(&low) && (0.8..1.1).contains(&high),
            "{low} to {high}"
        );
    }
}
