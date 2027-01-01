//! Surfaces, lines and points in space, inside a box whose sides reach from −1 to 1.
use crate::{
    flow,
    program::{Machine, Program, stopped},
    sample::space_curve,
    sheet::Object,
    view,
};
use std::{
    f64::consts::{FRAC_PI_2, PI, TAU},
    sync::Arc,
};

pub type Place = [f64; 3];

/// The visible part of space and the direction from which it is seen.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Space {
    pub center: Place,
    /// Half of the box along each axis.
    pub half: Place,
    /// How far the camera has turned around the vertical axis, and how high it stands.
    pub turn: f64,
    pub tilt: f64,
}

/// Distance of the camera, in halves of the box. Nearer makes the perspective stronger.
const AWAY: f64 = 6.5;

impl Default for Space {
    fn default() -> Self {
        Self {
            center: [0.0; 3],
            half: [5.0; 3],
            turn: -0.62,
            tilt: 0.42,
        }
    }
}

/// Turns positions of the box into pixels.
#[derive(Clone, Copy, Debug)]
pub struct Camera {
    pub right: [f32; 3],
    pub up: [f32; 3],
    pub back: [f32; 3],
    pub middle: [f32; 2],
    pub scale: f32,
}

impl Space {
    pub fn boxed(&self, p: Place) -> [f32; 3] {
        [0, 1, 2].map(|k| ((p[k] - self.center[k]) / self.half[k]) as f32)
    }
    pub fn unboxed(&self, p: [f32; 3]) -> Place {
        [0, 1, 2].map(|k| self.center[k] + f64::from(p[k]) * self.half[k])
    }
    pub fn range(&self, axis: usize) -> (f64, f64) {
        (
            self.center[axis] - self.half[axis],
            self.center[axis] + self.half[axis],
        )
    }
    pub fn turned(&self, turn: f64, tilt: f64) -> Self {
        Self {
            turn: (self.turn + turn).rem_euclid(TAU),
            tilt: (self.tilt + tilt).clamp(-FRAC_PI_2, FRAC_PI_2),
            ..*self
        }
    }
    pub fn zoomed(&self, factor: f64) -> Self {
        Self {
            half: self.half.map(|h| (h / factor).clamp(1e-6, 1e9)),
            ..*self
        }
    }
    /// Between two spaces, turning the short way around.
    pub fn between(&self, to: &Space, amount: f64) -> Self {
        let mix = |a: f64, b: f64| a + (b - a) * amount;
        let around = (to.turn - self.turn + PI).rem_euclid(TAU) - PI;
        Self {
            center: [0, 1, 2].map(|k| mix(self.center[k], to.center[k])),
            half: [0, 1, 2].map(|k| mix(self.half[k].ln(), to.half[k].ln()).exp()),
            turn: self.turn + around * amount,
            tilt: mix(self.tilt, to.tilt),
        }
    }

    pub fn camera(&self, width: f64, height: f64) -> Camera {
        let ((ts, tc), (hs, hc)) = (self.turn.sin_cos(), self.tilt.sin_cos());
        Camera {
            right: [tc, ts, 0.0].map(|v| v as f32),
            up: [-ts * hs, tc * hs, hc].map(|v| v as f32),
            back: [ts * hc, -tc * hc, hs].map(|v| v as f32),
            middle: [0.5 * width as f32, 0.5 * height as f32],
            // From the usual side, the whole box fits.
            scale: (1.9 * height.min(width)) as f32,
        }
    }

    /// The space around these positions, with some room to breathe.
    pub fn around(&self, positions: impl Iterator<Item = Place>) -> Self {
        let (mut low, mut high) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
        for p in positions.filter(|p| p.iter().all(|v| v.is_finite())) {
            for k in 0..3 {
                low[k] = low[k].min(p[k]);
                high[k] = high[k].max(p[k]);
            }
        }
        if low[0] > high[0] {
            return Self {
                center: [0.0; 3],
                half: [5.0; 3],
                ..*self
            };
        }
        let widest = (0..3)
            .map(|k| high[k] - low[k])
            .fold(0.0, f64::max)
            .max(1e-6);
        let mut space = *self;
        for k in 0..3 {
            let wide = high[k] - low[k];
            space.center[k] = 0.5 * (low[k] + high[k]);
            // Flat things keep the scale of the other axes.
            space.half[k] = 0.55 * if wide < 0.05 * widest { widest } else { wide };
        }
        space
    }
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
pub fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn minus(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
pub fn unit(v: [f32; 3]) -> [f32; 3] {
    let size = dot(v, v).sqrt();
    if size > 0.0 && size.is_finite() {
        v.map(|x| x / size)
    } else {
        [0.0, 0.0, 1.0]
    }
}

impl Camera {
    /// Pixels to the right, pixels down, and nearness that grows towards the camera.
    pub fn project(&self, p: [f32; 3]) -> [f32; 3] {
        let depth = AWAY as f32 - dot(p, self.back);
        let near = 1.0 / depth.max(0.05);
        [
            self.middle[0] + dot(p, self.right) * near * self.scale,
            self.middle[1] - dot(p, self.up) * near * self.scale,
            near,
        ]
    }
    /// The position of the box that appears at a pixel with this nearness.
    pub fn unproject(&self, at: [f32; 2], near: f32) -> [f32; 3] {
        let (x, y) = (
            (at[0] - self.middle[0]) / (near * self.scale),
            (self.middle[1] - at[1]) / (near * self.scale),
        );
        let depth = AWAY as f32 - 1.0 / near;
        [0, 1, 2].map(|k| self.right[k] * x + self.up[k] * y + self.back[k] * depth)
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Vertex {
    pub at: [f32; 3],
    pub normal: [f32; 3],
    /// Lines run where one of these is a whole number.
    pub lines: [f32; 2],
}

#[derive(Clone, Debug, Default)]
pub struct Mesh {
    pub vertices: Vec<Vertex>,
    pub triangles: Vec<[u32; 3]>,
}

#[derive(Clone, Debug)]
pub struct Line {
    pub path: Vec<[f32; 3]>,
    /// In pixels.
    pub width: f32,
    pub alpha: f32,
    /// How much of it shows through surfaces in front of it.
    pub through: f32,
}

/// Its head has the same size on the screen at any zoom.
#[derive(Clone, Copy, Debug)]
pub struct Arrow {
    pub from: [f32; 3],
    pub to: [f32; 3],
    pub width: f32,
    pub alpha: f32,
}

/// Everything that one object adds to the space.
#[derive(Clone, Debug, Default)]
pub struct Body {
    pub mesh: Mesh,
    pub lines: Vec<Line>,
    pub dots: Vec<[f32; 3]>,
    pub arrows: Vec<Arrow>,
    pub alpha: f32,
}

impl Mesh {
    fn quad(&mut self, corners: [u32; 4]) {
        let [a, b, c, d] = corners;
        // The shorter diagonal follows curved surfaces more closely.
        let gap = |a: u32, b: u32| {
            let d = minus(self.vertices[a as usize].at, self.vertices[b as usize].at);
            dot(d, d)
        };
        if gap(a, c) <= gap(b, d) {
            self.triangles.extend([[a, b, c], [a, c, d]]);
        } else {
            self.triangles.extend([[a, b, d], [b, c, d]]);
        }
    }
}

const GRID: usize = 128;

/// Which parameter values the lines of a surface follow: about ten even steps.
fn spacing(from: f64, to: f64) -> f64 {
    view::step((to - from).abs() / 11.0).0
}

/// Finds the places that belong to pairs of parameters.
type Evaluate<'a> = &'a mut dyn FnMut(&[f64], &[f64]) -> Vec<Place>;

/// A sheet of quads over two parameters. Its border follows where the surface is defined.
fn sheet(u: (f64, f64), v: (f64, f64), space: &Space, evaluate: Evaluate, steps: [f64; 2]) -> Mesh {
    let n = GRID;
    let at = |range: (f64, f64), i: f64| range.0 + (range.1 - range.0) * i / n as f64;
    let (mut us, mut vs) = (vec![], vec![]);
    // One more row on every side gives normals that match at the border.
    let wide = n + 3;
    for j in 0..wide {
        for i in 0..wide {
            us.push(at(u, i as f64 - 1.0));
            vs.push(at(v, j as f64 - 1.0));
        }
    }
    let mut places: Vec<[f32; 3]> = evaluate(&us, &vs)
        .into_iter()
        .map(|p| space.boxed(p))
        .collect();
    // Exact zeros of 0/0 on the lattice would tear holes, so look right beside them.
    let holes: Vec<usize> = (0..places.len()).filter(|i| !fine(places[*i])).collect();
    if !holes.is_empty() {
        let nudge = |range: (f64, f64)| (range.1 - range.0) * 1e-7;
        let (du, dv) = (nudge(u), nudge(v));
        let beside = evaluate(
            &holes.iter().map(|i| us[*i] + du).collect::<Vec<_>>(),
            &holes.iter().map(|i| vs[*i] + dv).collect::<Vec<_>>(),
        );
        for (i, p) in holes.into_iter().zip(beside) {
            places[i] = space.boxed(p);
        }
    }
    let index = |i: usize, j: usize| (j + 1) * wide + i + 1;
    let mut mesh = Mesh::default();
    let slope = |a: usize, m: usize, b: usize| match (fine(places[a]), fine(places[b])) {
        (true, true) => minus(places[b], places[a]),
        (true, false) => minus(places[m], places[a]),
        (false, true) => minus(places[b], places[m]),
        _ => [0.0; 3],
    };
    for j in 0..=n {
        for i in 0..=n {
            let m = index(i, j);
            let normal = cross(slope(m - 1, m, m + 1), slope(m - wide, m, m + wide));
            mesh.vertices.push(Vertex {
                at: places[m],
                normal: unit(normal),
                lines: [(us[m] / steps[0]) as f32, (vs[m] / steps[1]) as f32],
            });
        }
    }
    for j in 0..n {
        for i in 0..n {
            let row = n + 1;
            let corners = [
                j * row + i,
                j * row + i + 1,
                (j + 1) * row + i + 1,
                (j + 1) * row + i,
            ];
            let good = corners.map(|c| fine(mesh.vertices[c].at));
            if good == [true; 4] {
                // Beyond the box on the same side, or torn apart by a pole.
                let heights = corners.map(|c| mesh.vertices[c].at[2]);
                let (low, high) = heights
                    .iter()
                    .fold((f32::MAX, f32::MIN), |(l, h), v| (l.min(*v), h.max(*v)));
                let torn = low < -1.5 && high > 1.5 && {
                    let middle = (at(u, i as f64 + 0.5), at(v, j as f64 + 0.5));
                    let height = space.boxed(evaluate(&[middle.0], &[middle.1])[0])[2];
                    !(height > low + 0.05 * (high - low) && height < high - 0.05 * (high - low))
                };
                if low <= 1.0 && high >= -1.0 && !torn {
                    mesh.quad(corners.map(|c| c as u32));
                }
                continue;
            }
            if good == [false; 4] {
                continue;
            }
            // Follow the edges of this cell to where the surface ends.
            let spots = [(i, j), (i + 1, j), (i + 1, j + 1), (i, j + 1)]
                .map(|(i, j)| (at(u, i as f64), at(v, j as f64)));
            let mut polygon: Vec<u32> = vec![];
            for k in 0..4 {
                let next = (k + 1) % 4;
                if good[k] {
                    polygon.push(corners[k] as u32);
                }
                if good[k] == good[next] {
                    continue;
                }
                let (mut inside, mut outside) = if good[k] {
                    (spots[k], spots[next])
                } else {
                    (spots[next], spots[k])
                };
                let mut last = mesh.vertices[corners[if good[k] { k } else { next }]];
                for _ in 0..14 {
                    let middle = (0.5 * (inside.0 + outside.0), 0.5 * (inside.1 + outside.1));
                    let place = space.boxed(evaluate(&[middle.0], &[middle.1])[0]);
                    if fine(place) {
                        inside = middle;
                        last.at = place;
                        last.lines = [(middle.0 / steps[0]) as f32, (middle.1 / steps[1]) as f32];
                    } else {
                        outside = middle;
                    }
                }
                polygon.push(mesh.vertices.len() as u32);
                mesh.vertices.push(last);
            }
            for k in 2..polygon.len() {
                mesh.triangles
                    .push([polygon[0], polygon[k - 1], polygon[k]]);
            }
        }
    }
    mesh
}

fn fine(p: [f32; 3]) -> bool {
    p.iter().all(|v| v.is_finite() && v.abs() < 1e6)
}

/// Where f(x, y, z) = 0, as one smooth sheet through the cells that it crosses.
fn solid(f: &Arc<Program>, space: &Space) -> Mesh {
    const CELLS: usize = 60;
    let row = CELLS + 1;
    let mut machine = Machine::new(f.clone());
    // Slightly larger than the box, so that no border shows inside it.
    let at = |i: f64| (i / CELLS as f64 * 2.0 - 1.0) * 1.013 + 0.0021;
    let coordinate = |axis: usize, i: f64| space.center[axis] + space.half[axis] * at(i);
    let xs: Vec<f64> = (0..row).map(|i| coordinate(0, i as f64)).collect();
    let mut values = vec![0.0; row * row * row];
    for (at, line) in values.chunks_exact_mut(row).enumerate() {
        if stopped() {
            return Mesh::default();
        }
        let y = vec![coordinate(1, (at % row) as f64); row];
        let z = vec![coordinate(2, (at / row) as f64); row];
        machine.run(&[&xs, &y, &z], &mut [line]);
    }
    let index = |x: usize, y: usize, z: usize| (z * row + y) * row + x;
    let mut numbers = vec![u32::MAX; CELLS * CELLS * CELLS];
    let cell = |x: usize, y: usize, z: usize| (z * CELLS + y) * CELLS + x;
    let mut places: Vec<Place> = vec![];
    for z in 0..CELLS {
        for y in 0..CELLS {
            for x in 0..CELLS {
                let corner = |i: usize| values[index(x + (i & 1), y + (i >> 1 & 1), z + (i >> 2))];
                let first = corner(0) > 0.0;
                if (1..8).all(|i| (corner(i) > 0.0) == first)
                    || (0..8).any(|i| !corner(i).is_finite())
                {
                    continue;
                }
                let (mut sum, mut count) = ([0.0; 3], 0.0);
                for a in 0..8usize {
                    for bit in 0..3 {
                        let b = a | 1 << bit;
                        let (fa, fb) = (corner(a), corner(b));
                        if b == a || (fa > 0.0) == (fb > 0.0) {
                            continue;
                        }
                        let t = fa / (fa - fb);
                        for (k, sum) in sum.iter_mut().enumerate() {
                            *sum += f64::from((a >> k & 1) as u32) + if k == bit { t } else { 0.0 };
                        }
                        count += 1.0;
                    }
                }
                numbers[cell(x, y, z)] = places.len() as u32;
                let inside = [x, y, z];
                places.push([0, 1, 2].map(|k| coordinate(k, inside[k] as f64 + sum[k] / count)));
            }
        }
    }
    // Move every corner onto the surface, along the direction in which f grows.
    let h = [0, 1, 2].map(|k| space.half[k] * 1e-4);
    let mut slopes = vec![[0.0; 3]; places.len()];
    let mut sample = |places: &[Place], shift: [f64; 3]| {
        let columns = [0, 1, 2].map(|k| places.iter().map(|p| p[k] + shift[k]).collect::<Vec<_>>());
        let mut out = vec![0.0; places.len()];
        machine.run(&[&columns[0], &columns[1], &columns[2]], &mut [&mut out]);
        out
    };
    for round in 0..3 {
        for k in 0..3 {
            let mut shift = [0.0; 3];
            shift[k] = h[k];
            let above = sample(&places, shift);
            shift[k] = -h[k];
            let below = sample(&places, shift);
            // Slopes per half of the box, so that all axes count the same.
            for (slope, (a, b)) in slopes.iter_mut().zip(above.iter().zip(below)) {
                slope[k] = (a - b) / 2e-4;
            }
        }
        if round == 2 {
            break;
        }
        let height = sample(&places, [0.0; 3]);
        for ((place, slope), height) in places.iter_mut().zip(&slopes).zip(height) {
            let steep: f64 = slope.iter().map(|s| s * s).sum();
            if steep > 0.0 && steep.is_finite() {
                let limit = 1.5 / CELLS as f64;
                for k in 0..3 {
                    let step = (height * slope[k] / steep).clamp(-limit, limit);
                    place[k] -= step * space.half[k];
                }
            }
        }
    }
    let step = spacing(space.range(2).0, space.range(2).1);
    let mut mesh = Mesh::default();
    for (place, slope) in places.iter().zip(&slopes) {
        mesh.vertices.push(Vertex {
            at: space.boxed(*place),
            normal: unit(slope.map(|s| s as f32)),
            lines: [(place[2] / step) as f32, f32::NAN],
        });
    }
    // Each crossed edge of the lattice joins the four cells around it.
    for z in 0..row {
        for y in 0..row {
            for x in 0..row {
                let a = values[index(x, y, z)];
                let here = [x, y, z];
                for k in 0..3 {
                    let (i, j) = ((k + 1) % 3, (k + 2) % 3);
                    if here[k] >= CELLS
                        || here[i] == 0
                        || here[j] == 0
                        || here[i] >= CELLS
                        || here[j] >= CELLS
                    {
                        continue;
                    }
                    let mut next = here;
                    next[k] += 1;
                    let b = values[index(next[0], next[1], next[2])];
                    if (a > 0.0) == (b > 0.0) {
                        continue;
                    }
                    let around = [(1, 1), (0, 1), (0, 0), (1, 0)].map(|(di, dj)| {
                        let mut c = here;
                        c[i] -= di;
                        c[j] -= dj;
                        numbers[cell(c[0], c[1], c[2])]
                    });
                    if around.contains(&u32::MAX) {
                        continue;
                    }
                    // At a pole the sign changes without passing zero, and the corners stay far away.
                    let grows = around.iter().any(|v| {
                        let normal = slopes[*v as usize];
                        !normal.iter().all(|s| s.is_finite())
                    });
                    if !grows {
                        mesh.quad(around);
                    }
                }
            }
        }
    }
    mesh
}

/// What an object looks like in this space. `progress` runs from 0 to 1 while a matrix acts.
pub fn body(object: &Object, space: &Space, progress: f64) -> Body {
    let mut body = Body {
        alpha: 1.0,
        ..Body::default()
    };
    let deep = |p: &[f64]| [p[0], p[1], p.get(2).copied().unwrap_or(0.0)];
    let line = |path: Vec<Place>, width: f32, alpha: f32| Line {
        path: path.into_iter().map(|p| space.boxed(p)).collect(),
        width,
        alpha,
        through: 0.3,
    };
    match object {
        Object::Surface(f) => {
            let mut machine = Machine::new(f.clone());
            let mut evaluate = |x: &[f64], y: &[f64]| {
                let mut z = vec![0.0; x.len()];
                machine.run(&[x, y], &mut [&mut z]);
                (0..x.len()).map(|i| [x[i], y[i], z[i]]).collect()
            };
            let (x, y) = (space.range(0), space.range(1));
            body.mesh = sheet(
                x,
                y,
                space,
                &mut evaluate,
                [spacing(x.0, x.1), spacing(y.0, y.1)],
            );
        }
        Object::Patch { f, u, v } => {
            let mut machine = Machine::new(f.clone());
            let mut evaluate = |u: &[f64], v: &[f64]| {
                let mut out = [vec![0.0; u.len()], vec![0.0; u.len()], vec![0.0; u.len()]];
                let [x, y, z] = &mut out;
                machine.run(&[u, v], &mut [x, y, z]);
                (0..u.len())
                    .map(|i| [out[0][i], out[1][i], out[2][i]])
                    .collect()
            };
            let steps = [(u.1 - u.0) / 16.0, (v.1 - v.0) / 16.0];
            body.mesh = sheet(*u, *v, space, &mut evaluate, steps);
        }
        Object::Solid(f) => body.mesh = solid(f, space),
        Object::Curve { f, from, to } if f.outputs() == 3 => {
            let detail = space.half.iter().copied().fold(0.0, f64::max) * 6e-4;
            for path in space_curve(f, *from, *to, detail) {
                body.lines.push(line(path, 2.4, 1.0));
            }
        }
        // Curves of the plane lie on the floor.
        Object::Curve { .. }
        | Object::Function { .. }
        | Object::Implicit(_)
        | Object::Region { .. }
        | Object::Path(_)
        | Object::Area { .. } => body.lines = floor(object, space, |_| 0.0),
        Object::Seam { height, .. } => {
            let mut machine = Machine::new(height.clone());
            body.lines = floor(object, space, |p| machine.at(&p));
        }
        Object::Flow(f) => flow::fill(f, space, &mut body),
        Object::Orbit { f, start } => flow::trace(f, start, space, &mut body),
        Object::Point(p) => body.dots.push(space.boxed(deep(p))),
        Object::Points(all) => body.dots.extend(all.iter().map(|p| space.boxed(deep(p)))),
        Object::Vector { from, to } => arrow(&mut body, space, deep(from), deep(to), 2.6, 1.0),
        Object::Segment(a, b) => body.lines.push(line(vec![deep(a), deep(b)], 2.4, 1.0)),
        Object::Line(at, along) => {
            let far = 4.0 * space.half.iter().copied().fold(0.0, f64::max);
            let size = along.iter().map(|v| v * v).sum::<f64>().sqrt();
            let offset: f64 = (0..3)
                .map(|k| (space.center[k] - at[k]) * along[k])
                .sum::<f64>()
                / (size * size);
            let end =
                |side: f64| [0, 1, 2].map(|k| at[k] + along[k] * (offset + side * far / size));
            body.lines.push(line(vec![end(-1.0), end(1.0)], 2.4, 1.0));
        }
        Object::Polygon(corners) => {
            let mut path: Vec<Place> = corners.iter().map(|p| deep(p)).collect();
            let flat: Vec<[f32; 3]> = path.iter().map(|p| space.boxed(*p)).collect();
            let normal = (2..flat.len())
                .map(|i| cross(minus(flat[i - 1], flat[0]), minus(flat[i], flat[0])))
                .fold([0.0; 3], |a, b| [a[0] + b[0], a[1] + b[1], a[2] + b[2]]);
            for at in &flat {
                body.mesh.vertices.push(Vertex {
                    at: *at,
                    normal: unit(normal),
                    lines: [f32::NAN; 2],
                });
            }
            body.mesh
                .triangles
                .extend((2..flat.len() as u32).map(|i| [0, i - 1, i]));
            body.alpha = 0.45;
            path.push(path[0]);
            body.lines.push(line(path, 2.0, 1.0));
        }
        Object::Field(f) => field(&mut body, f, space),
        Object::Matrix(m) => {
            // Flat matrices act on the floor and keep the height.
            let entry = |r: usize, c: usize| {
                let target = if r < m.rows && c < m.cols {
                    m.at(r, c)
                } else {
                    f64::from(u8::from(r == c))
                };
                f64::from(u8::from(r == c)) * (1.0 - progress) + target * progress
            };
            let column = |c: usize| [entry(0, c), entry(1, c), entry(2, c)];
            let corner = |x: f64, y: f64, z: f64| {
                [0, 1, 2].map(|k| x * column(0)[k] + y * column(1)[k] + z * column(2)[k])
            };
            for (c, tip) in [column(0), column(1), column(2)]
                .into_iter()
                .enumerate()
                .take(m.rows)
            {
                arrow(&mut body, space, [0.0; 3], tip, 2.8, 1.0 - 0.2 * c as f32);
            }
            if m.rows == 3 {
                for i in 0..8usize {
                    for bit in (0..3).filter(|bit| i >> bit & 1 == 0) {
                        let p =
                            |i: usize| corner((i & 1) as f64, (i >> 1 & 1) as f64, (i >> 2) as f64);
                        body.lines.push(line(vec![p(i), p(i | 1 << bit)], 1.5, 0.8));
                    }
                }
                for [a, b, c, d] in [
                    [0, 1, 3, 2],
                    [4, 5, 7, 6],
                    [0, 1, 5, 4],
                    [2, 3, 7, 6],
                    [0, 2, 6, 4],
                    [1, 3, 7, 5],
                ] {
                    let p = |i: usize| {
                        space.boxed(corner((i & 1) as f64, (i >> 1 & 1) as f64, (i >> 2) as f64))
                    };
                    let normal = unit(cross(minus(p(b), p(a)), minus(p(d), p(a))));
                    let first = body.mesh.vertices.len() as u32;
                    for i in [a, b, c, d] {
                        body.mesh.vertices.push(Vertex {
                            at: p(i),
                            normal,
                            lines: [f32::NAN; 2],
                        });
                    }
                    body.mesh
                        .triangles
                        .extend([[first, first + 1, first + 2], [first, first + 2, first + 3]]);
                }
                body.alpha = 0.16;
            }
        }
        Object::Slopes(_) | Object::Angle { .. } | Object::Bars(_) => {}
    }
    body
}

fn arrow(body: &mut Body, space: &Space, from: Place, to: Place, width: f32, alpha: f32) {
    body.arrows.push(Arrow {
        from: space.boxed(from),
        to: space.boxed(to),
        width,
        alpha,
    });
}

/// Curves over the floor of the box, with their height at every place.
fn floor(object: &Object, space: &Space, mut height: impl FnMut([f64; 2]) -> f64) -> Vec<Line> {
    let view = view::View::new(space.range(0), space.range(1), [900.0, 900.0]);
    let paths = match object {
        Object::Function { f, sideways } => crate::sample::function(f, *sideways, &view),
        Object::Curve { f, from, to } => crate::sample::curve(f, *from, *to, &view),
        Object::Implicit(f) | Object::Region { f, .. } | Object::Seam { gap: f, .. } => {
            crate::field::implicit(f, &view)
        }
        Object::Path(path) => vec![path.iter().map(|p| [p[0], p[1]]).collect()],
        Object::Area {
            above, from, to, ..
        } => {
            let mut paths = crate::sample::function(above, false, &view);
            paths
                .iter_mut()
                .for_each(|path| path.retain(|p| p[0] >= *from && p[0] <= *to));
            paths
        }
        _ => vec![],
    };
    let mut lines = vec![];
    for mut path in paths {
        // Straight parts may still go up and down.
        if matches!(object, Object::Seam { .. }) {
            path = divided(&path, [0, 1].map(|k| space.half[k] / 75.0));
        }
        let place = |p: [f64; 2]| space.boxed([p[0], p[1], height(p)]);
        lines.push(Line {
            path: path.into_iter().map(place).collect(),
            width: 2.4,
            alpha: 1.0,
            through: 0.3,
        });
    }
    lines
}

/// A path with more places, so that none are further apart than a step.
fn divided(path: &[[f64; 2]], step: [f64; 2]) -> Vec<[f64; 2]> {
    let mut all = path[..path.len().min(1)].to_vec();
    for pair in path.windows(2) {
        let (a, by) = (pair[0], [0, 1].map(|k| pair[1][k] - pair[0][k]));
        let count = (by[0] / step[0]).hypot(by[1] / step[1]).ceil().max(1.0);
        let shares = (1..=count as usize).map(|i| i as f64 / count);
        all.extend(shares.map(|share| [0, 1].map(|k| a[k] + share * by[k])));
    }
    all
}

fn field(body: &mut Body, f: &Arc<Program>, space: &Space) {
    const SIDE: usize = 6;
    let flat = f.outputs() == 2;
    let mut machine = Machine::new(f.clone());
    let mut found = vec![];
    let coordinate = |axis: usize, i: usize| {
        space.center[axis] + space.half[axis] * ((i as f64 + 0.5) / SIDE as f64 * 2.0 - 1.0)
    };
    for k in 0..if flat { 1 } else { SIDE } {
        for j in 0..SIDE {
            for i in 0..SIDE {
                let at = [
                    coordinate(0, i),
                    coordinate(1, j),
                    if flat { 0.0 } else { coordinate(2, k) },
                ];
                let mut v = [0.0; 3];
                machine.point(&at[..f.inputs().min(3)], &mut v[..f.outputs().min(3)]);
                let scaled = [0, 1, 2].map(|k| v[k] / space.half[k]);
                let size = scaled.iter().map(|v| v * v).sum::<f64>().sqrt();
                if size > 0.0 && size.is_finite() {
                    found.push((at, v, size));
                }
            }
        }
    }
    let largest = found.iter().map(|(.., size)| *size).fold(0.0, f64::max);
    for (at, v, size) in found {
        let share = (size / largest).sqrt();
        let length = 0.9 * 2.0 / SIDE as f64 * share.max(0.15);
        let half = [0, 1, 2].map(|k| v[k] * 0.5 * length / size);
        let end = |sign: f64| [0, 1, 2].map(|k| at[k] + sign * half[k]);
        arrow(
            body,
            space,
            end(-1.0),
            end(1.0),
            1.5,
            0.35 + 0.65 * share as f32,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sheet::evaluate;

    fn built(text: &str) -> Body {
        let line = evaluate(&[text.into()], [(-5.0, 5.0); 3], false).remove(0);
        assert_eq!(line.problem, None, "{text}");
        body(&line.objects[0], &Space::default(), 1.0)
    }

    #[test]
    fn projection_can_be_undone() {
        let camera = Space::default().camera(800.0, 600.0);
        let p = [0.3, -0.7, 0.5];
        let q = camera.project(p);
        let back = camera.unproject([q[0], q[1]], q[2]);
        assert!((0..3).all(|k| (back[k] - p[k]).abs() < 1e-4), "{back:?}");
        // Everything around the middle of the box fits into the window from every side.
        for i in 0..40 {
            let camera = Space {
                turn: f64::from(i) * 0.37,
                tilt: f64::from(i % 9) * 0.17,
                ..Space::default()
            }
            .camera(800.0, 600.0);
            for corner in 0..8 {
                let p = camera
                    .project([0, 1, 2].map(|k| if corner >> k & 1 == 1 { 0.84 } else { -0.84 }));
                assert!(
                    p[0] > 0.0 && p[0] < 800.0 && p[1] > 0.0 && p[1] < 600.0,
                    "{p:?}"
                );
            }
        }
    }

    #[test]
    fn surfaces_lie_where_their_equation_holds() {
        let sphere = built("x^2 + y^2 + z^2 = 9").mesh;
        assert!(sphere.triangles.len() > 2_000);
        for v in &sphere.vertices {
            let far = v.at.map(|c| c * 5.0);
            assert!((dot(far, far).sqrt() - 3.0).abs() < 0.01, "{far:?}");
            assert!(dot(unit(v.at), v.normal).abs() > 0.999);
        }
        let bowl = built("z = x^2 / 5").mesh;
        assert!(
            bowl.vertices
                .iter()
                .all(|v| (v.at[2] - v.at[0] * v.at[0]).abs() < 1e-4)
        );
        let tube = built("((2 + cos v) cos u, (2 + cos v) sin u, sin v)").mesh;
        assert_eq!(tube.triangles.len(), 2 * GRID * GRID);
    }

    #[test]
    fn surfaces_end_exactly_where_they_are_undefined() {
        let dome = built("sqrt(9 - x^2 - y^2)").mesh;
        let lowest = dome
            .triangles
            .iter()
            .flatten()
            .map(|i| dome.vertices[*i as usize].at[2])
            .fold(1.0, f32::min);
        assert!(lowest < 0.02, "{lowest}");
        // Poles leave no walls between both sides.
        let torn = built("1/x").mesh;
        assert!(torn.triangles.is_empty());
        let split = built("z = 1/x + 0y").mesh;
        assert!(split.triangles.iter().all(|t| {
            let sides = t.map(|i| split.vertices[i as usize].at[0] > 0.0);
            sides == [true; 3] || sides == [false; 3]
        }));
    }
}
