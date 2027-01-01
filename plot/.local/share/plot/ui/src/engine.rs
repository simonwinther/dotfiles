//! Finds out what a sheet means and how it looks. Nothing in here needs a window.
use crate::{
    fit::{self, Fit},
    space,
    theme::{Palette, SERIES},
};
use plot_core::{
    flow::{self, Rest, Seeds},
    marks::{self, Mark},
    mesh::{Body, Camera, Space, body},
    numeric::{self, Turn},
    program::{Machine, Stop, stopped},
    raster::{self, Item, Look, Picture, Scene},
    sheet::{self, Line, Object},
    view::{Spot, View},
};
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, sync::Arc};

/// Colors depend on the theme, so they only have numbers.
pub const SERIES_NAMES: [&str; SERIES] = ["1", "2", "3", "4", "5", "6", "7", "8"];

/// One line of the list.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Row {
    pub text: String,
    /// The place in the palette, once the line draws something.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<usize>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
    /// The ends of the slider, if they are not the usual ones.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub range: Option<(f64, f64)>,
}
impl Row {
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            ..Self::default()
        }
    }
}

/// What is visible: a part of the plane, or a box in space.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Stage {
    Plane(View),
    Space(Space),
}
impl Stage {
    pub fn ranges(&self) -> [(f64, f64); 3] {
        match self {
            Stage::Plane(view) => [view.range(0), view.range(1), (-5.0, 5.0)],
            Stage::Space(space) => [space.range(0), space.range(1), space.range(2)],
        }
    }
    /// The same place seen from anywhere, because turning changes no surface.
    fn place(&self) -> Self {
        match self {
            Stage::Space(space) => Stage::Space(Space {
                turn: 0.0,
                tilt: 0.0,
                ..*space
            }),
            plane => *plane,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Job {
    pub rows: Vec<Row>,
    pub stage: Stage,
    /// The size of the graph in pixels, and device pixels per pixel.
    pub size: Spot,
    pub density: f64,
    /// Where the middle of the box appears.
    pub middle: Spot,
    /// Something is still moving, so a rough picture is enough.
    pub rough: bool,
    /// The line whose matrix is being applied, and how far.
    pub play: Option<(usize, f64)>,
    /// The lines that stand out in space. In the plane, that takes no other drawing.
    pub strong: Vec<usize>,
    pub palette: Palette,
    pub fit: Option<Fit>,
}

/// A position that people look for on a curve.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Special {
    pub at: Spot,
    pub what: What,
    pub row: usize,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum What {
    Zero,
    Highest,
    Lowest,
    Crossing,
    Rest(Rest),
}
impl What {
    pub fn label(self) -> &'static str {
        match self {
            What::Zero => "Zero",
            What::Highest => "Maximum",
            What::Lowest => "Minimum",
            What::Crossing => "Intersection",
            What::Rest(rest) => rest.label(),
        }
    }
}

pub struct Drawing {
    pub rows: Vec<Row>,
    pub stage: Stage,
    pub lines: Arc<Vec<Line>>,
    pub colors: Vec<Option<usize>>,
    /// The flat picture of every line's objects.
    pub marks: Vec<Vec<Arc<Vec<Mark>>>>,
    /// The same in space.
    pub bodies: Vec<Vec<Arc<Body>>>,
    pub special: Vec<Special>,
    pub picture: Option<(Picture, Camera)>,
    /// What was asked for, and the place that answers it, if it is another one.
    pub fit: Option<Fit>,
    pub goal: Option<Stage>,
}

#[derive(Clone)]
enum Shape {
    Flat(Arc<Vec<Mark>>),
    Deep(Arc<Body>),
}
struct Cached {
    object: Object,
    stage: Stage,
    progress: f64,
    shape: Shape,
}

/// Remembers what has not changed since the last picture.
#[derive(Default)]
pub struct Engine {
    texts: Vec<String>,
    ranges: [(f64, f64); 3],
    lines: Arc<Vec<Line>>,
    shapes: Vec<Cached>,
    /// Where the lines of each row's flow are, so that they stay there while something moves.
    seeds: HashMap<usize, (Object, Seeds)>,
    /// Whether something moved in the last drawing.
    moved: bool,
}

impl Engine {
    /// The meaning of every line. Hidden lines still define their names.
    pub fn lines(&mut self, rows: &[Row], ranges: [(f64, f64); 3]) -> Arc<Vec<Line>> {
        let same = self.texts.len() == rows.len()
            && self.texts.iter().zip(rows).all(|(a, b)| *a == b.text);
        let moved = self.ranges != ranges && self.lines.iter().any(|l| l.follows_view);
        if !same || moved {
            self.texts = rows.iter().map(|r| r.text.clone()).collect();
            self.ranges = ranges;
            self.lines = Arc::new(sheet::evaluate(&self.texts, ranges, true));
        }
        self.lines.clone()
    }

    pub fn draw(&mut self, job: &Job) -> Drawing {
        let mut lines = self.lines(&job.rows, job.stage.ranges());
        let mut stage = job.stage;
        let goal = job
            .fit
            .and_then(|fit| fit::find(fit, &lines, &job.rows, &stage, job.middle));
        if let (Some(Fit::First(_)), Some(first)) = (job.fit, goal) {
            stage = first;
            lines = self.lines(&job.rows, stage.ranges());
        }
        let mut colors: Vec<_> = job.rows.iter().map(|r| r.color).collect();
        colors.resize(lines.len(), None);
        assign(&mut colors, &lines);
        let place = stage.place();
        let mut wanted = vec![];
        for (row, line) in lines.iter().enumerate() {
            if job.rows[row].hidden {
                continue;
            }
            let progress = job
                .play
                .filter(|(at, _)| *at == row)
                .map_or(1.0, |(_, progress)| progress);
            wanted.extend(line.objects.iter().map(|object| (row, object, progress)));
        }
        let mut old = std::mem::take(&mut self.shapes);
        let mut shapes: Vec<Option<Shape>> = wanted
            .iter()
            .map(|(_, object, progress)| {
                let same = |c: &Cached| {
                    c.stage == place && c.progress == *progress && c.object == **object
                };
                old.iter()
                    .position(same)
                    .map(|at| old.swap_remove(at).shape)
            })
            .collect();
        let make = |object: &Object, progress: f64, seeds: &mut Seeds| match &stage {
            Stage::Plane(view) => Shape::Flat(Arc::new(match object {
                Object::Flow(f) if !object.is_spatial() => flow::portrait(f, view, seeds),
                _ => marks::marks(object, view, progress),
            })),
            Stage::Space(space) => Shape::Deep(Arc::new(body(object, space, progress))),
        };
        let moves = job.rough || std::mem::replace(&mut self.moved, job.rough);
        let seeds = |row: &usize, object: &Object| {
            let known = self.seeds.get(row);
            let known = known.filter(|(flow, _)| moves || flow == object);
            known.map(|(_, seeds)| seeds.clone()).unwrap_or_default()
        };
        let mut missing: Vec<_> = shapes
            .iter_mut()
            .zip(&wanted)
            .filter(|(shape, _)| shape.is_none())
            .map(|(shape, (row, object, progress))| {
                (shape, *row, *object, *progress, seeds(row, object))
            })
            .collect();
        if let [(shape, _, object, progress, seeds)] = &mut missing[..] {
            **shape = Some(make(object, *progress, seeds));
        } else if !missing.is_empty() {
            // Half of the processor is enough, and leaves the rest of the desktop responsive.
            let threads = std::thread::available_parallelism().map_or(2, |n| n.get().div_ceil(2));
            let share = missing.len().div_ceil(threads);
            let stop = Stop::current();
            std::thread::scope(|scope| {
                for part in missing.chunks_mut(share) {
                    scope.spawn(|| {
                        stop.listen();
                        for (shape, _, object, progress, seeds) in part {
                            **shape = Some(make(object, *progress, seeds));
                        }
                    });
                }
            });
        }
        if !stopped() {
            let flows = missing
                .into_iter()
                .filter_map(|(_, row, object, _, seeds)| {
                    matches!(object, Object::Flow(_)).then(|| (row, (object.clone(), seeds)))
                });
            self.seeds.extend(flows);
        }
        let mut drawn: Vec<Vec<Arc<Vec<Mark>>>> = vec![vec![]; lines.len()];
        let mut bodies: Vec<Vec<Arc<Body>>> = vec![vec![]; lines.len()];
        for ((row, object, progress), shape) in wanted.into_iter().zip(shapes) {
            let Some(shape) = shape else { continue };
            match &shape {
                Shape::Flat(marks) => drawn[row].push(marks.clone()),
                Shape::Deep(body) => bodies[row].push(body.clone()),
            }
            if !stopped() {
                self.shapes.push(Cached {
                    object: object.clone(),
                    stage: place,
                    progress,
                    shape,
                });
            }
        }
        let (mut special, mut picture) = (vec![], None);
        match &stage {
            Stage::Plane(view) if !job.rough => special = specials(&lines, &job.rows, view),
            Stage::Plane(_) => {}
            Stage::Space(space) => picture = Some(render(job, space, &bodies, &colors)),
        }
        Drawing {
            rows: job.rows.clone(),
            stage,
            lines,
            colors,
            marks: drawn,
            bodies,
            special,
            picture,
            fit: job.fit,
            goal,
        }
    }
}

/// Give lines that draw something the first color that no other line has.
pub fn assign(colors: &mut [Option<usize>], lines: &[Line]) {
    for row in 0..colors.len() {
        if colors[row].is_none() && !lines[row].objects.is_empty() {
            let used = |c: &usize| {
                colors
                    .iter()
                    .flatten()
                    .filter(|other| *other % SERIES == *c)
                    .count()
            };
            colors[row] = (0..SERIES).min_by_key(used);
        }
    }
}

fn render(
    job: &Job,
    space: &Space,
    bodies: &[Vec<Arc<Body>>],
    colors: &[Option<usize>],
) -> (Picture, Camera) {
    let tone = |c: [f64; 3]| c.map(|v| v as f32);
    let bodies = bodies.iter().enumerate();
    let items: Vec<Item> = bodies
        .flat_map(|(row, bodies)| bodies.iter().map(move |body| (row, body)))
        .map(|(row, body)| Item {
            body,
            color: tone(job.palette.series(colors[row].unwrap_or(0))),
            number: row.min(254) as u8,
            strong: job.strong.contains(&row),
        })
        .collect();
    let [width, height] = job.size.map(|v| (v * job.density).round().max(1.0));
    let mut camera = space.camera(width, height);
    camera.middle = job.middle.map(|v| (v * job.density) as f32);
    // Keep the box inside the part that no panel covers.
    let free = [0, 1].map(|k| 2.0 * (job.size[k] - job.middle[k]));
    camera.scale *= (free[0].min(free[1]) / job.size[0].min(job.size[1])).min(1.0) as f32;
    let picture = raster::draw(&Scene {
        items: &items,
        frame: &space::frame(space),
        camera,
        width: width as usize,
        height: height as usize,
        density: job.density as f32,
        samples: if job.rough { 1 } else { 2 },
        look: Look {
            background: tone(job.palette.background),
            ink: tone(job.palette.ink),
        },
    });
    (picture, camera)
}

/// Zeros, turning points and intersections of the visible functions, and where flows rest.
fn specials(lines: &[Line], rows: &[Row], view: &View) -> Vec<Special> {
    const MOST: usize = 6;
    let mut found = vec![];
    let mut functions = vec![];
    for (row, line) in lines
        .iter()
        .enumerate()
        .filter(|(row, _)| !rows[*row].hidden)
    {
        for object in &line.objects {
            match object {
                Object::Function { f, sideways } => functions.push((row, f, *sideways)),
                Object::Flow(f) if !object.is_spatial() => {
                    found.extend(flow::rests(f, view).into_iter().map(|(at, rest)| Special {
                        at,
                        what: What::Rest(rest),
                        row,
                    }));
                }
                _ => {}
            }
        }
    }
    functions.truncate(MOST);
    for (row, f, sideways) in &functions {
        let (from, to) = view.range(usize::from(*sideways));
        let place = |x: f64, y: f64| if *sideways { [y, x] } else { [x, y] };
        // A function that is zero everywhere has no special zeros.
        let zeros = numeric::roots(f, from, to);
        if zeros.len() < 200 {
            found.extend(zeros.iter().map(|x| Special {
                at: place(*x, 0.0),
                what: What::Zero,
                row: *row,
            }));
        }
        let turns = numeric::turns(f, from, to);
        if turns.len() < 200 {
            found.extend(turns.iter().map(|(x, y, turn)| Special {
                at: place(*x, *y),
                what: if *turn == Turn::Highest {
                    What::Highest
                } else {
                    What::Lowest
                },
                row: *row,
            }));
        }
    }
    for (i, (row, f, sideways)) in functions.iter().enumerate() {
        for (_, g, _) in functions[i + 1..]
            .iter()
            .filter(|(_, _, other)| other == sideways)
        {
            let (from, to) = view.range(usize::from(*sideways));
            let crossings = numeric::meetings(f, g, from, to);
            let mut machine = Machine::new((*f).clone());
            if crossings.len() < 200 {
                found.extend(crossings.iter().map(|x| {
                    let y = machine.at(&[*x]);
                    Special {
                        at: if *sideways { [y, *x] } else { [*x, y] },
                        what: What::Crossing,
                        row: *row,
                    }
                }));
            }
        }
    }
    found.retain(|s| {
        s.at.iter().enumerate().all(|(axis, v)| {
            let (low, high) = view.range(axis);
            (low..=high).contains(v)
        })
    });
    found
}
