//! Functions of x and y on the screen: curves where they are zero, the areas
//! where they are positive, and lines of equal height.
use crate::{
    graph::{Graph, Id, Var},
    program::{Machine, Program, stopped},
    sample::{Path, thin},
    view::{Spot, View, clipped, step},
};
use std::{
    collections::HashMap,
    hash::{BuildHasherDefault, Hasher},
    sync::Arc,
};

/// The finest cells, in pixels, and how many of them a block has along each side.
const CELL: f64 = 2.0;
const SPLIT: i32 = 4;
const CORNERS: usize = (SPLIT as usize + 1) * (SPLIT as usize + 1);
/// The lattice avoids whole pixels, where lines such as x = 0 often lie.
const SHIFT: f64 = 0.371;

type Corner = (i32, i32);
/// An edge of the lattice: its first corner, and whether it runs downwards.
type Edge = (i32, i32, bool);

/// Edges are close together, so one multiplication spreads them well enough.
#[derive(Default)]
struct Quick(u64);
impl Hasher for Quick {
    fn write(&mut self, bytes: &[u8]) {
        bytes.iter().for_each(|b| self.write_i32(i32::from(*b)));
    }
    fn write_i32(&mut self, value: i32) {
        self.0 = (self.0.rotate_left(5) ^ value as u32 as u64).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
    fn write_u8(&mut self, value: u8) {
        self.write_i32(i32::from(value));
    }
    fn finish(&self) -> u64 {
        self.0
    }
}
type Numbered = HashMap<Edge, u32, BuildHasherDefault<Quick>>;

struct Lattice<'a> {
    machine: Machine,
    view: &'a View,
    columns: i32,
    rows: i32,
    /// For each block, the place of its values, or `FAR` when nothing happens in it.
    index: Vec<u32>,
    /// Blocks that were looked at closely, with the values at their corners.
    blocks: Vec<(Corner, [f64; CORNERS])>,
    numbers: Numbered,
    /// Where the function is zero on each edge that it crosses.
    crossings: Vec<Option<Spot>>,
}
const FAR: u32 = u32::MAX;

fn other_end((x, y, down): Edge) -> Corner {
    if down { (x, y + 1) } else { (x + 1, y) }
}

impl Lattice<'_> {
    fn spot(corner: Corner) -> Spot {
        [
            f64::from(corner.0) * CELL - SHIFT,
            f64::from(corner.1) * CELL - SHIFT,
        ]
    }

    fn evaluate(&mut self, spots: &[Spot]) -> Vec<f64> {
        let places: Vec<Spot> = spots.iter().map(|p| self.view.to_plane(*p)).collect();
        let x: Vec<f64> = places.iter().map(|p| p[0]).collect();
        let y: Vec<f64> = places.iter().map(|p| p[1]).collect();
        let mut out = vec![0.0; spots.len()];
        self.machine.run(&[&x, &y], &mut [&mut out]);
        out
    }

    fn look_closely(&mut self, blocks: &[Corner]) {
        let mut spots = Vec::with_capacity(blocks.len() * CORNERS);
        for (bx, by) in blocks {
            for y in 0..=SPLIT {
                for x in 0..=SPLIT {
                    spots.push(Self::spot((bx * SPLIT + x, by * SPLIT + y)));
                }
            }
        }
        let values = self.evaluate(&spots);
        for (block, values) in blocks.iter().zip(values.as_chunks::<CORNERS>().0) {
            self.index[(block.1 * self.columns + block.0) as usize] = self.blocks.len() as u32;
            self.blocks.push((*block, *values));
        }
    }

    fn block(&self, (x, y): Corner) -> Option<&[f64; CORNERS]> {
        if !(0..self.columns).contains(&x) || !(0..self.rows).contains(&y) {
            return None;
        }
        self.blocks
            .get(self.index[(y * self.columns + x) as usize] as usize)
            .map(|(_, values)| values)
    }
    fn crossing(&self, edge: &Edge) -> Option<u32> {
        self.numbers
            .get(edge)
            .copied()
            .filter(|i| self.crossings[*i as usize].is_some())
    }

    /// Find where the function is zero on edges with different signs at their ends.
    /// `gaps` also places the border of undefined parts, which areas need.
    fn cross(&mut self, edges: &[(Edge, f64, f64)], gaps: bool) {
        struct Search {
            number: u32,
            inside: Spot,
            outside: Spot,
            start: (f64, f64),
            values: (f64, f64),
            open: bool,
        }
        let mut searches = Vec::with_capacity(edges.len());
        for (edge, fa, fb) in edges {
            let number = self.crossings.len() as u32;
            if *self.numbers.entry(*edge).or_insert(number) != number {
                continue;
            }
            self.crossings.push(None);
            let (a, b) = ((edge.0, edge.1), other_end(*edge));
            let (inside, outside, values) = if *fa > 0.0 {
                (a, b, (*fa, *fb))
            } else {
                (b, a, (*fb, *fa))
            };
            searches.push(Search {
                number,
                inside: Self::spot(inside),
                outside: Self::spot(outside),
                start: values,
                values,
                open: true,
            });
        }
        let mix = |a: Spot, b: Spot, t: f64| [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
        for round in 0..7 {
            let mut open: Vec<&mut Search> = searches.iter_mut().filter(|s| s.open).collect();
            if open.is_empty() {
                break;
            }
            let guesses: Vec<Spot> = open
                .iter()
                .map(|s| {
                    let share = s.values.0 / (s.values.0 - s.values.1);
                    // Straight guesses first, and halves for whatever resists them.
                    let share = if round < 2 && share.is_finite() {
                        share.clamp(0.02, 0.98)
                    } else {
                        0.5
                    };
                    mix(s.inside, s.outside, share)
                })
                .collect();
            let found = self.evaluate(&guesses);
            for ((search, guess), value) in open.iter_mut().zip(guesses).zip(found) {
                if value > 0.0 {
                    (search.inside, search.values.0) = (guess, value);
                } else {
                    (search.outside, search.values.1) = (guess, value);
                }
                let close = value.abs() <= 0.02 * search.start.0.max(search.start.1.abs());
                search.open = !close;
            }
        }
        for s in searches {
            let (above, below) = s.values;
            self.crossings[s.number as usize] = if below.is_nan() {
                gaps.then(|| mix(s.inside, s.outside, 0.5))
            } else {
                let share = above / (above - below);
                let spot = mix(
                    s.inside,
                    s.outside,
                    if share.is_finite() { share } else { 0.5 },
                );
                // Values shrink towards a zero, stay the same at a jump and grow at a pole.
                let (first, last) = (s.start.0, s.start.1.abs());
                let shrinks = above <= 1.01 * first && below.abs() <= 1.01 * last;
                (gaps || shrinks && above.min(below.abs()) <= 0.2 * first.max(last)).then_some(spot)
            };
        }
    }
}

/// The sides of a cell in order around it.
fn sides((x, y): Corner) -> [Edge; 4] {
    [
        (x, y, false),
        (x + 1, y, true),
        (x, y + 1, false),
        (x, y, true),
    ]
}
fn corners((x, y): Corner) -> [Corner; 4] {
    [(x, y), (x + 1, y), (x + 1, y + 1), (x, y + 1)]
}

fn survey<'a>(f: &Arc<Program>, view: &'a View, gaps: bool) -> (Lattice<'a>, Vec<Corner>) {
    let size = CELL * f64::from(SPLIT);
    let (columns, rows) = (
        (view.size[0] / size) as i32 + 2,
        (view.size[1] / size) as i32 + 2,
    );
    let mut lattice = Lattice {
        machine: Machine::new(f.clone()),
        view,
        columns,
        rows,
        index: vec![FAR; (columns * rows) as usize],
        blocks: vec![],
        numbers: Numbered::default(),
        crossings: vec![],
    };
    let at = |x: i32, y: i32| (y * (columns + 1) + x) as usize;
    let mut spots = Vec::with_capacity(((columns + 1) * (rows + 1)) as usize);
    for y in 0..=rows {
        for x in 0..=columns {
            spots.push(Lattice::spot((x * SPLIT, y * SPLIT)));
        }
    }
    let coarse = lattice.evaluate(&spots);
    let mut whole = vec![];
    let mut queue = vec![];
    for y in 0..rows {
        for x in 0..columns {
            let values =
                [at(x, y), at(x + 1, y), at(x + 1, y + 1), at(x, y + 1)].map(|i| coarse[i]);
            let positive = values.iter().filter(|v| **v > 0.0).count();
            let undefined = values.iter().filter(|v| v.is_nan()).count();
            let low = values.iter().fold(f64::INFINITY, |a, b| a.min(b.abs()));
            let spread = values.iter().fold(f64::NEG_INFINITY, |a, b| a.max(*b))
                - values.iter().fold(f64::INFINITY, |a, b| a.min(*b));
            // Near zero compared to how much it changes, the function may cross in between.
            if positive != 0 && positive != 4
                || undefined != 0 && undefined != 4
                || low < 0.35 * spread
            {
                queue.push((x, y));
            } else if positive == 4 {
                whole.push((x, y));
            }
        }
    }
    while !queue.is_empty() && !stopped() {
        let start = lattice.blocks.len();
        queue.sort_unstable();
        queue.dedup();
        lattice.look_closely(&std::mem::take(&mut queue));
        let mut edges = vec![];
        for ((bx, by), values) in &lattice.blocks[start..] {
            for y in 0..=SPLIT {
                for x in 0..=SPLIT {
                    let at = |x: i32, y: i32| values[(y * (SPLIT + 1) + x) as usize];
                    let fa = at(x, y);
                    for (down, fits) in [(false, x < SPLIT), (true, y < SPLIT)] {
                        if !fits {
                            continue;
                        }
                        let fb = if down { at(x, y + 1) } else { at(x + 1, y) };
                        if (fa > 0.0) == (fb > 0.0) || !gaps && (fa.is_nan() || fb.is_nan()) {
                            continue;
                        }
                        edges.push(((bx * SPLIT + x, by * SPLIT + y, down), fa, fb));
                        // The curve goes on in the block next to this one.
                        let beside = match (down, x, y) {
                            (true, 0, _) => (bx - 1, *by),
                            (true, SPLIT, _) => (bx + 1, *by),
                            (false, _, 0) => (*bx, by - 1),
                            (false, _, SPLIT) => (*bx, by + 1),
                            _ => continue,
                        };
                        let fits =
                            (0..columns).contains(&beside.0) && (0..rows).contains(&beside.1);
                        if fits && lattice.block(beside).is_none() {
                            queue.push(beside);
                        }
                    }
                }
            }
        }
        lattice.cross(&edges, gaps);
    }
    whole.retain(|block| lattice.block(*block).is_none());
    (lattice, whole)
}

/// Which crossed sides of a cell belong together. The sides are given in order around it, and
/// so are the values at its corners.
fn link(crossed: [Option<u32>; 4], values: [f64; 4], out: &mut Vec<(u32, u32)>) {
    if let [Some(top), Some(right), Some(bottom), Some(left)] = crossed {
        // Two curves pass here. They touch when the saddle between them is at zero.
        let [a, b, c, d] = values;
        let saddle = (a * c - b * d) / (a + c - b - d);
        if saddle.abs() < 0.05 * values.iter().fold(0.0, |most, v| v.abs().max(most)) {
            out.extend([(top, bottom), (left, right)]);
        } else if (saddle > 0.0) == (a > 0.0) {
            out.extend([(top, right), (bottom, left)]);
        } else {
            out.extend([(top, left), (right, bottom)]);
        }
        return;
    }
    let mut present = crossed.into_iter().flatten();
    if let (Some(a), Some(b), None) = (present.next(), present.next(), present.next()) {
        out.push((a, b));
    }
}

/// Join links that share a crossing into long paths.
fn joined(links: &[(u32, u32)], count: usize, place: impl Fn(u32) -> Spot) -> Vec<Path> {
    // A crossing lies between two cells, so at most two links use it.
    let mut beside = vec![[FAR; 2]; count];
    for (i, (a, b)) in links.iter().enumerate() {
        for end in [a, b] {
            let slot = &mut beside[*end as usize];
            slot[usize::from(slot[0] != FAR)] = i as u32;
        }
    }
    let is_end = |crossing: u32| beside[crossing as usize][1] == FAR;
    let mut used = vec![false; links.len()];
    let mut out = vec![];
    // Open ends first, and then the closed loops that are left.
    let ends = (0..links.len()).filter(|i| is_end(links[*i].0) || is_end(links[*i].1));
    for start in ends.chain(0..links.len()) {
        if used[start] {
            continue;
        }
        used[start] = true;
        let (a, b) = links[start];
        let (first, mut at) = if is_end(b) { (b, a) } else { (a, b) };
        let mut path = vec![place(first), place(at)];
        while let Some(next) = beside[at as usize]
            .iter()
            .map(|i| *i as usize)
            .find(|i| *i < used.len() && !used[*i])
        {
            used[next] = true;
            at = if links[next].0 == at {
                links[next].1
            } else {
                links[next].0
            };
            path.push(place(at));
        }
        out.push(path);
    }
    out
}

fn finished(paths: Vec<Path>, view: &View) -> Vec<Path> {
    let mut out = vec![];
    for path in &paths {
        clipped(
            path,
            [-8.0, -8.0],
            [view.size[0] + 8.0, view.size[1] + 8.0],
            &mut out,
        );
    }
    for path in &mut out {
        thin(path, 0.08);
        path.iter_mut().for_each(|p| *p = view.to_plane(*p));
    }
    out
}

impl Lattice<'_> {
    fn lines(&self) -> Vec<Path> {
        let mut found = vec![];
        for ((bx, by), values) in &self.blocks {
            for y in 0..SPLIT {
                for x in 0..SPLIT {
                    let values =
                        corners((x, y)).map(|(x, y)| values[(y * (SPLIT + 1) + x) as usize]);
                    let above = values.iter().filter(|v| **v > 0.0).count();
                    if above == 0 || above == 4 {
                        continue;
                    }
                    let crossed =
                        sides((bx * SPLIT + x, by * SPLIT + y)).map(|side| self.crossing(&side));
                    link(crossed, values, &mut found);
                }
            }
        }
        let place = |i: u32| self.crossings[i as usize].unwrap_or_default();
        finished(joined(&found, self.crossings.len(), place), self.view)
    }

    fn areas(&self, whole: &[Corner]) -> Vec<Path> {
        let mut out = vec![];
        let mut row = |y0: Corner, x1: i32, y1: i32| {
            let (a, b) = (Self::spot(y0), Self::spot((x1, y1)));
            out.push(vec![a, [b[0], a[1]], b, [a[0], b[1]]]);
        };
        // Whole blocks in a row become one rectangle.
        let mut blocks = whole.to_vec();
        blocks.sort_unstable_by_key(|(x, y)| (*y, *x));
        let mut at = 0;
        while at < blocks.len() {
            let (x, y) = blocks[at];
            let mut end = at + 1;
            while end < blocks.len() && blocks[end] == (x + (end - at) as i32, y) {
                end += 1;
            }
            row(
                (x * SPLIT, y * SPLIT),
                (x + (end - at) as i32) * SPLIT,
                (y + 1) * SPLIT,
            );
            at = end;
        }
        for ((bx, by), values) in &self.blocks {
            for y in 0..SPLIT {
                let mut run = None;
                for x in 0..=SPLIT {
                    let cell = (bx * SPLIT + x, by * SPLIT + y);
                    let at = |(x, y): Corner| values[(y * (SPLIT + 1) + x) as usize] > 0.0;
                    let inside = (x < SPLIT).then(|| corners((x, y)).map(at));
                    if inside == Some([true; 4]) {
                        run.get_or_insert(cell);
                        continue;
                    }
                    if let Some(start) = run.take() {
                        let (a, b) = (Self::spot(start), Self::spot((cell.0, cell.1 + 1)));
                        out.push(vec![a, [b[0], a[1]], b, [a[0], b[1]]]);
                    }
                    let Some(inside) = inside.filter(|i| i.contains(&true)) else {
                        continue;
                    };
                    let mut polygon = vec![];
                    let (corners, sides) = (corners(cell), sides(cell));
                    for i in 0..4 {
                        if inside[i] {
                            polygon.push(Self::spot(corners[i]));
                        }
                        if inside[i] != inside[(i + 1) % 4]
                            && let Some(crossing) = self.crossing(&sides[i])
                        {
                            polygon.extend(self.crossings[crossing as usize]);
                        }
                    }
                    if polygon.len() > 2 {
                        out.push(polygon);
                    }
                }
            }
        }
        for path in &mut out {
            path.iter_mut().for_each(|p| *p = self.view.to_plane(*p));
        }
        out
    }
}

/// The curve f(x, y) = 0.
pub fn implicit(f: &Arc<Program>, view: &View) -> Vec<Path> {
    survey(f, view, false).0.lines()
}

pub struct Region {
    pub polygons: Vec<Path>,
    pub edge: Vec<Path>,
}
/// Everywhere that f(x, y) is positive.
pub fn region(f: &Arc<Program>, view: &View) -> Region {
    let (lattice, whole) = survey(f, view, true);
    Region {
        polygons: lattice.areas(&whole),
        edge: implicit(f, view),
    }
}

/// Values of a function on an even grid over the screen, with lines of equal height.
#[derive(Clone, PartialEq, Debug)]
pub struct Relief {
    pub columns: usize,
    pub rows: usize,
    pub values: Vec<f64>,
    /// The plane positions of the first value, at the top left, and of the last one.
    pub first: Spot,
    pub last: Spot,
    /// The heights between which colors change.
    pub range: (f64, f64),
    pub levels: Vec<(f64, Vec<Path>)>,
}

pub fn relief(f: &Arc<Program>, view: &View) -> Relief {
    const SPACING: f64 = 6.0;
    let (columns, rows) = (
        (view.size[0] / SPACING) as usize + 3,
        (view.size[1] / SPACING) as usize + 3,
    );
    let spot = |c: usize, r: usize| {
        [
            (c as f64 - 1.0) * SPACING - SHIFT,
            (r as f64 - 1.0) * SPACING - SHIFT,
        ]
    };
    let mut machine = Machine::new(f.clone());
    let xs: Vec<f64> = (0..columns).map(|c| view.to_plane(spot(c, 0))[0]).collect();
    let mut values = vec![0.0; columns * rows];
    for (r, row) in values.chunks_exact_mut(columns).enumerate() {
        if stopped() {
            break;
        }
        let y = vec![view.to_plane(spot(0, r))[1]; columns];
        machine.run(&[&xs, &y], &mut [row]);
    }
    let mut sorted: Vec<f64> = values.iter().copied().filter(|v| v.is_finite()).collect();
    let mut relief = Relief {
        columns,
        rows,
        values,
        first: view.to_plane(spot(0, 0)),
        last: view.to_plane(spot(columns - 1, rows - 1)),
        range: (0.0, 1.0),
        levels: vec![],
    };
    if sorted.is_empty() {
        return relief;
    }
    // A pole should not use up all the levels, so ignore the most extreme values.
    let mut share = |part: f64| {
        let at = ((sorted.len() - 1) as f64 * part) as usize;
        *sorted.select_nth_unstable_by(at, f64::total_cmp).1
    };
    relief.range = (share(0.02), share(0.98));
    let width = relief.range.1 - relief.range.0;
    let varies = width > 1e-12 * relief.range.0.abs().max(1e-300);
    if !varies {
        relief.range = (relief.range.0 - 1.0, relief.range.0 + 1.0);
        return relief;
    }
    let distance = step(width / 12.0).0;
    for height in crate::view::ticks(
        (relief.range.0 - 0.2 * width, relief.range.1 + 0.2 * width),
        distance,
    ) {
        let lines = relief.level(height, spot);
        if !lines.is_empty() {
            relief.levels.push((height, finished(lines, view)));
        }
    }
    relief
}

impl Relief {
    fn level(&self, height: f64, spot: impl Fn(usize, usize) -> Spot) -> Vec<Path> {
        let at = |(x, y): Corner| self.values[y as usize * self.columns + x as usize] - height;
        let mut numbers = Numbered::default();
        let mut places = vec![];
        let mut found = vec![];
        for r in 0..self.rows as i32 - 1 {
            for c in 0..self.columns as i32 - 1 {
                let values = corners((c, r)).map(at);
                let above = values.iter().filter(|v| **v > 0.0).count();
                if above == 0 || above == 4 || values.iter().any(|v| !v.is_finite()) {
                    continue;
                }
                let crossed = sides((c, r)).map(|side| {
                    let (a, b) = ((side.0, side.1), other_end(side));
                    let (fa, fb) = (at(a), at(b));
                    ((fa > 0.0) != (fb > 0.0)).then(|| {
                        *numbers.entry(side).or_insert_with(|| {
                            let t = fa / (fa - fb);
                            let (a, b) = (
                                spot(a.0 as usize, a.1 as usize),
                                spot(b.0 as usize, b.1 as usize),
                            );
                            places.push([a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]);
                            places.len() as u32 - 1
                        })
                    })
                });
                link(crossed, values, &mut found);
            }
        }
        joined(&found, places.len(), |i| places[i as usize])
    }

    /// How high a value is within the range, from 0 to 1.
    pub fn share(&self, value: f64) -> f64 {
        ((value - self.range.0) / (self.range.1 - self.range.0)).clamp(0.0, 1.0)
    }
}

/// Where two curves meet, given by formulas that are zero on them.
pub fn crossings(graph: &Graph, a: Id, b: Id, x: (f64, f64), y: (f64, f64)) -> Vec<(f64, f64)> {
    let width = 900.0;
    let view = View::new(
        x,
        y,
        [
            width,
            (width * (y.1 - y.0) / (x.1 - x.0)).clamp(100.0, 2_000.0),
        ],
    );
    let vars = [Var::X, Var::Y];
    let first = Arc::new(Program::new(graph, &[a], &vars));
    let mut both = Machine::new(Arc::new(Program::new(graph, &[a, b], &vars)));
    let mut second = Machine::new(Arc::new(Program::new(graph, &[b], &vars)));
    let mut found: Vec<(f64, f64)> = vec![];
    for path in implicit(&first, &view) {
        // Long straight parts may cross the other curve more than once.
        let mut fine: Path = vec![];
        for pair in path.windows(2) {
            let (p, q) = (view.to_screen(pair[0]), view.to_screen(pair[1]));
            let parts = ((p[0] - q[0]).hypot(p[1] - q[1]) / 3.0).ceil().max(1.0);
            for i in 0..parts as usize {
                let t = i as f64 / parts;
                fine.push([0, 1].map(|k| pair[0][k] + (pair[1][k] - pair[0][k]) * t));
            }
        }
        fine.extend(path.last());
        let values: Vec<f64> = fine.iter().map(|p| second.at(p)).collect();
        for i in 1..fine.len() {
            let crosses = values[i - 1] * values[i] <= 0.0;
            let touches = i + 1 < fine.len() && {
                let (a, b, c) = (values[i - 1].abs(), values[i].abs(), values[i + 1].abs());
                b <= a && b <= c
            };
            if crosses || touches {
                found.extend(meeting(&mut both, fine[i], &view));
            }
        }
    }
    let mut near = |p: (f64, f64)| {
        let round = |v: f64| (v * 1e6).round() / 1e6 + 0.0;
        let mut error = |p: (f64, f64)| {
            let mut value = [0.0; 2];
            both.point(&[p.0, p.1], &mut value);
            value[0].abs() + value[1].abs()
        };
        let simple = (round(p.0), round(p.1));
        let close = (p.0 - simple.0).abs().max((p.1 - simple.1).abs()) < 1e-7;
        if close && error(simple) <= error(p) + 1e-15 {
            simple
        } else {
            p
        }
    };
    let mut out: Vec<(f64, f64)> = vec![];
    for (px, py) in found {
        let same = |q: &(f64, f64)| {
            (q.0 - px).abs() * view.unit[0] < 0.5 && (q.1 - py).abs() * view.unit[1] < 0.5
        };
        if px >= x.0 && px <= x.1 && py >= y.0 && py <= y.1 && !out.iter().any(same) {
            out.push(near((px, py)));
        }
    }
    out.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    out
}

/// Newton's method for two equations, starting close to the solution.
fn meeting(both: &mut Machine, start: Spot, view: &View) -> Option<(f64, f64)> {
    let mut p = start;
    let mut value = [0.0; 2];
    let h = [1e-3 / view.unit[0], 1e-3 / view.unit[1]];
    let mut last = f64::INFINITY;
    for _ in 0..80 {
        both.point(&p, &mut value);
        let mut slopes = [[0.0; 2]; 2];
        for k in 0..2 {
            let (mut above, mut below) = ([0.0; 2], [0.0; 2]);
            let (mut q, mut r) = (p, p);
            q[k] += h[k];
            r[k] -= h[k];
            both.point(&q, &mut above);
            both.point(&r, &mut below);
            for i in 0..2 {
                slopes[i][k] = (above[i] - below[i]) / (2.0 * h[k]);
            }
        }
        let whole = slopes[0][0] * slopes[1][1] - slopes[0][1] * slopes[1][0];
        if whole == 0.0 || !whole.is_finite() {
            break;
        }
        let dx = (value[0] * slopes[1][1] - value[1] * slopes[0][1]) / whole;
        let dy = (value[1] * slopes[0][0] - value[0] * slopes[1][0]) / whole;
        p = [p[0] - dx, p[1] - dy];
        last = (dx * view.unit[0]).hypot(dy * view.unit[1]);
        if last < 1e-11 {
            break;
        }
    }
    let far = (p[0] - start[0]) * view.unit[0];
    let away = far.hypot((p[1] - start[1]) * view.unit[1]);
    (last < 1e-4 && away < 40.0).then_some((p[0], p[1]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sheet::{Object, evaluate};

    fn object(text: &str) -> Object {
        let line = evaluate(
            &[text.into()],
            [(-10.0, 10.0), (-6.0, 6.0), (-5.0, 5.0)],
            false,
        )
        .remove(0);
        assert_eq!(line.problem, None, "{text}");
        line.objects[0].clone()
    }
    fn view() -> View {
        View::new((-10.0, 10.0), (-6.0, 6.0), [1000.0, 600.0])
    }
    fn curves(text: &str) -> Vec<Path> {
        match object(text) {
            Object::Implicit(f) => implicit(&f, &view()),
            other => panic!("{other:?}"),
        }
    }
    fn area(polygons: &[Path]) -> f64 {
        let one = |p: &Path| {
            (0..p.len())
                .map(|i| (p[i], p[(i + 1) % p.len()]))
                .map(|(a, b)| a[0] * b[1] - a[1] * b[0])
                .sum::<f64>()
        };
        polygons.iter().map(one).sum::<f64>().abs() / 2.0
    }

    #[test]
    fn closed_curves_are_one_exact_loop() {
        let circle = curves("x^2 + y^2 = 9");
        assert_eq!(circle.len(), 1);
        let path = &circle[0];
        assert_eq!(path[0], path[path.len() - 1]);
        assert!(path.iter().all(|p| (p[0].hypot(p[1]) - 3.0).abs() < 1e-3));
        assert!(path.len() < 400, "{}", path.len());
        assert_eq!(curves("x^2 - y^2 = 1").len(), 2);
        // Curves that cross go straight through each other.
        let cross = curves("(x - 1)(y + 1) = 0");
        assert_eq!(cross.len(), 2);
        let long = |path: &Path, axis: usize| (path[0][axis] - path[path.len() - 1][axis]).abs();
        assert!(
            cross.iter().any(|p| long(p, 0) > 19.0) && cross.iter().any(|p| long(p, 1) > 11.0),
            "{cross:?}"
        );
        // Small loops are found as well.
        assert_eq!(curves("(x - 3)^2 + (y - 2)^2 = 0.01").len(), 1);
    }

    #[test]
    fn poles_are_not_part_of_a_curve() {
        for path in curves("y^2 = 1/x + x") {
            for p in path {
                let (value, slope) = (
                    p[1] * p[1] - 1.0 / p[0] - p[0],
                    [1.0 / (p[0] * p[0]) - 1.0, 2.0 * p[1]],
                );
                let pixels = value.abs() / slope[0].hypot(slope[1]) * view().unit[0];
                assert!(pixels < 0.3, "{p:?} is {pixels} pixels off");
            }
        }
    }

    #[test]
    fn regions_have_the_right_size() {
        for (text, wanted) in [
            ("x^2 + y^2 < 9", 9.0 * std::f64::consts::PI),
            ("|x| + |y| <= 2", 8.0),
            ("0 < x < 2 and 1 < y < 4", 6.0),
            ("y < sqrt(x) and y > 0 and x < 4", 16.0 / 3.0),
        ] {
            let Object::Region { f, .. } = object(text) else {
                panic!("{text}")
            };
            let found = area(&region(&f, &view()).polygons);
            assert!(
                (found - wanted).abs() < 0.03 * wanted,
                "{text}: {found} is not {wanted}"
            );
        }
    }

    #[test]
    fn heights_are_even_steps_and_ignore_poles() {
        let Object::Surface(f) = object("x^2 + y^2") else {
            panic!()
        };
        let relief = relief(&f, &view());
        assert!(
            (6..=20).contains(&relief.levels.len()),
            "{}",
            relief.levels.len()
        );
        for (height, paths) in &relief.levels {
            for p in paths.iter().flatten() {
                assert!((p[0] * p[0] + p[1] * p[1] - height).abs() < 0.5);
            }
        }
        let Object::Surface(f) = object("1/(x^2 + y^2)") else {
            panic!()
        };
        assert!(super::relief(&f, &view()).range.1 < 10.0);
    }

    #[test]
    fn curves_meet_where_both_equations_hold() {
        let meet = |a: &str, b: &str| {
            let text = format!("intersect({a}, {b})");
            let line =
                evaluate(&[text], [(-10.0, 10.0), (-6.0, 6.0), (-5.0, 5.0)], false).remove(0);
            assert_eq!(line.problem, None);
            crate::write::plain(&line.shown.unwrap())
        };
        assert_eq!(meet("x^2 + y^2 = 25", "y = x + 1"), "{(-4, -3), (3, 4)}");
        assert_eq!(meet("x^2 + y^2 = 4", "x^2 - y^2 = 4"), "{(-2, 0), (2, 0)}");
        assert_eq!(meet("circle((0, 0), 2)", "circle((4, 0), 2)"), "{(2, 0)}");
    }

    #[test]
    fn a_full_screen_is_ready_within_a_frame() {
        let view = View::new((-10.0, 10.0), (-6.0, 6.0), [1920.0, 1152.0]);
        let Object::Implicit(f) = object("sin(x y) = cos(x) + y/3") else {
            panic!()
        };
        let start = std::time::Instant::now();
        let count = 5;
        for _ in 0..count {
            implicit(&f, &view);
        }
        let time = start.elapsed() / count;
        eprintln!("implicit curve on a full screen: {time:?}");
        assert!(time.as_millis() < 200, "{time:?}");
    }
}
