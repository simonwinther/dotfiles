//! The plane with its grid, its axes and everything that is drawn on it.
use crate::{
    paint::{Brush, Rect, Style, Text, ink},
    theme::{Palette, Rgb, blend},
    typeset::Math,
};
use gtk::{cairo, pango};
use plot_core::{
    field::Relief,
    format,
    marks::Mark,
    sample::Path,
    view::{Spot, View, ticks},
};
use std::f64::consts::{FRAC_PI_2, PI, TAU};

/// Least distance between two numbers along an axis.
pub const SPACING: f64 = 78.0;
pub const CURVE: f64 = 2.3;
const POINT: f64 = 4.8;

pub struct Plane<'a> {
    pub brush: Brush<'a>,
    pub context: &'a pango::Context,
    pub palette: &'a Palette,
    pub view: &'a View,
    /// Device pixels per pixel, which keeps thin lines sharp.
    pub density: f64,
    /// The part that no panel covers.
    pub room: Rect,
    /// Count the horizontal axis in parts of π.
    pub pi: bool,
}

/// How a line of the sheet looks on the graph.
#[derive(Clone, Copy)]
pub struct Tone {
    pub color: Rgb,
    /// The line is selected or under the pointer.
    pub strong: bool,
}

/// Text that stays readable on top of grid lines.
pub fn caption(brush: Brush, palette: &Palette, text: &Text, x: f64, baseline: f64, alpha: f64) {
    let area = Rect::new(x, baseline - text.baseline, text.width, text.height);
    let colors = [palette.background, palette.ink];
    let shows = format!("{} {alpha} {colors:?}", text.shows());
    brush.stamp(&shows, area.grown(3.0), |cr| {
        cr.set_line_join(cairo::LineJoin::Round);
        for (width, alpha) in [(5.0, 0.35), (2.5, 0.5)] {
            text.trace(cr, x, baseline);
            cr.set_line_width(width);
            ink(cr, palette.background, alpha);
            let _ = cr.stroke();
        }
        ink(cr, palette.ink, alpha);
        text.at(cr, x, baseline);
    });
}

/// A number along an axis, without digits that only come from rounding.
pub fn tick(value: f64, step: f64) -> String {
    format::number(format::rounded(value, step * 1.000_001), 12)
}

impl Plane<'_> {
    fn screen(&self, p: Spot) -> Spot {
        // Cairo cannot draw positions that are very far away.
        self.view.to_screen(p).map(|v| v.clamp(-1e6, 1e6))
    }
    /// The middle of the device pixel at a position.
    fn sharp(&self, v: f64) -> f64 {
        ((v * self.density).floor() + 0.5) / self.density
    }

    fn step(&self, axis: usize) -> (f64, u32) {
        if self.pi && axis == 0 {
            let (step, parts) = plot_core::view::step(SPACING / self.view.unit[0] / PI);
            // Halves and quarters of π instead of tenths.
            let step = [0.125, 0.25, 0.5, 1.0]
                .into_iter()
                .find(|s| *s >= step * 0.999)
                .unwrap_or(step);
            return (step * PI, if step <= 1.0 { 4 } else { parts });
        }
        self.view.step(axis, SPACING)
    }

    /// `bare` tells that there is nothing below the lines.
    pub fn grid(&self, bare: bool) {
        let (cr, palette, view) = (self.brush.cr, self.palette, self.view);
        let [width, height] = view.size;
        cr.set_line_cap(cairo::LineCap::Butt);
        cr.set_line_width(1.0 / self.density);
        for (part, alpha, shade) in [(true, 0.045, 0.045), (false, 0.105, 0.145)] {
            for axis in 0..2 {
                let (step, parts) = self.step(axis);
                let step = if part { step / f64::from(parts) } else { step };
                for value in ticks(view.range(axis), step) {
                    if axis == 0 {
                        let x = self.sharp(self.screen([value, 0.0])[0]);
                        cr.move_to(x, 0.0);
                        cr.line_to(x, height);
                    } else {
                        let y = self.sharp(self.screen([0.0, value])[1]);
                        cr.move_to(0.0, y);
                        cr.line_to(width, y);
                    }
                }
                if bare {
                    // Opaque lines may cross, so that nobody has to find out where they do.
                    let color = blend(palette.background, palette.ink, shade);
                    self.brush.stroke(color, 1.0);
                }
            }
            if !bare {
                self.brush.stroke(palette.ink, alpha);
            }
        }
    }

    /// The axes with their numbers, which stay in sight when the axes do not.
    pub fn axes(&self) {
        let (brush, palette, view, room) = (self.brush, self.palette, self.view, self.room);
        let cr = brush.cr;
        let origin = self.screen([0.0, 0.0]);
        let [width, height] = view.size;
        cr.set_line_width(1.3);
        let (x, y) = (self.sharp(origin[0]), self.sharp(origin[1]));
        if (0.0..=width).contains(&x) {
            cr.move_to(x, 0.0);
            cr.line_to(x, height);
        }
        if (0.0..=height).contains(&y) {
            cr.move_to(0.0, y);
            cr.line_to(width, y);
        }
        brush.stroke(palette.ink, 0.5);

        let style = Style::new(10.5);
        let write = |text: &str| Text::new(self.context, text, style);
        let faint = |inside: bool| if inside { 0.66 } else { 0.5 };
        // Numbers below the horizontal axis.
        let (low, high) = (room.y + 14.0, room.bottom() - 8.0);
        let baseline = (origin[1] + 15.0).min(high).max(low);
        let inside = baseline == origin[1] + 15.0;
        let step = self.step(0).0;
        for value in ticks(view.range(0), step) {
            let at = self.screen([value, 0.0])[0];
            if value.abs() < 0.5 * step || at < room.x + 12.0 || at > room.right() - 12.0 {
                continue;
            }
            let exact = format::exact(value).filter(|_| self.pi);
            let text = write(&exact.map_or_else(|| tick(value, step), |e| e.to_string()));
            caption(
                brush,
                palette,
                &text,
                at - text.width / 2.0,
                baseline,
                faint(inside),
            );
        }
        // Numbers left of the vertical axis.
        let step = self.step(1).0;
        let texts: Vec<(f64, Text)> = ticks(view.range(1), step)
            .filter(|v| v.abs() >= 0.5 * step)
            .map(|v| (self.screen([0.0, v])[1], write(&tick(v, step))))
            .filter(|(y, _)| (room.y + 10.0..room.bottom() - 22.0).contains(y))
            .collect();
        let widest = texts.iter().map(|(_, t)| t.width).fold(0.0, f64::max);
        let right = (origin[0] - 7.0)
            .min(room.right() - 8.0)
            .max(room.x + 8.0 + widest);
        let inside = right == origin[0] - 7.0;
        for (y, text) in &texts {
            let baseline = y - text.height / 2.0 + text.baseline;
            caption(
                brush,
                palette,
                text,
                right - text.width,
                baseline,
                faint(inside),
            );
        }
        let zero = write("0");
        let corner = [origin[0] - 7.0 - zero.width, origin[1] + 15.0];
        if room.contains(corner[0], corner[1]) {
            caption(brush, palette, &zero, corner[0], corner[1], 0.66);
        }
    }

    fn trace(&self, paths: &[Path], close: bool) {
        let cr = self.brush.cr;
        for path in paths {
            for (i, p) in path.iter().enumerate() {
                let [x, y] = self.screen(*p);
                if i == 0 {
                    cr.move_to(x, y)
                } else {
                    cr.line_to(x, y)
                }
            }
            if close {
                cr.close_path();
            }
        }
    }

    pub fn mark(&self, mark: &Mark, tone: Tone) {
        let (brush, cr) = (self.brush, self.brush.cr);
        let Tone { color, strong } = tone;
        match mark {
            Mark::Relief(relief) => self.relief(relief, tone),
            Mark::Fill { polygons, alpha } => {
                self.trace(polygons, true);
                let more = if strong { 1.35 } else { 1.0 };
                brush.fill(color, (alpha * more).min(1.0));
            }
            Mark::Stroke {
                paths,
                width,
                alpha,
                dashed,
            } => {
                let width = width * if strong { CURVE + 0.9 } else { CURVE };
                if paths.len() > 30 && !dashed {
                    let on_screen = |path: &Path| path.iter().map(|p| self.screen(*p)).collect();
                    let paths = paths.iter().map(on_screen).collect();
                    return brush.lines(paths, width, color, *alpha);
                }
                self.trace(paths, false);
                cr.set_line_width(width);
                cr.set_line_join(cairo::LineJoin::Round);
                if *dashed {
                    cr.set_line_cap(cairo::LineCap::Butt);
                    cr.set_dash(&[6.0, 5.0], 0.0);
                } else {
                    cr.set_line_cap(cairo::LineCap::Round);
                }
                brush.stroke(color, *alpha);
                cr.set_dash(&[], 0.0);
            }
            Mark::Dots(spots) => {
                let radius = if strong { POINT + 1.2 } else { POINT };
                for spot in spots {
                    let [x, y] = self.screen(*spot);
                    self.dot(x, y, radius, color);
                }
            }
            Mark::Arrow { from, to, alpha } => {
                self.arrow(*from, *to, if strong { CURVE + 1.1 } else { CURVE + 0.4 });
                brush.fill(color, *alpha);
            }
            Mark::Arrows(all) => {
                // One shape for all that look alike, because there may be thousands.
                const SHADES: f64 = 12.0;
                let shade = |alpha: f64| (alpha * SHADES).round();
                let mut all: Vec<_> = all.iter().collect();
                all.sort_by(|a, b| a.2.total_cmp(&b.2));
                for alike in all.chunk_by(|a, b| shade(a.2) == shade(b.2)) {
                    for (from, to, _) in alike {
                        self.arrow(*from, *to, if strong { 1.8 } else { 1.4 });
                    }
                    brush.fill(color, shade(alike[0].2) / SHADES);
                }
            }
            Mark::Arc { at, from, to } => self.arc(*at, *from, *to, tone),
            Mark::Grid(lines) => {
                cr.set_line_width(1.0);
                cr.set_line_cap(cairo::LineCap::Butt);
                // Lines that never meet are much faster to draw together than lines that cross.
                let along = |line: &Path| {
                    let (a, b) = (line[0], line[line.len() - 1]);
                    [b[0] - a[0], b[1] - a[1]]
                };
                let parallel = |a: &Path, b: &Path| {
                    let (a, b) = (along(a), along(b));
                    let turn = a[0] * b[1] - a[1] * b[0];
                    turn.abs() < 1e-6 * a[0].hypot(a[1]) * b[0].hypot(b[1])
                };
                for family in lines.chunk_by(parallel) {
                    self.trace(family, false);
                    brush.stroke(color, 0.42);
                }
            }
        }
    }

    /// A point with a thin border, so that it stands out from the curve below it.
    fn dot(&self, x: f64, y: f64, radius: f64, color: Rgb) {
        let brush = self.brush;
        brush.cr.arc(x, y, radius + 2.0, 0.0, TAU);
        brush.fill(self.palette.background, 1.0);
        brush.cr.arc(x, y, radius, 0.0, TAU);
        brush.fill(color, 1.0);
    }

    /// Trace an arrow, whose head keeps its size and only shrinks when there is no room for it.
    fn arrow(&self, from: Spot, to: Spot, width: f64) {
        let (from, to) = (self.screen(from), self.screen(to));
        let (dx, dy) = (to[0] - from[0], to[1] - from[1]);
        let length = dx.hypot(dy);
        if length.is_nan() || length <= 0.3 {
            return;
        }
        let head = (3.6 + 3.1 * width).min(0.75 * length);
        let (wing, half) = (0.42 * head, 0.5 * width.min(0.5 * length));
        // The back of the head is a notch, where the shaft begins.
        let back = length - head * (0.8 + 0.2 * half / wing);
        let (ux, uy) = (dx / length, dy / length);
        let cr = self.brush.cr;
        // Along the arrow, and to its side.
        let line_to = |along: f64, aside: f64| {
            cr.line_to(
                from[0] + ux * along - uy * aside,
                from[1] + uy * along + ux * aside,
            )
        };
        let toward = dy.atan2(dx);
        cr.new_sub_path();
        cr.arc(
            from[0],
            from[1],
            half,
            toward + FRAC_PI_2,
            toward - FRAC_PI_2,
        );
        line_to(back, -half);
        line_to(length - head, -wing);
        line_to(length, 0.0);
        line_to(length - head, wing);
        line_to(back, half);
        cr.close_path();
    }

    fn arc(&self, at: Spot, from: f64, to: f64, tone: Tone) {
        const RADIUS: f64 = 26.0;
        let (brush, cr) = (self.brush, self.brush.cr);
        let [x, y] = self.screen(at);
        // Different scales of the axes change how wide an angle looks.
        let look = |angle: f64| {
            let turned = (-angle.sin() * self.view.unit[1]).atan2(angle.cos() * self.view.unit[0]);
            // Keep whole turns, which atan2 drops.
            turned - TAU * ((turned + angle) / TAU).round()
        };
        let (start, end) = (look(from), look(to));
        cr.move_to(x, y);
        cr.arc_negative(x, y, RADIUS, start, end);
        cr.close_path();
        brush.fill(tone.color, 0.22);
        cr.arc_negative(x, y, RADIUS, start, end);
        cr.set_line_width(if tone.strong { 2.4 } else { 1.8 });
        brush.stroke(tone.color, 1.0);
    }

    fn relief(&self, relief: &Relief, tone: Tone) {
        let (first, last) = (self.screen(relief.first), self.screen(relief.last));
        if last[0] - first[0] < 1.0 || last[1] - first[1] < 1.0 {
            // An older picture in a view that is much wider by now.
            return;
        }
        let (columns, rows) = (relief.columns, relief.rows);
        let mut pixels = Vec::with_capacity(columns * rows * 4);
        for value in &relief.values {
            // Higher places are more opaque, with one hue throughout.
            let alpha = if value.is_finite() {
                0.04 + 0.62 * relief.share(*value)
            } else {
                0.0
            };
            let part = |v: f64| (v * alpha * 255.0).round() as u32;
            let [r, g, b] = tone.color.map(part);
            pixels.extend((((alpha * 255.0) as u32) << 24 | r << 16 | g << 8 | b).to_ne_bytes());
        }
        let Ok(image) = cairo::ImageSurface::create_for_data(
            pixels,
            cairo::Format::ARgb32,
            columns as i32,
            rows as i32,
            columns as i32 * 4,
        ) else {
            return;
        };
        let (width, height) = (last[0] - first[0], last[1] - first[1]);
        let cell = [width / (columns - 1) as f64, height / (rows - 1) as f64];
        let area = Rect::new(first[0], first[1], width, height).grown(cell[0].max(cell[1]));
        self.brush.within(area, |cr| {
            let _ = cr.save();
            cr.translate(first[0], first[1]);
            cr.scale(cell[0], cell[1]);
            // Values belong to positions, so they sit in the middle of their pixels.
            if cr.set_source_surface(&image, -0.5, -0.5).is_ok() {
                cr.source().set_filter(cairo::Filter::Bilinear);
                let _ = cr.paint();
            }
            let _ = cr.restore();
        });
        let cr = self.brush.cr;
        cr.set_line_width(if tone.strong { 1.6 } else { 1.1 });
        cr.set_line_join(cairo::LineJoin::Round);
        for (_, paths) in &relief.levels {
            self.trace(paths, false);
            self.brush.stroke(tone.color, 0.75);
        }
    }

    /// The name of a point or vector, beside it.
    pub fn name(&self, mark: &Mark, text: &Math) {
        let (from, at) = match mark {
            Mark::Dots(spots) if spots.len() == 1 => (None, spots[0]),
            Mark::Arrow { from, to, .. } => (Some(self.screen(*from)), *to),
            _ => return,
        };
        name(self.brush, self.palette, text, from, self.screen(at));
    }
}

/// Where a name belongs next to a point, or past the tip of an arrow.
pub fn beside(name: &Math, from: Option<Spot>, at: Spot) -> Rect {
    let toward = match from {
        Some(from) => {
            let length = (at[0] - from[0]).hypot(at[1] - from[1]).max(1e-9);
            [(at[0] - from[0]) / length, (at[1] - from[1]) / length]
        }
        None => [0.72, -0.72],
    };
    let away = 9.0 + 0.5 * (toward[0].abs() * name.width + toward[1].abs() * 0.7 * name.height());
    let (x, y) = (at[0] + toward[0] * away, at[1] + toward[1] * away);
    Rect::new(
        x - name.width / 2.0,
        y - 0.64 * name.above,
        name.width,
        name.height(),
    )
}
pub fn name(brush: Brush, palette: &Palette, name: &Math, from: Option<Spot>, at: Spot) {
    let area = beside(name, from, at);
    brush.within(area.grown(4.0), |cr| {
        ink(cr, palette.ink, 0.92);
        name.draw(cr, area.x, area.y + name.above);
    });
}
