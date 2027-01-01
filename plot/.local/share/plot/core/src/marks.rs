//! The flat picture of an object: strokes, areas, arrows and dots in plane coordinates.
use crate::{
    field::{self, Relief},
    flow,
    program::{Machine, Program},
    sample::{self, Path},
    sheet::Object,
    view::{Spot, View, ticks},
};
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq)]
pub enum Mark {
    /// Lines, with a width relative to an ordinary curve and an opacity.
    Stroke {
        paths: Vec<Path>,
        width: f64,
        alpha: f64,
        dashed: bool,
    },
    Fill {
        polygons: Vec<Path>,
        alpha: f64,
    },
    Dots(Vec<Spot>),
    Arrow {
        from: Spot,
        to: Spot,
        alpha: f64,
    },
    /// Many small arrows with their own opacities.
    Arrows(Vec<(Spot, Spot, f64)>),
    Arc {
        at: Spot,
        from: f64,
        to: f64,
    },
    Relief(Relief),
    /// The plane's grid lines after a matrix has moved them.
    Grid(Vec<Path>),
}

/// `progress` runs from 0 to 1 while a matrix acts.
pub fn marks(object: &Object, view: &View, progress: f64) -> Vec<Mark> {
    let stroke = |paths| Mark::Stroke {
        paths,
        width: 1.0,
        alpha: 1.0,
        dashed: false,
    };
    let flat = |p: &Vec<f64>| [p[0], p[1]];
    match object {
        Object::Function { f, sideways } => vec![stroke(sample::function(f, *sideways, view))],
        Object::Curve { f, from, to } => vec![stroke(sample::curve(f, *from, *to, view))],
        // Curves in space are seen from above.
        Object::Implicit(f) | Object::Seam { gap: f, .. } => {
            vec![stroke(field::implicit(f, view))]
        }
        Object::Region { f, strict } => {
            let region = field::region(f, view);
            vec![
                Mark::Fill {
                    polygons: region.polygons,
                    alpha: 0.2,
                },
                Mark::Stroke {
                    paths: region.edge,
                    width: 0.8,
                    alpha: 1.0,
                    dashed: *strict,
                },
            ]
        }
        Object::Surface(f) => vec![Mark::Relief(field::relief(f, view))],
        Object::Field(f) => vec![Mark::Arrows(arrows(f, view))],
        Object::Slopes(f) => vec![Mark::Stroke {
            paths: slopes(f, view),
            width: 0.6,
            alpha: 0.75,
            dashed: false,
        }],
        Object::Flow(f) if f.outputs() == 2 => flow::portrait(f, view, &mut flow::Seeds::default()),
        Object::Orbit { f, start } if f.outputs() == 2 => flow::orbit(f, flat(start), view),
        Object::Point(p) => vec![Mark::Dots(vec![flat(p)])],
        Object::Points(all) => vec![Mark::Dots(all.iter().map(flat).collect())],
        Object::Vector { from, to } => vec![Mark::Arrow {
            from: flat(from),
            to: flat(to),
            alpha: 1.0,
        }],
        Object::Segment(a, b) => vec![stroke(vec![vec![flat(a), flat(b)]])],
        Object::Polygon(corners) => {
            let mut path: Path = corners.iter().map(flat).collect();
            let fill = Mark::Fill {
                polygons: vec![path.clone()],
                alpha: 0.18,
            };
            path.push(path[0]);
            vec![
                fill,
                Mark::Stroke {
                    paths: vec![path],
                    width: 0.8,
                    alpha: 1.0,
                    dashed: false,
                },
            ]
        }
        Object::Path(path) => {
            let path: Path = path.iter().map(|p| view.to_screen(flat(p))).collect();
            vec![stroke(flow::visible(&path, view))]
        }
        Object::Angle { at, from, to } => vec![Mark::Arc {
            at: flat(at),
            from: *from,
            to: *to,
        }],
        Object::Area {
            above,
            below,
            from,
            to,
        } => area(above, below, *from, *to, view),
        Object::Bars(bars) => {
            let gap = 1.0 / view.unit[0];
            let bar = |(a, b, h): &(f64, f64, f64)| {
                let gap = gap.min(0.2 * (b - a));
                vec![[a + gap, 0.0], [b - gap, 0.0], [b - gap, *h], [a + gap, *h]]
            };
            vec![Mark::Fill {
                polygons: bars.iter().map(bar).collect(),
                alpha: 0.75,
            }]
        }
        Object::Matrix(m) if m.rows == 2 => matrix(m, view, progress),
        // Things in space have no flat picture.
        Object::Patch { .. }
        | Object::Solid(_)
        | Object::Line(..)
        | Object::Matrix(_)
        | Object::Flow(_)
        | Object::Orbit { .. } => vec![],
    }
}

/// Positions on a round grid, which stay in place while the view moves.
fn lattice(view: &View, spacing: f64) -> Vec<Spot> {
    let steps = [0, 1].map(|axis| {
        let (step, _) = view.step(axis, spacing);
        // Between the grid lines when those are far apart.
        let half = step / 2.0;
        if half * view.unit[axis] >= spacing {
            half
        } else {
            step
        }
    });
    let wide = |axis: usize| {
        let (low, high) = view.range(axis);
        (low - steps[axis], high + steps[axis])
    };
    let columns: Vec<f64> = ticks(wide(0), steps[0]).collect();
    ticks(wide(1), steps[1])
        .flat_map(|y| columns.iter().map(move |x| [*x, y]))
        .collect()
}

fn arrows(f: &Arc<Program>, view: &View) -> Vec<(Spot, Spot, f64)> {
    const SPACING: f64 = 34.0;
    let at = lattice(view, SPACING);
    let (x, y): (Vec<f64>, Vec<f64>) = at.iter().map(|p| (p[0], p[1])).unzip();
    let (mut u, mut v) = (vec![0.0; at.len()], vec![0.0; at.len()]);
    Machine::new(f.clone()).run(&[&x, &y], &mut [&mut u, &mut v]);
    let size = |i: usize| (u[i] * view.unit[0]).hypot(v[i] * view.unit[1]);
    // The longest arrows stand for most of the largest vectors, so that a pole does not shrink the rest.
    let mut sizes: Vec<f64> = (0..at.len()).map(size).filter(|s| s.is_finite()).collect();
    if sizes.is_empty() {
        return vec![];
    }
    let share = ((sizes.len() - 1) as f64 * 0.95) as usize;
    let largest = *sizes.select_nth_unstable_by(share, f64::total_cmp).1;
    (0..at.len())
        .filter_map(|i| {
            let length = size(i);
            if !(length > 1e-9 * largest && length.is_finite()) {
                return None;
            }
            let strength = (length / largest).min(1.0).sqrt();
            let reach = 0.5 * SPACING * (0.35 + 0.65 * strength) / length;
            let (dx, dy) = (u[i] * reach, v[i] * reach);
            let [x, y] = at[i];
            Some(([x - dx, y - dy], [x + dx, y + dy], 0.35 + 0.6 * strength))
        })
        .collect()
}

fn slopes(f: &Arc<Program>, view: &View) -> Vec<Path> {
    const SPACING: f64 = 24.0;
    let at = lattice(view, SPACING);
    let (x, y): (Vec<f64>, Vec<f64>) = at.iter().map(|p| (p[0], p[1])).unzip();
    let mut slope = vec![0.0; at.len()];
    Machine::new(f.clone()).run(&[&x, &y], &mut [&mut slope]);
    at.iter()
        .zip(slope)
        .filter(|(_, slope)| !slope.is_nan())
        .map(|([x, y], slope)| {
            let across = view.unit[0];
            let up = slope.clamp(-1e9, 1e9) * view.unit[1];
            let reach = 0.36 * SPACING / across.hypot(up);
            let (dx, dy) = (reach, slope.clamp(-1e9, 1e9) * reach);
            vec![[x - dx, y - dy], [x + dx, y + dy]]
        })
        .collect()
}

fn area(above: &Arc<Program>, below: &Arc<Program>, from: f64, to: f64, view: &View) -> Vec<Mark> {
    let (left, right) = view.range(0);
    let (start, end) = (
        from.max(left - 1.0 / view.unit[0]),
        to.min(right + 1.0 / view.unit[0]),
    );
    if start >= end {
        return vec![];
    }
    let count = (((end - start) * view.unit[0]).ceil() as usize).clamp(2, 8_000);
    let at: Vec<f64> = (0..=count)
        .map(|i| start + (end - start) * i as f64 / count as f64)
        .collect();
    let (low, high) = view.range(1);
    let far = high - low;
    let heights = |f: &Arc<Program>| {
        let mut out = vec![0.0; at.len()];
        Machine::new(f.clone()).run(&[&at], &mut [&mut out]);
        // Far outside the window the exact height makes no difference.
        out.iter()
            .map(|v| v.clamp(low - far, high + far))
            .collect::<Vec<_>>()
    };
    let (above, below) = (heights(above), heights(below));
    let mut polygons = vec![];
    let mut run = vec![];
    for i in 0..=at.len() {
        if i < at.len() && above[i].is_finite() && below[i].is_finite() {
            run.push(i);
            continue;
        }
        if run.len() > 1 {
            let top = run.iter().map(|i| [at[*i], above[*i]]);
            let bottom = run.iter().rev().map(|i| [at[*i], below[*i]]);
            polygons.push(top.chain(bottom).collect());
        }
        run.clear();
    }
    let mut sides = vec![];
    for (x, i) in [(from, 0), (to, at.len() - 1)] {
        if (left..=right).contains(&x) && above[i].is_finite() && below[i].is_finite() {
            sides.push(vec![[x, below[i]], [x, above[i]]]);
        }
    }
    vec![
        Mark::Fill {
            polygons,
            alpha: 0.24,
        },
        Mark::Stroke {
            paths: sides,
            width: 0.6,
            alpha: 0.8,
            dashed: false,
        },
    ]
}

/// The plane after a matrix has moved it: grid lines, unit square and basis vectors.
fn matrix(m: &crate::linalg::Real, view: &View, progress: f64) -> Vec<Mark> {
    let entry = |r: usize, c: usize| {
        let start = f64::from(u8::from(r == c));
        start + (m.at(r, c) - start) * progress
    };
    let (a, b, c, d) = (entry(0, 0), entry(0, 1), entry(1, 0), entry(1, 1));
    let place = |x: f64, y: f64| [a * x + b * y, c * x + d * y];
    let whole = a * d - b * c;
    let mut lines = vec![];
    let corners = [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(i, j)| {
        let pick = |axis: usize, end: i32| {
            if end == 0 {
                view.range(axis).0
            } else {
                view.range(axis).1
            }
        };
        [pick(0, i), pick(1, j)]
    });
    let small = (a.abs() + c.abs()).min(b.abs() + d.abs()) * view.unit[0].min(view.unit[1]);
    if whole.abs() > 1e-9 && small > 0.5 {
        // Which whole coordinates can be seen, looking back through the matrix.
        let back = corners.map(|[x, y]| [(d * x - b * y) / whole, (a * y - c * x) / whole]);
        let span = |k: usize| {
            let low = back.iter().map(|p| p[k]).fold(f64::INFINITY, f64::min);
            let high = back.iter().map(|p| p[k]).fold(f64::NEG_INFINITY, f64::max);
            (low, high)
        };
        let (across, along) = (span(0), span(1));
        let apart = |x: f64, y: f64| (x * view.unit[0]).hypot(y * view.unit[1]);
        let step = |size: f64| crate::view::step(22.0 / size.max(1e-9)).0.max(1.0);
        // The distance between neighboring lines, not the length of the steps between them.
        let gaps = [
            whole.abs() / b.hypot(d).max(1e-12),
            whole.abs() / a.hypot(c).max(1e-12),
        ];
        for x in ticks(across, step(gaps[0] * apart(1.0, 0.0).max(apart(0.0, 1.0)))).take(400) {
            lines.push(vec![place(x, along.0), place(x, along.1)]);
        }
        for y in ticks(along, step(gaps[1] * apart(1.0, 0.0).max(apart(0.0, 1.0)))).take(400) {
            lines.push(vec![place(across.0, y), place(across.1, y)]);
        }
    } else if small > 0.5 {
        // Everything lands on one line.
        let (x, y) = if a.hypot(c) > b.hypot(d) {
            (a, c)
        } else {
            (b, d)
        };
        let far = (view.size[0] / view.unit[0] + view.size[1] / view.unit[1]) / x.hypot(y);
        let middle = (view.center[0] * x + view.center[1] * y) / (x * x + y * y);
        lines.push(
            [middle - far, middle + far]
                .map(|t| [x * t, y * t])
                .to_vec(),
        );
    }
    let square = vec![
        [0.0, 0.0],
        place(1.0, 0.0),
        place(1.0, 1.0),
        place(0.0, 1.0),
    ];
    vec![
        Mark::Grid(lines),
        Mark::Fill {
            polygons: vec![square],
            alpha: 0.2,
        },
        Mark::Arrow {
            from: [0.0, 0.0],
            to: place(1.0, 0.0),
            alpha: 1.0,
        },
        Mark::Arrow {
            from: [0.0, 0.0],
            to: place(0.0, 1.0),
            alpha: 0.7,
        },
    ]
}

/// The part of the plane that shows these objects well, if their size is known.
pub fn extent<'a>(objects: impl Iterator<Item = &'a Object>) -> Option<(Spot, Spot)> {
    let mut found: Option<(Spot, Spot)> = None;
    let mut add = |p: Spot| {
        if p.iter().all(|v| v.is_finite() && v.abs() < 1e12) {
            let (low, high) = found.get_or_insert((p, p));
            for k in 0..2 {
                low[k] = low[k].min(p[k]);
                high[k] = high[k].max(p[k]);
            }
        }
    };
    for object in objects.filter(|o| !o.is_spatial()) {
        match object {
            Object::Point(p) => add([p[0], p[1]]),
            Object::Points(all) | Object::Polygon(all) => {
                all.iter().for_each(|p| add([p[0], p[1]]))
            }
            Object::Vector { from: a, to: b } | Object::Segment(a, b) => {
                add([a[0], a[1]]);
                add([b[0], b[1]]);
            }
            Object::Matrix(m) if m.rows == 2 => {
                add([0.0, 0.0]);
                add([m.at(0, 0), m.at(1, 0)]);
                add([m.at(0, 1), m.at(1, 1)]);
                add([m.at(0, 0) + m.at(0, 1), m.at(1, 0) + m.at(1, 1)]);
            }
            Object::Curve { f, from, to } => {
                let at: Vec<f64> = (0..=200)
                    .map(|i| from + (to - from) * f64::from(i) / 200.0)
                    .collect();
                sample_path(f, &at).into_iter().for_each(&mut add);
            }
            Object::Orbit { f, start } => {
                let corners = flow::reach(f, start).into_iter().flatten();
                corners.for_each(|p| add([p[0], p[1]]));
            }
            Object::Bars(bars) => bars.iter().for_each(|(a, b, h)| {
                add([*a, 0.0]);
                add([*b, *h]);
            }),
            Object::Area {
                above,
                below,
                from,
                to,
            } => {
                let at: Vec<f64> = (0..=60)
                    .map(|i| from + (to - from) * f64::from(i) / 60.0)
                    .collect();
                for f in [above, below] {
                    let mut out = vec![0.0; at.len()];
                    Machine::new(f.clone()).run(&[&at], &mut [&mut out]);
                    at.iter().zip(out).for_each(|(x, y)| add([*x, y]));
                }
            }
            _ => {}
        }
    }
    found
}

fn sample_path(f: &Arc<Program>, at: &[f64]) -> Vec<Spot> {
    let (mut x, mut y) = (vec![0.0; at.len()], vec![0.0; at.len()]);
    Machine::new(f.clone()).run(&[at], &mut [&mut x, &mut y]);
    x.into_iter().zip(y).map(|(x, y)| [x, y]).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sheet::evaluate;

    fn drawn(text: &str, view: &View, progress: f64) -> Vec<Mark> {
        let line = evaluate(
            &[text.into()],
            [view.range(0), view.range(1), (-5.0, 5.0)],
            false,
        )
        .remove(0);
        assert_eq!(line.problem, None, "{text}");
        line.objects
            .iter()
            .flat_map(|o| marks(o, view, progress))
            .collect()
    }
    fn view() -> View {
        View::new((-10.0, 10.0), (-6.0, 6.0), [1000.0, 600.0])
    }

    #[test]
    fn a_matrix_moves_the_grid_from_its_start() {
        let arrows = |progress| {
            drawn("[2, 1; 0, 3]", &view(), progress)
                .into_iter()
                .filter_map(|m| {
                    if let Mark::Arrow { to, .. } = m {
                        Some(to)
                    } else {
                        None
                    }
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(arrows(0.0), [[1.0, 0.0], [0.0, 1.0]]);
        assert_eq!(arrows(1.0), [[2.0, 0.0], [1.0, 3.0]]);
        // A matrix without an inverse still shows the line that everything lands on.
        let Mark::Grid(paths) = &drawn("[1, 2; 2, 4]", &view(), 1.0)[0] else {
            panic!()
        };
        assert_eq!(paths.len(), 1);
    }

    #[test]
    fn field_arrows_stay_in_place_while_the_view_moves() {
        let middles = |view: &View| {
            let Mark::Arrows(all) = drawn("[-y, x]", view, 1.0).remove(0) else {
                panic!()
            };
            assert!((100..2_000).contains(&all.len()), "{}", all.len());
            all.into_iter()
                .map(|(a, b, _)| [0.5 * (a[0] + b[0]), 0.5 * (a[1] + b[1])])
                .collect::<Vec<_>>()
        };
        let (still, moved) = (middles(&view()), middles(&view().moved([3.0, 0.0])));
        let near = moved.iter().filter(|p| {
            still
                .iter()
                .any(|q| (p[0] - q[0]).abs() + (p[1] - q[1]).abs() < 1e-9)
        });
        assert!(near.count() * 10 > moved.len() * 9);
    }

    #[test]
    fn areas_stop_at_their_bounds() {
        let marks = drawn("integral(x^2, 0, 2)", &view(), 1.0);
        let Mark::Fill { polygons, .. } = &marks[0] else {
            panic!()
        };
        assert!(
            polygons[0]
                .iter()
                .all(|p| (0.0..=2.0).contains(&p[0]) && p[1] <= 4.0 + 1e-9)
        );
        let between = drawn("integral(x - x^2, 0, 1)", &view(), 1.0);
        let Mark::Fill { polygons, .. } = &between[0] else {
            panic!()
        };
        assert!(
            polygons[0]
                .iter()
                .all(|p| p[1] <= p[0] + 1e-9 && p[1] >= p[0] * p[0] - 1e-9)
        );
    }

    #[test]
    fn the_extent_covers_everything_with_a_size() {
        let lines = evaluate(
            &[
                "(1, 2)".into(),
                "v = (-3, 5)".into(),
                "sin(x)".into(),
                "(8cos t, 8sin t)".into(),
            ],
            [(-10.0, 10.0); 3],
            false,
        );
        let (low, high) = extent(lines.iter().flat_map(|l| &l.objects)).unwrap();
        assert!(
            (low[0] + 8.0).abs() < 1e-3
                && (high[0] - 8.0).abs() < 1e-3
                && (high[1] - 8.0).abs() < 1e-2
        );
    }
}
