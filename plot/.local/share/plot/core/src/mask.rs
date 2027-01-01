//! Draws lines into masks, much faster than a library for all kinds of shapes.
use crate::{
    sample::Path,
    view::{Spot, clipped},
};
use std::ops::Range;

/// Rows of a mask. Something this small is painted within the processor's cache and in memory
/// that is used again right away, which takes half as long as painting it at once.
const ROWS: usize = 16;
/// Pixels that are drawn at once.
const LANES: usize = 8;

/// How much of each pixel something covers, row by row, from 0 to 255.
pub struct Mask {
    /// The column and the row of the picture where it begins.
    pub x: usize,
    pub y: usize,
    /// A multiple of `LANES`.
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<u8>,
}

/// Lines with round corners and ends, as far as they are inside a picture. Where they cross,
/// they are not darker.
pub fn lines(paths: &[Path], width: f64, [columns, rows]: [usize; 2]) -> Vec<Mask> {
    let half = 0.5 * width;
    // Smooth edges reach half a pixel further.
    let reach = half + 0.5;
    let size = [columns as f64, rows as f64];
    let mut seen = vec![];
    for path in paths {
        clipped(path, [-reach; 2], size.map(|v| v + reach), &mut seen);
    }
    let mut strips: Vec<Vec<Part>> = vec![];
    strips.resize_with(rows.div_ceil(ROWS), Vec::new);
    for pair in seen.iter().flat_map(|path| path.windows(2)) {
        let part = Part::new(pair[0], pair[1], reach as f32);
        let rows = within(part.low[1], part.high[1], 0..rows);
        let touched = rows.start / ROWS..rows.end.div_ceil(ROWS);
        strips[touched].iter_mut().for_each(|s| s.push(part));
    }
    let strips = strips.iter().enumerate().filter_map(|(strip, parts)| {
        let y = strip * ROWS;
        let height = ROWS.min(rows - y);
        // Straight lines are at the side of a strip where they enter it or leave it.
        let ends = |part: &Part| [y, y + height].map(|y| part.columns(y as f32));
        let ends: Vec<(f32, f32)> = parts.iter().flat_map(ends).collect();
        let left = ends.iter().map(|e| e.0).fold(f32::INFINITY, f32::min);
        let right = ends.iter().map(|e| e.1).fold(0.0, f32::max);
        let covered = within(left, right, 0..columns);
        let width = covered.len().next_multiple_of(LANES);
        let mut mask = Mask {
            x: covered.start,
            y,
            width,
            height,
            pixels: vec![0; width * height],
        };
        if width > 0 {
            for part in parts {
                mask.draw(part, half as f32);
            }
        }
        (width > 0).then_some(mask)
    });
    strips.collect()
}

/// The pixels whose middle is between two positions.
fn within(low: f32, high: f32, all: Range<usize>) -> Range<usize> {
    let [low, high] = [low, high].map(|v| ((v + 0.5).max(0.0) as usize).clamp(all.start, all.end));
    low..high
}

/// A straight part of a line.
#[derive(Clone, Copy)]
struct Part {
    from: [f32; 2],
    by: [f32; 2],
    /// The area that it may cover.
    low: [f32; 2],
    high: [f32; 2],
    /// How far it moves to the right with each row, and how far it reaches there.
    lean: f32,
    aside: f32,
}
impl Part {
    fn new(from: Spot, to: Spot, reach: f32) -> Self {
        let [from, to] = [from, to].map(|p| p.map(|v| v as f32));
        let by = [to[0] - from[0], to[1] - from[1]];
        Self {
            from,
            by,
            low: [0, 1].map(|k| from[k].min(to[k]) - reach),
            high: [0, 1].map(|k| from[k].max(to[k]) + reach),
            lean: by[0] / by[1],
            aside: reach * by[0].hypot(by[1]) / by[1].abs(),
        }
    }
    /// What it may cover of a row. Level lines have no lean, but then the area is the limit.
    fn columns(&self, y: f32) -> (f32, f32) {
        let middle = self.from[0] + (y - self.from[1]) * self.lean;
        (
            self.low[0].max(middle - self.aside),
            self.high[0].min(middle + self.aside),
        )
    }
}

impl Mask {
    fn draw(&mut self, part: &Part, half: f32) {
        let Part { from, by, .. } = *part;
        let square = by[0] * by[0] + by[1] * by[1];
        let scale = if square > 0.0 { 1.0 / square } else { 0.0 };
        for row in within(part.low[1], part.high[1], self.y..self.y + self.height) {
            let y = row as f32 + 0.5;
            let (left, right) = part.columns(y);
            let start = (row - self.y) * self.width;
            let down = y - from[1];
            for column in within(left, right, self.x..self.x + self.width).step_by(LANES) {
                let first = (column - self.x).min(self.width - LANES);
                let across = (self.x + first) as f32 + 0.5 - from[0];
                let mut covered = [0; LANES];
                for (i, covered) in covered.iter_mut().enumerate() {
                    let across = across + i as f32;
                    let share = ((across * by[0] + down * by[1]) * scale).clamp(0.0, 1.0);
                    let (x, y) = (across - share * by[0], down - share * by[1]);
                    let away = (x * x + y * y).sqrt();
                    let part = (away + 0.5).min(half) - (away - 0.5).max(-half);
                    *covered = (part.max(0.0) * 255.0 + 0.5) as i32;
                }
                let pixels = &mut self.pixels[start + first..][..LANES];
                for (pixel, covered) in pixels.iter_mut().zip(covered) {
                    *pixel = (*pixel).max(covered as u8);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The whole picture as shares from 0 to 1.
    fn picture(paths: &[Path], width: f64, size: [usize; 2]) -> Vec<Vec<f64>> {
        let mut all = vec![vec![0.0; size[0]]; size[1]];
        for mask in lines(paths, width, size) {
            for (i, pixel) in mask.pixels.iter().enumerate() {
                let (x, y) = (mask.x + i % mask.width, mask.y + i / mask.width);
                if x < size[0] {
                    all[y][x] = f64::from(*pixel) / 255.0;
                }
            }
        }
        all
    }

    #[test]
    fn lines_cover_as_much_as_they_are_wide() {
        let sharp = picture(&[vec![[2.0, 3.5], [8.0, 3.5]]], 1.0, [20, 10]);
        for (y, row) in sharp.iter().enumerate() {
            let on = if y == 3 { 1.0 } else { 0.0 };
            assert!(row[2..8].iter().all(|v| *v == on), "{row:?}");
        }
        let long = [[10.3, 9.6], [190.0, 131.0]];
        for (width, path) in [
            (0.5, vec![[10.3, 9.6], [195.0, 11.0]]),
            (1.8, vec![[10.3, 9.6], [190.0, 180.0]]),
            (3.0, vec![[12.0, 190.0], [10.3, 9.6]]),
            (1.8, long.to_vec()),
        ] {
            let all = picture(std::slice::from_ref(&path), width, [200, 200]);
            let sum: f64 = all.iter().flatten().sum();
            let [a, b] = [path[0], path[1]];
            let length = f64::hypot(b[0] - a[0], b[1] - a[1]);
            let area = length * width + 0.25 * std::f64::consts::PI * width * width;
            assert!(
                (sum - area).abs() < 0.02 * area,
                "{path:?}: {sum} of {area}"
            );
        }
        // Corners change nothing on a straight line, nor does a second line on top.
        let at = |t: f64| [0, 1].map(|k| long[0][k] + (long[1][k] - long[0][k]) * t);
        let parts = (0..=9).map(|i| at(f64::from(i) / 9.0)).collect();
        let (one, many) = (
            picture(&[long.to_vec()], 2.0, [200, 200]),
            picture(&[parts, long.to_vec()], 2.0, [200, 200]),
        );
        for (a, b) in one.iter().flatten().zip(many.iter().flatten()) {
            assert!((a - b).abs() < 0.02, "{a} is not {b}");
        }
    }

    #[test]
    fn lines_may_begin_and_end_anywhere() {
        let size = [50, 140];
        assert!(lines(&[], 2.0, size).is_empty());
        assert!(lines(&[vec![[5.0, 5.0]]], 2.0, size).is_empty());
        assert!(lines(&[vec![[-90.0, 5.0], [-20.0, 9.0]]], 2.0, size).is_empty());
        // A line without length is a dot.
        let dot = lines(&[vec![[5.5, 5.5], [5.5, 5.5]]], 4.0, size);
        assert_eq!((dot.len(), dot[0].x, dot[0].width), (1, 3, 8));
        let dot = picture(&[vec![[5.5, 5.5], [5.5, 5.5]]], 4.0, size);
        assert_eq!((dot[5][5], dot[3][3], dot[8][5]), (1.0, 0.0, 0.0));
        let far = picture(&[vec![[-1e6, -1e6], [1e6, 1e6]]], 2.0, size);
        assert!((0..50).all(|i| far[i][i] == 1.0));
        assert!(far[60].iter().all(|v| *v == 0.0));
        // Masks are only as wide as what is in them.
        let steep = lines(&[vec![[10.0, 0.0], [40.0, 140.0]]], 2.0, size);
        assert_eq!(steep.len(), size[1].div_ceil(ROWS));
        assert!(steep.iter().all(|m| m.width <= 16), "{}", steep[0].width);
    }
}
