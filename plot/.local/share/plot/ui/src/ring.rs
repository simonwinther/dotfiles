//! Actions around the pointer, in the shape of the desktop's ring.
use crate::{
    actions::{Act, Entry, Icon, Menu, Sign},
    icons,
    motion::{Eased, GLIDE, ease},
    paint::{self, Rect, Style, Text, ink},
    theme::{Palette, Rgb, blend},
    typeset::{Math, Setter},
};
use gtk::{cairo, pango};
use plot_core::{syntax, view::Spot};
use std::f64::consts::{PI, TAU};

/// The hub's share of the radius.
const HUB: f64 = 0.39;
const RADIUS: f64 = 188.0;
const GAP: f64 = 5.0;
const CORNER: f64 = 11.0;
const LIFT: f64 = 6.0;
const ICON: f64 = 27.0;
/// Room for the shadow and for sectors that grow.
const MARGIN: f64 = 40.0;
/// How far outside the ring its sectors still react.
const REACH: f64 = 30.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Sector(usize),
    Center,
    Outside,
}

struct Face {
    icon: Option<Math>,
    label: Text,
    status: Option<Text>,
    number: Text,
    light: Eased,
}

pub struct Ring {
    /// The way to the visible menu, which is the last.
    menus: Vec<Menu>,
    faces: Vec<Face>,
    title: Math,
    pub center: Spot,
    radius: f64,
    pub selected: Option<usize>,
    opening: f64,
}

/// The middle angle of a sector. The first is at the top and the rest follow clockwise.
fn middle(index: usize, count: usize) -> f64 {
    index as f64 * TAU / count as f64 - PI / 2.0
}

impl Ring {
    pub fn new(context: &pango::Context, menu: Menu, at: Spot, room: Rect) -> Self {
        let radius = RADIUS
            .min(room.width / 2.0 - 20.0)
            .min(room.height / 2.0 - 20.0)
            .max(110.0);
        let mut ring = Self {
            menus: vec![],
            faces: vec![],
            title: Math::default(),
            center: at,
            radius,
            selected: None,
            opening: 0.0,
        };
        ring.stay(room);
        ring.open(context, menu);
        ring
    }

    pub fn open(&mut self, context: &pango::Context, menu: Menu) {
        self.menus.push(menu);
        self.arrange(context);
    }
    /// Return to the menu before. Returns false at the first one.
    pub fn back(&mut self, context: &pango::Context) -> bool {
        if self.menus.len() < 2 {
            return false;
        }
        self.menus.pop();
        self.arrange(context);
        true
    }
    /// Show the visible menu with new states.
    pub fn refresh(&mut self, context: &pango::Context, menu: Menu) {
        let (selected, opening) = (self.selected, self.opening);
        self.menus.pop();
        self.open(context, menu);
        (self.selected, self.opening) = (selected, opening);
    }

    fn arrange(&mut self, context: &pango::Context) {
        self.selected = None;
        self.opening = 0.35;
        let Some(menu) = self.menus.last() else {
            return;
        };
        let setter = Setter { context, digits: 6 };
        let step = TAU / menu.entries.len().max(1) as f64;
        let across = self.radius * (1.0 + HUB) / 2.0;
        // As wide as the sector is where the label sits.
        let width = if step < PI {
            2.0 * across * (step / 2.0).sin() - GAP - 10.0
        } else {
            120.0
        };
        let fitting = |text: &str, style: fn(f64) -> Style, size: f64| {
            let sizes = [size, size * 0.93, size * 0.86];
            let fits = sizes
                .into_iter()
                .map(|s| Text::new(context, text, style(s)))
                .find(|t| t.width <= width);
            fits.unwrap_or_else(|| Text::within(context, text, style(size * 0.86), width))
        };
        self.faces = menu
            .entries
            .iter()
            .enumerate()
            .map(|(i, entry)| Face {
                icon: match entry.icon {
                    Icon::Formula(text) => typeset(&setter, text, 19.0),
                    Icon::Letters(text) => Some(setter.letters(text, 19.0)),
                    _ => None,
                },
                label: fitting(&entry.label, Style::semibold, 13.0),
                status: (!entry.status.is_empty())
                    .then(|| fitting(&entry.status, Style::new, 11.0)),
                number: Text::new(context, &(i + 1).to_string(), Style::semibold(10.5)),
                light: Eased::default(),
            })
            .collect();
        self.title = typeset(&setter, &menu.title, 16.0)
            .unwrap_or_else(|| setter.letters(&menu.title, 14.0));
    }

    /// Stay completely visible.
    pub fn stay(&mut self, room: Rect) {
        let reach = self.radius + LIFT + 8.0;
        let [x, y] = self.center;
        self.center = [
            x.clamp(room.x + reach, (room.right() - reach).max(room.x + reach)),
            y.clamp(room.y + reach, (room.bottom() - reach).max(room.y + reach)),
        ];
    }

    pub fn is_root(&self) -> bool {
        self.menus.len() < 2
    }
    pub fn entries(&self) -> &[Entry] {
        self.menus.last().map_or(&[], |m| &m.entries)
    }

    pub fn part(&self, at: Spot) -> Part {
        let (x, y) = (at[0] - self.center[0], at[1] - self.center[1]);
        let (distance, count) = (x.hypot(y), self.faces.len());
        if distance < self.radius * HUB {
            Part::Center
        } else if distance > self.radius + REACH || count == 0 {
            Part::Outside
        } else {
            let step = TAU / count as f64;
            let angle = (y.atan2(x) + PI / 2.0 + step / 2.0).rem_euclid(TAU);
            Part::Sector(((angle / step) as usize).min(count - 1))
        }
    }

    pub fn select(&mut self, index: Option<usize>) {
        self.selected = index.filter(|i| *i < self.faces.len());
        for (i, face) in self.faces.iter_mut().enumerate() {
            face.light.target = f64::from(self.selected == Some(i));
        }
    }
    /// Select the sector in a direction, or a neighbor that is closer to it.
    pub fn turn(&mut self, x: f64, y: f64) {
        let count = self.faces.len();
        let wanted = y.atan2(x);
        let distance = |i: usize| ((middle(i, count) - wanted + PI).rem_euclid(TAU) - PI).abs();
        let candidates = match self.selected {
            None => (0..count).collect(),
            Some(i) => vec![i, (i + 1) % count, (i + count - 1) % count],
        };
        self.select(
            candidates
                .into_iter()
                .min_by(|a, b| distance(*a).total_cmp(&distance(*b))),
        );
    }
    pub fn next(&mut self, forward: bool) {
        let count = self.faces.len();
        let step = if forward { 1 } else { count - 1 };
        self.select(Some(self.selected.map_or(0, |i| (i + step) % count)));
    }

    /// Go on for some seconds. Returns false at rest.
    pub fn advance(&mut self, elapsed: f64) -> bool {
        let opened = self.opening >= 1.0;
        self.opening = (self.opening + elapsed / GLIDE).min(1.0);
        let mut moving = !opened;
        for face in &mut self.faces {
            moving |= face.light.step(elapsed);
        }
        moving
    }

    pub fn bounds(&self) -> Rect {
        let size = 2.0 * (self.radius + MARGIN);
        Rect::centered(self.center[0], self.center[1] + 5.0, size, size)
    }

    pub fn draw(&self, cr: &cairo::Context, context: &pango::Context, palette: &Palette) {
        let open = ease(self.opening);
        let _ = cr.save();
        cr.translate(self.center[0], self.center[1]);
        let scale = 0.94 + 0.06 * open;
        cr.scale(scale, scale);
        if open < 1.0 {
            cr.push_group();
        }
        self.shadow(cr);
        for (i, entry) in self.entries().iter().enumerate() {
            self.sector(cr, palette, i, entry);
        }
        self.hub(cr, context, palette);
        if open < 1.0 && cr.pop_group_to_source().is_ok() {
            let _ = cr.paint_with_alpha(open);
        }
        let _ = cr.restore();
    }

    fn shadow(&self, cr: &cairo::Context) {
        let (from, to) = (self.radius - 10.0, self.radius + 30.0);
        let gradient = cairo::RadialGradient::new(0.0, 5.0, from, 0.0, 5.0, to);
        for (stop, alpha) in [(0.0, 0.34), (0.35, 0.18), (0.7, 0.06), (1.0, 0.0)] {
            gradient.add_color_stop_rgba(stop, 0.0, 0.0, 0.0, alpha);
        }
        let _ = cr.set_source(&gradient);
        cr.new_path();
        cr.arc(0.0, 5.0, to, 0.0, TAU);
        cr.new_sub_path();
        cr.arc_negative(0.0, 5.0, from, TAU, 0.0);
        let _ = cr.fill();
    }

    fn sector(&self, cr: &cairo::Context, palette: &Palette, index: usize, entry: &Entry) {
        let (face, count) = (&self.faces[index], self.faces.len());
        let light = face.light.value;
        let angle = middle(index, count);
        let edges = (self.radius * HUB, self.radius + LIFT * light);
        if !paint::segment(cr, edges, (angle, TAU / count as f64), GAP, CORNER) {
            return;
        }
        let strong = match entry.icon {
            Icon::Color(color) => palette.series(color),
            Icon::Drawn(Sign::Trash) => palette.danger,
            _ => palette.accent,
        };
        ink(
            cr,
            blend(palette.surface(), strong, light),
            0.95 + 0.05 * light,
        );
        let _ = cr.fill_preserve();
        ink(cr, palette.ink, 0.1 * (1.0 - light));
        cr.set_line_width(1.0);
        let _ = cr.stroke();

        let on = blend(palette.ink, palette.on(strong), light);
        let across = self.radius * (1.0 + HUB) / 2.0 + LIFT / 2.0 * light;
        let (x, y) = (across * angle.cos(), across * angle.sin());
        let status = face.status.as_ref().map_or(0.0, |s| s.height);
        let height = ICON + 6.0 + face.label.height + status;
        let top = y - height / 2.0;
        self.icon(
            cr,
            palette,
            entry,
            face,
            (x, top + ICON / 2.0),
            (on, strong, light),
        );
        ink(cr, on, 1.0);
        face.label
            .centered(cr, x, top + ICON + 6.0 + face.label.height / 2.0);
        if let Some(text) = &face.status {
            ink(cr, on, 0.66 + 0.24 * light);
            text.centered(cr, x, top + height - status / 2.0);
        }
        if entry.active {
            // A short line on the rim marks what is switched on.
            let rim = self.radius - 7.5 + LIFT * light;
            let half = 11.0 / rim;
            cr.new_path();
            cr.arc(0.0, 0.0, rim, angle - half, angle + half);
            cr.set_line_width(3.0);
            cr.set_line_cap(cairo::LineCap::Round);
            ink(cr, blend(palette.accent, palette.on(strong), light), 1.0);
            let _ = cr.stroke();
        }
        let near = self.radius * HUB + 11.5;
        let corner = angle - PI / count as f64 + 13.0 / near;
        ink(cr, on, 0.66 + 0.24 * light);
        face.number
            .centered(cr, near * corner.cos(), near * corner.sin());
    }

    fn icon(
        &self,
        cr: &cairo::Context,
        palette: &Palette,
        entry: &Entry,
        face: &Face,
        (x, y): (f64, f64),
        (on, strong, light): (Rgb, Rgb, f64),
    ) {
        match &entry.icon {
            Icon::Drawn(sign) => {
                ink(cr, on, 1.0);
                icons::draw(cr, *sign, x, y, ICON);
            }
            Icon::Color(_) => {
                cr.new_path();
                cr.arc(x, y, 9.0, 0.0, TAU);
                ink(cr, blend(strong, palette.on(strong), light), 1.0);
                let _ = cr.fill();
            }
            Icon::Formula(_) | Icon::Letters(_) => {
                if let Some(math) = &face.icon {
                    ink(cr, on, 1.0);
                    centered(cr, math, x, y, 1.4 * ICON, ICON + 4.0);
                }
            }
        }
    }

    /// The center says what the ring is about, or what the selected sector adds.
    fn hub(&self, cr: &cairo::Context, context: &pango::Context, palette: &Palette) {
        let radius = self.radius * HUB - GAP;
        cr.new_path();
        cr.arc(0.0, 0.0, radius, 0.0, TAU);
        ink(cr, palette.background, 0.92);
        let _ = cr.fill_preserve();
        ink(cr, palette.ink, 0.1);
        cr.set_line_width(1.0);
        let _ = cr.stroke();
        let setter = Setter { context, digits: 6 };
        let added = self.selected.and_then(|i| match &self.entries()[i].act {
            Act::Add { lines, .. } => typeset(&setter, lines.first()?, 16.0),
            Act::Write { text, .. } | Act::Place(text) => typeset(&setter, text, 16.0),
            _ => None,
        });
        ink(cr, palette.ink, 0.95);
        centered(
            cr,
            added.as_ref().unwrap_or(&self.title),
            0.0,
            0.0,
            1.72 * radius,
            1.1 * radius,
        );
    }
}

fn typeset(setter: &Setter, text: &str, size: f64) -> Option<Math> {
    read(text).map(|statement| setter.statement(&statement, size))
}
/// Names such as f may belong to functions of the sheet, which reads the same here.
pub fn read(text: &str) -> Option<syntax::Statement> {
    let known = |name: &str| {
        let called = text.contains(&format!("{name}(")) || text.contains(&format!("{name}'"));
        (called && name.chars().count() == 1).then_some(syntax::Sort::Function)
    };
    syntax::parse(text, &known, true).ok()
}

/// Draw a formula in the middle of a box, smaller if it has to be.
pub fn centered(cr: &cairo::Context, math: &Math, x: f64, y: f64, width: f64, height: f64) {
    let scale = (width / math.width.max(1.0))
        .min(height / math.height().max(1.0))
        .min(1.0);
    let _ = cr.save();
    cr.translate(x, y);
    if scale < 0.4 {
        // Too long to read at this size, so show how it starts.
        cr.rectangle(-width / 2.0, -height / 2.0, width, height);
        cr.clip();
        cr.scale(0.6, 0.6);
        math.draw(cr, -width / 1.2, (math.above - math.below) / 2.0);
    } else {
        cr.scale(scale, scale);
        math.draw(cr, -math.width / 2.0, (math.above - math.below) / 2.0);
    }
    let _ = cr.restore();
}
