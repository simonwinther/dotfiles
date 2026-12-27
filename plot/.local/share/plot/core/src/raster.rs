//! Draws surfaces and lines in space into pixels, with depth, light and smooth edges.
use crate::mesh::{Arrow, Body, Camera, Line, Vertex, cross, unit};
use std::sync::{
    Mutex,
    atomic::{AtomicUsize, Ordering},
};

pub type Color = [f32; 3];

pub struct Look {
    pub background: Color,
    pub ink: Color,
}

pub struct Item<'a> {
    pub body: &'a Body,
    pub color: Color,
    /// Told back for the pixel under the pointer. At most 254.
    pub number: u8,
    /// Lines, arrows and points stand out.
    pub strong: bool,
}
impl Item<'_> {
    fn arrows(&self) -> impl Iterator<Item = Arrow> {
        let more = if self.strong { 0.7 } else { 0.0 };
        let arrows = self.body.arrows.iter();
        arrows.map(move |arrow| Arrow {
            width: arrow.width + more,
            ..*arrow
        })
    }
}

/// The part of the window that the box covers.
pub struct Picture {
    /// The window's column and row where it begins.
    pub x: usize,
    pub y: usize,
    pub width: usize,
    pub height: usize,
    /// One color per pixel, as 0xFFRRGGBB.
    pub pixels: Vec<u32>,
    /// How near the surface at each pixel is, or 0 where there is none.
    pub near: Vec<f32>,
    /// One more than the number of the item at each pixel, or 0 where there is none.
    owner: Vec<u8>,
}
impl Picture {
    /// Where to find a pixel of the window, if the picture reaches there.
    pub fn index(&self, x: f32, y: f32) -> Option<usize> {
        let (x, y) = (x - self.x as f32, y - self.y as f32);
        let inside = x >= 0.0 && y >= 0.0 && x < self.width as f32 && y < self.height as f32;
        inside.then(|| y as usize * self.width + x as usize)
    }
    pub fn owner(&self, index: usize) -> Option<usize> {
        usize::from(self.owner[index]).checked_sub(1)
    }
}

/// Rows that one thread draws at a time.
const BAND: usize = 6;

fn mix(a: Color, b: Color, amount: f32) -> Color {
    [0, 1, 2].map(|k| a[k] + (b[k] - a[k]) * amount)
}

/// Things at the back of the box are paler, which shows what is in front.
fn clearness(near: f32) -> f32 {
    // Nearness at the back and at the front of the box, for a camera 6.5 halves away.
    const BACK: f32 = 1.0 / 8.0;
    const FRONT: f32 = 1.0 / 5.0;
    0.62 + 0.38 * ((near - BACK) / (FRONT - BACK)).clamp(0.0, 1.0)
}

/// A vertex on the screen.
#[derive(Clone, Copy)]
struct Corner {
    at: [f32; 3],
    /// Position in the box, light, and the two line counters.
    carried: [f32; 9],
}

/// Corners of the triangles of one item, ready to draw.
struct Flat<'a> {
    item: &'a Item<'a>,
    corners: Vec<Corner>,
    triangles: Vec<[u32; 3]>,
    alpha: f32,
}

struct Strip {
    /// Pixels and depth of the band that is being drawn, at full detail.
    colors: Vec<Color>,
    near: Vec<f32>,
    owner: Vec<u8>,
    cover: Vec<(f32, f32)>,
    touched: Vec<u32>,
    /// The first and the last column with something in it, for each row.
    used: Vec<(usize, usize)>,
    first: usize,
    width: usize,
    rows: usize,
}

pub struct Scene<'a> {
    pub items: &'a [Item<'a>],
    /// Axes and grid lines, drawn in ink.
    pub frame: &'a [Line],
    pub camera: Camera,
    pub width: usize,
    pub height: usize,
    /// Pixels per logical pixel, which keeps widths the same on dense screens.
    pub density: f32,
    /// Samples per pixel along each side.
    pub samples: usize,
    pub look: Look,
}

/// The columns and rows of the window between which everything is.
fn covered(scene: &Scene) -> [(usize, usize); 2] {
    let corners = (0..8).map(|i| [0, 1, 2].map(|k| if i >> k & 1 == 1 { 1.0 } else { -1.0 }));
    let places = corners.chain(
        scene
            .frame
            .iter()
            .flat_map(|line| line.path.iter().copied()),
    );
    let mut ends = [(f32::INFINITY, f32::NEG_INFINITY); 2];
    for at in places.map(|place| scene.camera.project(place)) {
        for (end, at) in ends.iter_mut().zip(at) {
            *end = (end.0.min(at), end.1.max(at));
        }
    }
    // Lines and points are wider than their middle.
    let margin = 8.0 * scene.density;
    let mut sizes = [scene.width, scene.height].into_iter();
    ends.map(|(low, high)| {
        let size = sizes.next().unwrap_or(1).max(1);
        let low = ((low - margin).max(0.0) as usize).min(size - 1);
        (
            low,
            ((high + margin).max(0.0) as usize + 1).clamp(low + 1, size),
        )
    })
}

pub fn draw(scene: &Scene) -> Picture {
    let samples = scene.samples.max(1);
    let [(x, right), (y, bottom)] = covered(scene);
    let (width, height) = (right - x, bottom - y);
    let camera = Camera {
        middle: [
            scene.camera.middle[0] - x as f32,
            scene.camera.middle[1] - y as f32,
        ]
        .map(|v| v * samples as f32),
        scale: scene.camera.scale * samples as f32,
        ..scene.camera
    };
    let density = scene.density * samples as f32;
    let flats: Vec<Flat> = scene
        .items
        .iter()
        .flat_map(|item| flatten(item, &camera, density))
        .collect();
    let bands = height.div_ceil(BAND);
    let mut bins: Vec<Vec<(u32, u32)>> = vec![vec![]; bands];
    let tall = (BAND * samples) as f32;
    // Surfaces that let light through come last.
    let mut order: Vec<usize> = (0..flats.len()).collect();
    order.sort_by_key(|i| flats[*i].alpha < 1.0);
    for i in order {
        let flat = &flats[i];
        for (t, triangle) in flat.triangles.iter().enumerate() {
            let ys = triangle.map(|c| flat.corners[c as usize].at[1]);
            let (low, high) = (ys[0].min(ys[1]).min(ys[2]), ys[0].max(ys[1]).max(ys[2]));
            if !(high >= 0.0 && low < (height * samples) as f32) {
                continue;
            }
            let (first, last) = (
                (low / tall).max(0.0) as usize,
                ((high / tall) as usize).min(bands - 1),
            );
            for bin in &mut bins[first..=last] {
                bin.push((i as u32, t as u32));
            }
        }
    }
    let count = width * height;
    let mut picture = Picture {
        x,
        y,
        width,
        height,
        pixels: vec![0; count],
        near: vec![0.0; count],
        owner: vec![0; count],
    };
    let next = AtomicUsize::new(0);
    let targets: Vec<_> = picture
        .pixels
        .chunks_mut(width * BAND)
        .zip(picture.near.chunks_mut(width * BAND))
        .zip(picture.owner.chunks_mut(width * BAND))
        .map(Mutex::new)
        .collect();
    let threads = std::thread::available_parallelism()
        .map_or(2, |n| n.get().div_ceil(2))
        .clamp(1, 8);
    let work = || {
        let (wide, tall) = (width * samples, BAND * samples);
        let mut strip = Strip {
            colors: vec![scene.look.background; wide * tall],
            near: vec![0.0; wide * tall],
            owner: vec![0; wide * tall],
            cover: vec![(0.0, 0.0); wide * tall],
            touched: vec![],
            used: vec![(wide, 0); tall],
            first: 0,
            width: wide,
            rows: tall,
        };
        loop {
            let band = next.fetch_add(1, Ordering::Relaxed);
            let Some(target) = targets.get(band) else {
                break;
            };
            strip.clear(scene.look.background);
            strip.first = band * tall;
            let glass = bins[band]
                .iter()
                .position(|(i, _)| flats[*i as usize].alpha < 1.0)
                .unwrap_or(bins[band].len());
            for (i, t) in &bins[band][..glass] {
                strip.triangle(&flats[*i as usize], *t, &scene.look, density);
            }
            for line in scene.frame {
                strip.line(line, line.width, scene.look.ink, &camera, density, false);
            }
            for item in scene.items {
                let more = if item.strong { 0.9 } else { 0.0 };
                for line in &item.body.lines {
                    let width = line.width + more;
                    strip.line(line, width, item.color, &camera, density, true);
                }
                for arrow in item.arrows() {
                    let shaft = shaft(&arrow, &camera, density);
                    strip.line(&shaft, shaft.width, item.color, &camera, density, true);
                }
                for dot in &item.body.dots {
                    strip.ball(*dot, item, &camera, density, &scene.look);
                }
            }
            for (i, t) in &bins[band][glass..] {
                strip.triangle(&flats[*i as usize], *t, &scene.look, density);
            }
            let mut target = target.lock().unwrap_or_else(|e| e.into_inner());
            let ((pixels, near), owner) = &mut *target;
            strip.settle(pixels, near, owner, samples, scene.look.background);
        }
    };
    std::thread::scope(|scope| {
        for _ in 1..threads.min(bands) {
            scope.spawn(work);
        }
        work();
    });
    drop(targets);
    picture
}

/// Size of an arrow's head on the screen.
const HEAD: (f32, f32) = (13.0, 4.6);

/// The head's direction, length and radius in units of the box. It is shorter when the whole
/// arrow is short, and longer when it points towards or away from the viewer, so that it always
/// looks like a head.
fn head(arrow: &Arrow, camera: &Camera, density: f32) -> ([f32; 3], f32, f32) {
    let along = [0, 1, 2].map(|k| arrow.to[k] - arrow.from[k]);
    let size = along.iter().map(|v| v * v).sum::<f32>().sqrt();
    let along = unit(along);
    let sideways = cross(along, unit(toward(arrow.to, camera)))
        .iter()
        .map(|v| v * v)
        .sum::<f32>()
        .sqrt();
    let pixel = 1.0 / (camera.project(arrow.to)[2] * camera.scale);
    let scale = (arrow.width / 2.6).max(0.62) * density * pixel;
    let wanted = HEAD.0 * scale / sideways.max(0.35);
    let length = wanted.min(0.6 * size);
    (along, length, HEAD.1 * scale * length / wanted)
}
/// From a place in the box to the eye.
fn toward(at: [f32; 3], camera: &Camera) -> [f32; 3] {
    [0, 1, 2].map(|k| camera.back[k] * 6.5 - at[k])
}
fn shaft(arrow: &Arrow, camera: &Camera, density: f32) -> Line {
    let (along, length, _) = head(arrow, camera, density);
    let end = [0, 1, 2].map(|k| arrow.to[k] - along[k] * length * 0.8);
    Line {
        path: vec![arrow.from, end],
        width: arrow.width,
        alpha: arrow.alpha,
        through: 0.3,
    }
}

fn flatten<'a>(item: &'a Item, camera: &Camera, density: f32) -> Vec<Flat<'a>> {
    // The light stands at the upper left, behind the viewer.
    let light = unit(
        [0, 1, 2].map(|k| -0.45 * camera.right[k] + 0.6 * camera.up[k] + 0.75 * camera.back[k]),
    );
    let corner = |v: &Vertex| {
        // Both sides of a surface are lit.
        let toward = toward(v.at, camera);
        let facing = (0..3).map(|k| v.normal[k] * toward[k]).sum::<f32>();
        let bright = (0..3).map(|k| v.normal[k] * light[k]).sum::<f32>() * facing.signum();
        let edge = (facing / toward.iter().map(|t| t * t).sum::<f32>().sqrt()).abs();
        let [x, y, z] = v.at;
        Corner {
            at: camera.project(v.at),
            carried: [x, y, z, bright, edge, v.lines[0], v.lines[1], 0.0, 0.0],
        }
    };
    let body = item.body;
    let mut out = vec![];
    if !body.mesh.triangles.is_empty() {
        out.push(Flat {
            item,
            corners: body.mesh.vertices.iter().map(corner).collect(),
            triangles: body.mesh.triangles.clone(),
            alpha: body.alpha,
        });
    }
    for arrow in item.arrows() {
        const ROUND: usize = 14;
        let (along, length, radius) = head(&arrow, camera, density);
        let side = unit(cross(
            along,
            if along[2].abs() < 0.9 {
                [0.0, 0.0, 1.0]
            } else {
                [1.0, 0.0, 0.0]
            },
        ));
        let up = cross(along, side);
        let base = [0, 1, 2].map(|k| arrow.to[k] - along[k] * length);
        let mut cone = Flat {
            item,
            corners: vec![],
            triangles: vec![],
            alpha: 1.0,
        };
        // Mostly in the plain color, because the shaft is as well.
        let corner = |at: [f32; 3], bright: f32| {
            let [x, y, z] = at;
            Corner {
                at: camera.project(at),
                carried: [x, y, z, bright, 1.0, f32::NAN, f32::NAN, 0.0, 0.0],
            }
        };
        const PLAIN: f32 = 0.714;
        for i in 0..ROUND {
            let (s, c) = (i as f32 / ROUND as f32 * std::f32::consts::TAU).sin_cos();
            let out = [0, 1, 2].map(|k| side[k] * c + up[k] * s);
            let normal = unit([0, 1, 2].map(|k| out[k] * length + along[k] * radius));
            let rim = [0, 1, 2].map(|k| base[k] + out[k] * radius);
            let bright = PLAIN + 0.24 * (0..3).map(|k| normal[k] * light[k]).sum::<f32>();
            cone.corners.extend([
                corner(rim, bright),
                corner(arrow.to, bright),
                corner(rim, PLAIN - 0.16),
            ]);
            let (a, b) = (3 * i as u32, 3 * ((i + 1) % ROUND) as u32);
            cone.triangles
                .extend([[a, b, a + 1], [a + 2, b + 2, 3 * ROUND as u32]]);
        }
        cone.corners.push(corner(base, PLAIN - 0.16));
        out.push(cone);
    }
    out
}

fn shaded(color: Color, bright: f32, edge: f32, look: &Look) -> Color {
    let dark = mix(look.background, color, 0.45);
    let pale = mix(color, [1.0; 3], 0.35);
    let light = 0.3 + 0.7 * bright.max(0.0);
    let lit = if light < 0.8 {
        mix(dark, color, light / 0.8)
    } else {
        mix(color, pale, (light - 0.8) / 0.2)
    };
    // Surfaces that turn away grow slightly darker, which separates overlapping folds.
    mix(dark, lit, (edge * 3.0).clamp(0.55, 1.0))
}

fn packed(color: Color) -> u32 {
    let [r, g, b] = color.map(|v| (v * 255.0 + 0.5).clamp(0.0, 255.0) as u32);
    0xFF00_0000 | r << 16 | g << 8 | b
}

impl Strip {
    /// Most of the window is usually empty, so only clean up what the last band has used.
    fn clear(&mut self, background: Color) {
        for (row, used) in self.used.iter_mut().enumerate() {
            let (from, to) = std::mem::replace(used, (self.width, 0));
            if from < to {
                let part = row * self.width + from..row * self.width + to;
                self.colors[part.clone()].fill(background);
                self.near[part.clone()].fill(0.0);
                self.owner[part].fill(0);
            }
        }
    }
    fn uses(&mut self, row: usize, from: usize, to: usize) {
        let used = &mut self.used[row];
        *used = (used.0.min(from), used.1.max(to));
    }

    fn triangle(&mut self, flat: &Flat, number: u32, look: &Look, density: f32) {
        let [a, b, c] = flat.triangles[number as usize].map(|i| &flat.corners[i as usize]);
        let area =
            (b.at[0] - a.at[0]) * (c.at[1] - a.at[1]) - (b.at[1] - a.at[1]) * (c.at[0] - a.at[0]);
        if area == 0.0 || !area.is_finite() {
            return;
        }
        let (b, c, area) = if area < 0.0 {
            (c, b, -area)
        } else {
            (b, c, area)
        };
        let xs = [a.at[0], b.at[0], c.at[0]];
        let ys = [a.at[1], b.at[1], c.at[1]];
        let low = |v: [f32; 3]| v[0].min(v[1]).min(v[2]);
        let high = |v: [f32; 3]| v[0].max(v[1]).max(v[2]);
        let first = self.first as f32;
        let x0 = (low(xs) - 0.5).ceil().max(0.0) as usize;
        let x1 = ((high(xs) - 0.5).floor() + 1.0).clamp(0.0, self.width as f32) as usize;
        let y0 = (low(ys) - first - 0.5).ceil().max(0.0) as usize;
        let y1 = ((high(ys) - first - 0.5).floor() + 1.0).clamp(0.0, self.rows as f32) as usize;
        // Each edge grows inwards; pixels exactly on it belong to one side only.
        let edge = |p: &Corner, q: &Corner| {
            let (dx, dy) = (q.at[0] - p.at[0], q.at[1] - p.at[1]);
            let owned = dy < 0.0 || dy == 0.0 && dx > 0.0;
            (-dy, dx, dy * p.at[0] - dx * p.at[1], owned)
        };
        let edges = [edge(b, c), edge(c, a), edge(a, b)];
        let blend = |wa: f32, wb: f32, wc: f32, k: usize| {
            wa * a.carried[k] + wb * b.carried[k] + wc * c.carried[k]
        };
        // How fast the line counters change across the screen.
        let rate = [5, 6].map(|k| {
            let dx =
                (edges[0].0 * a.carried[k] + edges[1].0 * b.carried[k] + edges[2].0 * c.carried[k])
                    / area;
            let dy =
                (edges[0].1 * a.carried[k] + edges[1].1 * b.carried[k] + edges[2].1 * c.carried[k])
                    / area;
            dx.hypot(dy)
        });
        for y in y0..y1 {
            self.uses(y, x0, x1);
            let py = first + y as f32 + 0.5;
            for x in x0..x1 {
                let px = x as f32 + 0.5;
                let [wa, wb, wc] = edges.map(|(ex, ey, e0, owned)| {
                    let w = ex * px + ey * py + e0;
                    if w == 0.0 && !owned { -1.0 } else { w }
                });
                if wa < 0.0 || wb < 0.0 || wc < 0.0 {
                    continue;
                }
                let (wa, wb, wc) = (wa / area, wb / area, wc / area);
                let near = wa * a.at[2] + wb * b.at[2] + wc * c.at[2];
                let at = y * self.width + x;
                if near <= self.near[at] {
                    continue;
                }
                if (0..3).any(|k| blend(wa, wb, wc, k).abs() > 1.0005) {
                    continue;
                }
                let mut color = shaded(
                    flat.item.color,
                    blend(wa, wb, wc, 3),
                    blend(wa, wb, wc, 4),
                    look,
                );
                for (k, rate) in [5, 6].into_iter().zip(rate) {
                    let count = blend(wa, wb, wc, k);
                    if count.is_nan() || rate <= 0.0 {
                        continue;
                    }
                    let away = (count - count.round()).abs() / rate;
                    // Lines fade where they would crowd together.
                    let room = ((1.0 / rate / density - 5.0) / 8.0).clamp(0.0, 1.0);
                    let cover = (0.5 * density + 0.5 - away).clamp(0.0, 1.0) * room;
                    color = mix(color, mix(color, look.background, 0.42), cover);
                }
                color = mix(look.background, color, clearness(near));
                if flat.alpha < 1.0 {
                    self.colors[at] = mix(self.colors[at], color, flat.alpha);
                } else {
                    self.colors[at] = color;
                    self.near[at] = near;
                    self.owner[at] = flat.item.number + 1;
                }
            }
        }
    }

    fn line(
        &mut self,
        line: &Line,
        width: f32,
        color: Color,
        camera: &Camera,
        density: f32,
        bounded: bool,
    ) {
        let radius = 0.5 * width * density;
        let (top, bottom) = (
            self.first as f32 - radius - 1.0,
            (self.first + self.rows) as f32 + radius + 1.0,
        );
        for pair in line.path.windows(2) {
            let Some((p, q)) = (if bounded {
                inside(pair[0], pair[1])
            } else {
                Some((pair[0], pair[1]))
            }) else {
                continue;
            };
            let (p, q) = (camera.project(p), camera.project(q));
            if p[1].max(q[1]) < top || p[1].min(q[1]) > bottom {
                continue;
            }
            let (dx, dy) = (q[0] - p[0], q[1] - p[1]);
            let size = dx * dx + dy * dy;
            let reach = radius + 1.0;
            let y0 = (p[1].min(q[1]) - reach - self.first as f32).max(0.0) as usize;
            let y1 = ((p[1].max(q[1]) + reach - self.first as f32 + 1.0).max(0.0) as usize)
                .min(self.rows);
            for y in y0..y1 {
                let py = (self.first + y) as f32 + 0.5;
                // Only the part of the row that this piece can reach.
                let (mut left, mut right) = (p[0].min(q[0]) - reach, p[0].max(q[0]) + reach);
                if dy.abs() > 1e-3 {
                    let slope = dx / dy;
                    let middle = p[0] + (py - p[1]) * slope;
                    let spread = reach * (1.0 + slope * slope).sqrt() + reach;
                    left = left.max(middle - spread);
                    right = right.min(middle + spread);
                }
                let x0 = left.max(0.0) as usize;
                let x1 = ((right + 1.0).max(0.0) as usize).min(self.width);
                self.uses(y, x0, x1);
                for x in x0..x1 {
                    let px = x as f32 + 0.5;
                    let t = if size > 0.0 {
                        (((px - p[0]) * dx + (py - p[1]) * dy) / size).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    let away = (px - p[0] - dx * t).hypot(py - p[1] - dy * t);
                    let cover = (radius + 0.5 - away).clamp(0.0, 1.0).min(width * density);
                    if cover <= 0.0 {
                        continue;
                    }
                    let at = y * self.width + x;
                    let near = p[2] + (q[2] - p[2]) * t;
                    let hidden = near * 1.0015 < self.near[at];
                    let strength = cover * if hidden { line.through } else { 1.0 };
                    let known = &mut self.cover[at];
                    if known.0 == 0.0 {
                        self.touched.push(at as u32);
                    }
                    if strength > known.0 {
                        *known = (strength, near);
                    }
                }
            }
        }
        // Blend once per line, so that joints do not show.
        for at in self.touched.drain(..) {
            let at = at as usize;
            let (cover, near) = std::mem::take(&mut self.cover[at]);
            self.colors[at] = mix(self.colors[at], color, cover * line.alpha * clearness(near));
        }
    }

    fn ball(&mut self, dot: [f32; 3], item: &Item, camera: &Camera, density: f32, look: &Look) {
        let inside = dot.iter().all(|v| v.abs() <= 1.001);
        if !inside {
            return;
        }
        let radius = if item.strong { 6.2 } else { 5.0 } * density;
        let middle = camera.project(dot);
        let ring = radius + 1.5 * density;
        let y0 = (middle[1] - ring - self.first as f32 - 1.0).max(0.0) as usize;
        let y1 = ((middle[1] + ring - self.first as f32 + 1.0).max(0.0) as usize).min(self.rows);
        let x0 = (middle[0] - ring - 1.0).max(0.0) as usize;
        let x1 = ((middle[0] + ring + 1.0).max(0.0) as usize).min(self.width);
        for y in y0..y1 {
            self.uses(y, x0, x1);
            for x in x0..x1 {
                let (dx, dy) = (
                    x as f32 + 0.5 - middle[0],
                    (self.first + y) as f32 + 0.5 - middle[1],
                );
                let away = dx.hypot(dy);
                let at = y * self.width + x;
                let through = if middle[2] * 1.02 < self.near[at] {
                    0.35
                } else {
                    1.0
                };
                let outer = (ring + 0.5 - away).clamp(0.0, 1.0) * through;
                if outer <= 0.0 {
                    continue;
                }
                let inner = (radius + 0.5 - away).clamp(0.0, 1.0);
                let (nx, ny) = (dx / radius, dy / radius);
                let nz = (1.0 - nx * nx - ny * ny).max(0.0).sqrt();
                let bright = (-0.45 * nx - 0.6 * ny + 0.75 * nz) / 1.06;
                let color = mix(
                    look.background,
                    shaded(item.color, bright, 1.0, look),
                    inner,
                );
                self.colors[at] = mix(self.colors[at], color, outer);
                if through == 1.0 && inner > 0.5 {
                    self.owner[at] = item.number + 1;
                    self.near[at] = self.near[at].max(middle[2]);
                }
            }
        }
    }

    /// Average the samples of each pixel.
    fn settle(
        &self,
        pixels: &mut [u32],
        near: &mut [f32],
        owner: &mut [u8],
        samples: usize,
        background: Color,
    ) {
        let width = self.width / samples;
        let share = 1.0 / (samples * samples) as f32;
        pixels.fill(packed(background));
        for row in 0..pixels.len() / width {
            let used = &self.used[row * samples..(row + 1) * samples];
            let from = used.iter().map(|u| u.0).min().unwrap_or(0) / samples;
            let to = used
                .iter()
                .map(|u| u.1)
                .max()
                .unwrap_or(0)
                .div_ceil(samples);
            for column in from..to {
                let mut sum = [0.0f32; 3];
                let first = row * samples * self.width + column * samples;
                for line in 0..samples {
                    for color in &self.colors[first + line * self.width..][..samples] {
                        for k in 0..3 {
                            sum[k] += color[k];
                        }
                    }
                }
                let at = row * width + column;
                pixels[at] = packed(sum.map(|v| v * share));
                near[at] = self.near[first];
                owner[at] = self.owner[first];
            }
        }
    }
}

/// The part of a line inside the box.
pub fn inside(p: [f32; 3], q: [f32; 3]) -> Option<([f32; 3], [f32; 3])> {
    let mut ends = p.iter().chain(&q);
    if ends.any(|v| !v.is_finite()) {
        return None;
    }
    let (mut enter, mut leave) = (0.0f32, 1.0f32);
    for k in 0..3 {
        let change = q[k] - p[k];
        if change == 0.0 {
            if p[k].abs() > 1.001 {
                return None;
            }
            continue;
        }
        let (a, b) = ((-1.001 - p[k]) / change, (1.001 - p[k]) / change);
        enter = enter.max(a.min(b));
        leave = leave.min(a.max(b));
    }
    let at = |t: f32| [0, 1, 2].map(|k| p[k] + (q[k] - p[k]) * t);
    (enter <= leave).then(|| (at(enter), at(leave)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        mesh::{Space, body},
        sheet::evaluate,
    };

    fn picture(text: &str, samples: usize) -> Picture {
        shown(text, samples, false)
    }
    fn shown(text: &str, samples: usize, strong: bool) -> Picture {
        let line = evaluate(&[text.into()], [(-5.0, 5.0); 3], false).remove(0);
        let space = Space::default();
        let body = body(&line.objects[0], &space, 1.0);
        let item = Item {
            body: &body,
            color: [0.4, 0.75, 0.5],
            number: 3,
            strong,
        };
        draw(&Scene {
            items: &[item],
            frame: &[],
            camera: space.camera(640.0, 480.0),
            width: 640,
            height: 480,
            density: 1.0,
            samples,
            look: Look {
                background: [0.06, 0.1, 0.08],
                ink: [0.9; 3],
            },
        })
    }

    #[test]
    fn a_sphere_is_a_filled_disc_with_the_nearest_point_in_front() {
        let picture = picture("x^2 + y^2 + z^2 = 9", 1);
        let middle = picture.index(320.5, 240.5).unwrap();
        assert_eq!(picture.owner(middle), Some(3));
        let camera = Space::default().camera(640.0, 480.0);
        let p = camera.unproject([320.5, 240.5], picture.near[middle]);
        let far = p.map(|v| v * 5.0);
        assert!(
            (far.iter().map(|v| v * v).sum::<f32>().sqrt() - 3.0).abs() < 0.03,
            "{far:?}"
        );
        assert_eq!(picture.index(1.0, 1.0), None, "only the box is drawn");
        assert_eq!(picture.owner(0), None);
        // No holes between triangles.
        let row: Vec<_> = (0..640)
            .map(|x| {
                picture
                    .index(x as f32, 240.5)
                    .and_then(|i| picture.owner(i))
            })
            .collect();
        let (first, last) = (
            row.iter().position(|o| *o == Some(3)).unwrap(),
            row.iter().rposition(|o| *o == Some(3)).unwrap(),
        );
        assert!(row[first..=last].iter().all(|o| *o == Some(3)));
    }

    /// How many pixels differ from the empty corner.
    fn drawn(picture: &Picture) -> usize {
        let pixels = &picture.pixels;
        pixels.iter().filter(|p| **p != pixels[0]).count()
    }

    #[test]
    fn every_kind_of_body_can_be_drawn() {
        for text in [
            "z = sin(x) cos(y)",
            "(cos(t), sin(t), t/5)",
            "(1, 2, 3)",
            "[1, 2, 3]",
            "[1, 0, 1; 0, 2, 0; 0, 1, 1]",
            "polygon((0, 0, 0), (3, 0, 0), (0, 3, 2))",
            "line((0, 0, 0), (1, 1, 1))",
            "[y, -x, z]",
            "x^2 + y^2 = 4",
        ] {
            let drawn = drawn(&picture(text, 1));
            assert!(drawn > 60, "{text}: {drawn}");
        }
    }

    #[test]
    fn lines_arrows_and_points_can_stand_out() {
        let size = |text: &str, strong: bool| drawn(&shown(text, 2, strong));
        for text in ["(cos(t), sin(t), t/5)", "(1, 2, 3)", "[1, 2, 3]"] {
            let (calm, strong) = (size(text, false), size(text, true));
            assert!(strong > calm + calm / 10, "{text}: {calm} {strong}");
        }
        let surface = "x^2 + y^2 + z^2 = 9";
        assert_eq!(size(surface, true), size(surface, false));
    }

    #[test]
    fn turning_a_surface_stays_smooth() {
        let line = evaluate(&["z = sin(x) cos(y)".into()], [(-5.0, 5.0); 3], false).remove(0);
        let space = Space::default();
        let start = std::time::Instant::now();
        let body = body(&line.objects[0], &space, 1.0);
        let built = start.elapsed();
        let time = |samples: usize| {
            let start = std::time::Instant::now();
            draw(&Scene {
                items: &[Item {
                    body: &body,
                    color: [0.4, 0.75, 0.5],
                    number: 0,
                    strong: false,
                }],
                frame: &[],
                camera: space.camera(1600.0, 1000.0),
                width: 1600,
                height: 1000,
                density: 1.2,
                samples,
                look: Look {
                    background: [0.0; 3],
                    ink: [1.0; 3],
                },
            });
            start.elapsed()
        };
        eprintln!(
            "surface: built in {built:?}, drawn in {:?}, with smooth edges in {:?}",
            time(1),
            time(2)
        );
    }
}
