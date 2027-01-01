//! What lies under the pointer.
use crate::{
    engine::{Drawing, Row, Stage},
    space::is_hidden,
};
use plot_core::{
    format,
    marks::Mark,
    program::Machine,
    raster,
    sheet::{Line, Object},
    view::{Spot, View},
};

/// How close the pointer has to come, in pixels.
const NEAR: f64 = 9.0;
const NEAR_POINT: f64 = 12.0;

#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub row: usize,
    /// On the screen, or nothing when it is everywhere.
    pub at: Option<Spot>,
    /// On the plane, for special places such as zeros and extremes.
    pub exact: Option<Spot>,
    /// Whether a dot shows the place.
    pub dot: bool,
    pub text: String,
}

/// The closest of everything that was offered.
#[derive(Default)]
struct Best(Option<(f64, Found)>);
impl Best {
    fn offer(&mut self, distance: f64, found: impl FnOnce() -> Found) {
        if self.0.as_ref().is_none_or(|(least, _)| distance < *least) {
            self.0 = Some((distance, found()));
        }
    }
    fn found(self) -> Option<Found> {
        self.0.map(|(_, found)| found)
    }
}

fn apart(a: Spot, b: Spot) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

/// The position on a straight line that is closest to a point.
fn closest(p: Spot, a: Spot, b: Spot) -> Spot {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let length = dx * dx + dy * dy;
    let along = if length > 0.0 {
        (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / length).clamp(0.0, 1.0)
    } else {
        0.0
    };
    [a[0] + along * dx, a[1] + along * dy]
}

/// A coordinate with the digits that can be seen at this scale.
fn visible(value: f64, unit: f64) -> f64 {
    format::rounded(value, 1.0 / unit)
}

fn position(view: &View, p: Spot) -> String {
    format::position(
        &[visible(p[0], view.unit[0]), visible(p[1], view.unit[1])],
        10,
    )
}

/// The coordinates of a vector, and its length.
fn vector(v: &[f64]) -> String {
    let length = v.iter().map(|c| c * c).sum::<f64>().sqrt();
    format!(
        "{}  ‖ {} ‖",
        format::position(v, 8),
        format::number(length, 5)
    )
}

/// Exact coordinates, such as π/2, where there are any.
fn exact(p: Spot) -> String {
    let text = |v: f64| format::exact(v).map_or_else(|| format::number(v, 6), |e| e.to_string());
    format!("({}, {})", text(p[0]), text(p[1]))
}

/// The closest thing on the plane.
pub fn on_plane(drawing: &Drawing, rows: &[Row], view: &View, pointer: Spot) -> Option<Found> {
    let shown = |row: usize| {
        rows.get(row)
            .is_some_and(|r| !r.hidden && r.text == drawing.rows[row].text)
    };
    let special = drawing
        .special
        .iter()
        .filter(|s| shown(s.row))
        .map(|s| (apart(view.to_screen(s.at), pointer), s));
    if let Some((_, special)) = special
        .filter(|(d, _)| *d < NEAR)
        .min_by(|a, b| a.0.total_cmp(&b.0))
    {
        let text = format!("{}  {}", special.what.label(), exact(special.at));
        return Some(Found {
            row: special.row,
            at: Some(view.to_screen(special.at)),
            exact: Some(special.at.map(format::cleaned)),
            dot: true,
            text,
        });
    }
    let mut best = Best::default();
    for (row, marks) in drawing
        .marks
        .iter()
        .enumerate()
        .filter(|(row, _)| shown(*row))
    {
        let line = &drawing.lines[row];
        let name = line.name().map(|n| format!("{n} = ")).unwrap_or_default();
        let found = |at: Spot, text: String| Found {
            row,
            at: Some(at),
            exact: None,
            dot: true,
            text,
        };
        for (marks, object) in marks.iter().zip(&line.objects) {
            // Lines that fill the plane say less about a place than the velocity there.
            let covers = matches!(object, Object::Slopes(_) | Object::Flow(_));
            for mark in marks.iter().filter(|_| !covers) {
                match mark {
                    // Points lie on top, so they win against curves that pass through them.
                    Mark::Dots(dots) => {
                        for dot in dots {
                            let at = view.to_screen(*dot);
                            let distance = apart(at, pointer);
                            if distance < NEAR_POINT {
                                best.offer(distance - NEAR_POINT, || {
                                    found(at, format!("{name}{}", format::position(dot, 8)))
                                });
                            }
                        }
                    }
                    Mark::Arrow { from, to, .. } if !matches!(object, Object::Orbit { .. }) => {
                        let (start, tip) = (view.to_screen(*from), view.to_screen(*to));
                        let distance = apart(closest(pointer, start, tip), pointer);
                        if distance < NEAR {
                            let v = [to[0] - from[0], to[1] - from[1]];
                            best.offer(distance - 1.0, || match object {
                                Object::Matrix(_) => found(tip, format::position(&v, 8)),
                                _ => found(tip, format!("{name}{}", vector(&v))),
                            });
                        }
                    }
                    Mark::Stroke { paths, .. } => {
                        if let Some((distance, at)) = on_paths(paths, view, pointer) {
                            let at = refined(object, view, at);
                            best.offer(distance, || found(view.to_screen(at), position(view, at)));
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    best.found()
        .or_else(|| everywhere(drawing, &shown, view, pointer))
}

/// The closest position on curves, if it is close enough.
fn on_paths(paths: &[Vec<Spot>], view: &View, pointer: Spot) -> Option<(f64, Spot)> {
    let mut best: Option<(f64, Spot)> = None;
    for path in paths {
        let mut before: Option<Spot> = None;
        for p in path {
            let at = view.to_screen(*p);
            let from = before.replace(at).unwrap_or(at);
            // Most parts are far away, which two comparisons show.
            let beside =
                (from[0].min(at[0]) - NEAR..=from[0].max(at[0]) + NEAR).contains(&pointer[0]);
            if !beside
                || !(from[1].min(at[1]) - NEAR..=from[1].max(at[1]) + NEAR).contains(&pointer[1])
            {
                continue;
            }
            let near = closest(pointer, from, at);
            let distance = apart(near, pointer);
            if distance < best.map_or(NEAR, |(least, _)| least) {
                best = Some((distance, view.to_plane(near)));
            }
        }
    }
    best
}

/// The function's own value next to a position on its drawn path.
fn refined(object: &Object, view: &View, at: Spot) -> Spot {
    let Object::Function { f, sideways } = object else {
        return at;
    };
    let axis = usize::from(*sideways);
    let input = visible(at[axis], view.unit[axis]);
    let value = Machine::new(f.clone()).at(&[input]);
    // Close to a jump, the rounded position may lie on the other side.
    let other = 1 - axis;
    let close = (value - at[other]).abs() * view.unit[other] < 3.0 * NEAR;
    if !close {
        return at;
    }
    let mut place = [input; 2];
    place[other] = value;
    place
}

/// Values of functions and fields that cover the whole plane.
fn everywhere(
    drawing: &Drawing,
    shown: &dyn Fn(usize) -> bool,
    view: &View,
    pointer: Spot,
) -> Option<Found> {
    let at = view.to_plane(pointer);
    let at = [visible(at[0], view.unit[0]), visible(at[1], view.unit[1])];
    let lines = drawing
        .lines
        .iter()
        .enumerate()
        .filter(|(row, _)| shown(*row));
    let mut values = lines.filter_map(|(row, line)| Some((row, value(line, at)?)));
    values.next().map(|(row, value)| Found {
        row,
        at: None,
        exact: None,
        dot: false,
        text: format!("{} ↦ {value}", format::position(&at, 10)),
    })
}

fn value(line: &Line, at: Spot) -> Option<String> {
    match line.objects.first()? {
        Object::Surface(f) => {
            let value = Machine::new(f.clone()).at(&at);
            value.is_finite().then(|| format::number(value, 5))
        }
        Object::Field(f) | Object::Flow(f) if f.outputs() == 2 => {
            let mut vector = [0.0; 2];
            Machine::new(f.clone()).point(&at, &mut vector);
            vector
                .iter()
                .all(|v| v.is_finite())
                .then(|| format::position(&vector, 4))
        }
        _ => None,
    }
}

/// The closest line, arrow or point in space, or else the surface in front.
pub fn in_space(drawing: &Drawing, rows: &[Row], density: f64, pointer: Spot) -> Option<Found> {
    let (picture, camera) = drawing.picture.as_ref()?;
    let Stage::Space(space) = &drawing.stage else {
        return None;
    };
    let shown = |row: usize| {
        rows.get(row)
            .is_some_and(|r| !r.hidden && r.text == drawing.rows[row].text)
    };
    let on_screen = |[x, y, _]: [f32; 3]| [x, y].map(|v| f64::from(v) / density);
    // The visible place between two positions of the box that appears closest to the pointer:
    // how far away it is, where it appears, and where it is.
    let close = |from: [f32; 3], to: [f32; 3]| {
        let (from, to) = raster::inside(from, to)?;
        let ends = [from, to].map(|p| camera.project(p));
        let [start, end] = ends.map(on_screen);
        let at = closest(pointer, start, end);
        let distance = apart(at, pointer);
        if distance >= NEAR_POINT {
            return None;
        }
        let along = apart(start, at) / apart(start, end).max(f64::MIN_POSITIVE);
        let near = ends[0][2] + (ends[1][2] - ends[0][2]) * along as f32;
        let pixel = at.map(|v| (v * density) as f32);
        let place = space.unboxed(camera.unproject(pixel, near));
        (!is_hidden([pixel[0], pixel[1], near], picture)).then_some((distance, at, place))
    };
    let position = |place: [f64; 3]| {
        let digits = |k: usize| format::rounded(place[k], space.half[k] / 200.0);
        format::position(&[0, 1, 2].map(digits), 5)
    };
    let mut best = Best::default();
    let bodies = drawing.bodies.iter().enumerate();
    for (row, bodies) in bodies.filter(|(row, _)| shown(*row)) {
        let line = &drawing.lines[row];
        let name = line.name().map(|n| format!("{n} = ")).unwrap_or_default();
        let found = |at: Spot, dot: bool, text: String| Found {
            row,
            at: Some(at),
            exact: None,
            dot,
            text,
        };
        for (body, object) in bodies.iter().zip(&line.objects) {
            let points = match object {
                // Lines that fill the space would always be closest.
                Object::Field(_) | Object::Flow(_) => continue,
                Object::Point(p) => std::slice::from_ref(p),
                Object::Points(points) => points,
                _ => &[],
            };
            for (dot, point) in body.dots.iter().zip(points) {
                if let Some((distance, at, _)) = close(*dot, *dot) {
                    best.offer(distance - NEAR_POINT, || {
                        found(at, false, format!("{name}{}", format::position(point, 8)))
                    });
                }
            }
            for arrow in &body.arrows {
                let Some((distance, at, _)) = close(arrow.from, arrow.to) else {
                    continue;
                };
                let tip = raster::inside(arrow.to, arrow.to);
                let at = tip.map_or(at, |(tip, _)| on_screen(camera.project(tip)));
                if distance < NEAR && !matches!(object, Object::Orbit { .. }) {
                    best.offer(distance - 1.0, || match object {
                        Object::Vector { from, to } => {
                            let v: Vec<f64> = from.iter().zip(to).map(|(a, b)| b - a).collect();
                            found(at, false, format!("{name}{}", vector(&v)))
                        }
                        _ => found(at, false, position(space.unboxed(arrow.to))),
                    });
                }
            }
            for pair in body.lines.iter().flat_map(|line| line.path.windows(2)) {
                if let Some((distance, at, place)) = close(pair[0], pair[1])
                    && distance < NEAR
                {
                    best.offer(distance, || found(at, true, position(place)));
                }
            }
        }
    }
    best.found()
        .or_else(|| on_surface(drawing, &shown, density, pointer))
}

/// The surface in front, or the arrow of a field.
fn on_surface(
    drawing: &Drawing,
    shown: &dyn Fn(usize) -> bool,
    density: f64,
    pointer: Spot,
) -> Option<Found> {
    let (picture, camera) = drawing.picture.as_ref()?;
    let Stage::Space(space) = &drawing.stage else {
        return None;
    };
    let pixel = pointer.map(|v| (v * density).floor());
    let around = [
        [0.0, 0.0],
        [2.0, 0.0],
        [-2.0, 0.0],
        [0.0, 2.0],
        [0.0, -2.0],
        [4.0, 0.0],
        [-4.0, 0.0],
        [0.0, 4.0],
        [0.0, -4.0],
    ];
    let (row, at, near) = around.iter().find_map(|by| {
        let at = [pixel[0] + by[0] * density, pixel[1] + by[1] * density].map(f64::floor);
        let index = picture.index(at[0] as f32, at[1] as f32)?;
        let row = picture.owner(index).filter(|row| shown(*row))?;
        Some((row, at, picture.near[index]))
    })?;
    let mut place = space.unboxed(camera.unproject(at.map(|v| v as f32 + 0.5), near));
    for (k, value) in place.iter_mut().enumerate() {
        *value = format::rounded(*value, space.half[k] / 200.0);
    }
    if let Some(Object::Surface(f)) = drawing.lines[row].objects.first() {
        let height = Machine::new(f.clone()).at(&place[..2]);
        if height.is_finite() {
            place[2] = height;
        }
    }
    Some(Found {
        row,
        at: Some(at.map(|v| (v + 0.5) / density)),
        exact: None,
        dot: false,
        text: format::position(&place, 5),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        engine::{Engine, Job, Stage},
        theme::Palette,
    };
    use plot_core::mesh::Space;

    fn drawing(texts: &[&str], stage: Stage) -> (Drawing, Vec<Row>) {
        let rows: Vec<Row> = texts.iter().map(|t| Row::new(*t)).collect();
        let job = Job {
            rows: rows.clone(),
            stage,
            size: [800.0, 560.0],
            density: 1.0,
            middle: [400.0, 280.0],
            rough: false,
            play: None,
            strong: vec![],
            palette: Palette::default(),
            fit: None,
        };
        (Engine::default().draw(&job), rows)
    }

    #[test]
    fn curves_points_and_vectors_tell_where_they_are() {
        let view = View::standard([800.0, 560.0]);
        let (drawing, mut rows) = drawing(
            &["sin(x)", "P = (3, 4)", "v = (-3, -4)", "x + 5"],
            Stage::Plane(view),
        );
        let text = |rows: &[Row], at: Spot, off: Spot| {
            let at = view.to_screen(at);
            on_plane(&drawing, rows, &view, [at[0] + off[0], at[1] + off[1]])
                .map(|f| (f.row, f.text))
        };
        assert_eq!(
            text(&rows, [std::f64::consts::FRAC_PI_2, 1.0], [2.0, 3.0]),
            Some((0, "Maximum  (π/2, 1)".into()))
        );
        assert_eq!(text(&rows, [0.5, 0.5f64.sin()], [0.0, 3.0]).unwrap().0, 0);
        assert_eq!(
            text(&rows, [3.0, 4.0], [6.0, 6.0]),
            Some((1, "P = (3, 4)".into()))
        );
        assert_eq!(
            text(&rows, [-1.5, -2.0], [1.0, 1.0]),
            Some((2, "v = (−3, −4)  ‖ 5 ‖".into()))
        );
        assert_eq!(text(&rows, [6.0, -5.0], [0.0, 0.0]), None);
        rows[1].hidden = true;
        assert_eq!(text(&rows, [3.0, 4.0], [0.0, 0.0]), None);
    }

    #[test]
    fn heights_and_fields_have_values_everywhere() {
        let view = View::standard([800.0, 560.0]);
        let at = view.to_screen([2.0, 1.0]);
        let (relief, rows) = drawing(&["x y"], Stage::Plane(view));
        assert_eq!(
            on_plane(&relief, &rows, &view, at).unwrap().text,
            "(2, 1) ↦ 2"
        );
        let (field, rows) = drawing(&["[-y, x]"], Stage::Plane(view));
        assert_eq!(
            on_plane(&field, &rows, &view, at).unwrap().text,
            "(2, 1) ↦ (−1, 2)"
        );
    }

    #[test]
    fn surfaces_in_space_are_found_through_the_picture() {
        let space = Space {
            tilt: std::f64::consts::FRAC_PI_2,
            turn: 0.0,
            ..Space::default()
        };
        let (drawing, rows) = drawing(&["z = 2"], Stage::Space(space));
        let found = in_space(&drawing, &rows, 1.0, [400.0, 280.0]).unwrap();
        assert!(found.row == 0 && found.text.ends_with(", 2)"), "{found:?}");
        assert_eq!(in_space(&drawing, &rows, 1.0, [5.0, 5.0]), None);
    }

    #[test]
    fn lines_in_space_are_found_along_their_whole_length() {
        let space = Space::default();
        let texts = [
            "v = [3, 0, 3]",
            "(4cos(t), 4sin(t), -3)",
            "P = (-3, -3, 2)",
            "segment((4, 4, -5), (4, -4, -5))",
            "z = -4.5",
        ];
        let (drawing, mut rows) = drawing(&texts, Stage::Space(space));
        let camera = drawing.picture.as_ref().unwrap().1;
        let found = |rows: &[Row], place: [f64; 3], off: Spot| {
            let [x, y, _] = camera.project(space.boxed(place));
            let at = [f64::from(x) + off[0], f64::from(y) + off[1]];
            let found = in_space(&drawing, rows, 1.0, at)?;
            Some((found.row, found.text))
        };
        for share in [0.2, 0.5, 0.9] {
            let shaft = found(&rows, [3.0 * share, 0.0, 3.0 * share], [0.0, 5.0]);
            assert_eq!(shaft.unwrap(), (0, "v = (3, 0, 3)  ‖ 4.2426 ‖".into()));
        }
        let front = found(&rows, [0.0, -4.0, -3.0], [2.0, 6.0]).unwrap();
        assert!(front.0 == 1 && front.1.ends_with(", −3)"), "{front:?}");
        let point = found(&rows, [-3.0, -3.0, 2.0], [7.0, -7.0]);
        assert_eq!(point.unwrap(), (2, "P = (−3, −3, 2)".into()));
        assert_eq!(found(&rows, [-3.0, -3.0, 2.0], [0.0, -20.0]), None);

        let below = found(&rows, [4.0, 0.0, -5.0], [0.0, 0.0]).unwrap();
        assert_eq!(below.0, 4, "the surface hides what is behind it");
        let far = space.boxed([1e200, -1e200, 0.0]);
        assert_eq!(raster::inside([0.0; 3], far), None, "nowhere in the box");
        rows[0].hidden = true;
        let hidden = found(&rows, [1.0, 0.0, 1.0], [0.0, 0.0]);
        assert!(hidden.is_none_or(|(row, _)| row != 0));
    }
}
