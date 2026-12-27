//! Text and shapes shared by the graph, the panels and the ring.
use crate::theme::Rgb;
use gtk::{cairo, gdk, graphene, gsk, pango, prelude::*};
use plot_core::{
    mask::{self, Mask},
    sample::Path,
    view::Spot,
};
use std::{
    cell::RefCell,
    collections::HashMap,
    f64::consts::{FRAC_PI_2, PI, TAU},
};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}
impl Rect {
    pub fn new(x: f64, y: f64, width: f64, height: f64) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }
    pub fn centered(x: f64, y: f64, width: f64, height: f64) -> Self {
        Self::new(x - width / 2.0, y - height / 2.0, width, height)
    }
    pub fn right(&self) -> f64 {
        self.x + self.width
    }
    pub fn bottom(&self) -> f64 {
        self.y + self.height
    }
    pub fn middle(&self) -> f64 {
        self.y + self.height / 2.0
    }
    pub fn grown(&self, by: f64) -> Self {
        Self::new(
            self.x - by,
            self.y - by,
            self.width + 2.0 * by,
            self.height + 2.0 * by,
        )
    }
    /// The smallest area that also contains another one.
    pub fn around(&self, other: Option<Self>) -> Self {
        let Some(other) = other else { return *self };
        let (x, y) = (self.x.min(other.x), self.y.min(other.y));
        Self::new(
            x,
            y,
            self.right().max(other.right()) - x,
            self.bottom().max(other.bottom()) - y,
        )
    }
    pub fn contains(&self, x: f64, y: f64) -> bool {
        x >= self.x && x < self.right() && y >= self.y && y < self.bottom()
    }
    pub fn meets(&self, other: &Self) -> bool {
        self.x < other.right()
            && other.x < self.right()
            && self.y < other.bottom()
            && other.y < self.bottom()
    }
}

pub fn ink(cr: &cairo::Context, color: Rgb, alpha: f64) {
    cr.set_source_rgba(color[0], color[1], color[2], alpha);
}

/// Small pictures that appear in one frame after the other, by everything that they show.
pub type Stamps = RefCell<HashMap<String, cairo::ImageSurface>>;

/// The shapes that GTK paints into the window.
pub struct Shapes<'a> {
    nodes: RefCell<Vec<gsk::RenderNode>>,
    size: Spot,
    /// Device pixels per pixel.
    density: f64,
    stamps: &'a Stamps,
}
impl<'a> Shapes<'a> {
    pub fn new(size: Spot, density: f64, stamps: &'a Stamps) -> Self {
        Self {
            nodes: RefCell::default(),
            size,
            density,
            stamps,
        }
    }
    pub fn into_node(self) -> gsk::RenderNode {
        gsk::ContainerNode::new(&self.nodes.into_inner()).upcast()
    }
    fn push(&self, node: impl IsRenderNode) {
        self.nodes.borrow_mut().push(node.upcast());
    }
}

/// Paints the graph on a picture, or collects the shapes that GTK paints into the window.
///
/// GTK turns everything that is painted with Cairo into a picture of its own first. For something
/// as large as the window, that takes longer than painting.
#[derive(Clone, Copy)]
pub struct Brush<'a> {
    /// Takes the paths, and how wide and round their lines are.
    pub cr: &'a cairo::Context,
    pub window: Option<&'a Shapes<'a>>,
}
impl<'a> Brush<'a> {
    pub fn on(picture: &'a cairo::Context) -> Self {
        Self {
            cr: picture,
            window: None,
        }
    }

    pub fn stroke(&self, color: Rgb, alpha: f64) {
        let cr = self.cr;
        let Some(window) = self.window else {
            ink(cr, color, alpha);
            let _ = cr.stroke();
            return;
        };
        let stroke = gsk::Stroke::new(cr.line_width() as f32);
        if cr.line_cap() == cairo::LineCap::Round {
            stroke.set_line_cap(gsk::LineCap::Round);
        }
        if cr.line_join() == cairo::LineJoin::Round {
            stroke.set_line_join(gsk::LineJoin::Round);
        }
        let dashes: Vec<f32> = cr.dash_dashes().iter().map(|v| *v as f32).collect();
        stroke.set_dash(&dashes);
        let path = self.path();
        if let Some(area) = path.stroke_bounds(&stroke) {
            let node = gsk::StrokeNode::new(plain(color, alpha, &area), &path, &stroke);
            window.push(node);
        }
    }
    pub fn fill(&self, color: Rgb, alpha: f64) {
        let Some(window) = self.window else {
            ink(self.cr, color, alpha);
            let _ = self.cr.fill();
            return;
        };
        let path = self.path();
        if let Some(area) = path.bounds() {
            let rule = gsk::FillRule::Winding;
            window.push(gsk::FillNode::new(plain(color, alpha, &area), &path, rule));
        }
    }
    /// The path so far. The next one starts from nothing.
    fn path(&self) -> gsk::Path {
        let path = gsk::PathBuilder::new();
        if let Ok(traced) = self.cr.copy_path() {
            path.add_cairo_path(&traced);
        }
        self.cr.new_path();
        path.to_path()
    }
    /// Draw many lines with round corners and ends at once.
    pub fn lines(&self, mut paths: Vec<Path>, width: f64, color: Rgb, alpha: f64) {
        let Some(window) = self.window else {
            for path in &paths {
                path.iter().for_each(|[x, y]| self.cr.line_to(*x, *y));
                self.cr.new_sub_path();
            }
            self.cr.set_line_width(width);
            self.cr.set_line_join(cairo::LineJoin::Round);
            self.cr.set_line_cap(cairo::LineCap::Round);
            return self.stroke(color, alpha);
        };
        let density = window.density;
        for p in paths.iter_mut().flatten() {
            *p = p.map(|v| v * density);
        }
        let size = window.size.map(|v| (v * density).round() as usize);
        for mask in mask::lines(&paths, width * density, size) {
            self.cover(mask, density, color, alpha);
        }
    }
    /// Color what a mask covers, which has some number of pixels per pixel.
    fn cover(&self, mask: Mask, density: f64, color: Rgb, alpha: f64) {
        let [x, y, width, height] =
            [mask.x, mask.y, mask.width, mask.height].map(|v| v as f64 / density);
        let (columns, rows) = (mask.width as i32, mask.height as i32);
        let format = cairo::Format::A8;
        let image =
            cairo::ImageSurface::create_for_data(mask.pixels, format, columns, rows, columns);
        let Ok(image) = image else { return };
        self.within(Rect::new(x, y, width, height), |cr| {
            cr.scale(1.0 / density, 1.0 / density);
            ink(cr, color, alpha);
            let _ = cr.mask_surface(&image, mask.x as f64, mask.y as f64);
        });
    }

    /// Paint something small that takes long to paint, and that only moves from frame to frame.
    /// The window keeps a picture of it, which it puts onto whole device pixels.
    pub fn stamp(&self, shows: &str, area: Rect, paint: impl FnOnce(&cairo::Context)) {
        const MOST: usize = 200;
        let Some(window) = self.window else {
            return paint(self.cr);
        };
        let density = window.density;
        let mut stamps = window.stamps.borrow_mut();
        if stamps.len() > MOST {
            stamps.clear();
        }
        let shows = format!("{shows} {density}");
        if !stamps.contains_key(&shows) {
            let Ok(image) = picture(area, density, paint) else {
                return;
            };
            stamps.insert(shows.clone(), image);
        }
        let image = &stamps[&shows];
        let [x, y] = [area.x, area.y].map(|v| (v * density).round() / density);
        let [width, height] = [image.width(), image.height()].map(|v| f64::from(v) / density);
        self.within(Rect::new(x, y, width, height), |cr| {
            if cr.set_source_surface(image, x, y).is_ok() {
                cr.source().set_filter(cairo::Filter::Nearest);
                let _ = cr.paint();
            }
        });
    }

    /// Paint something else, such as text, that stays inside an area.
    pub fn within(&self, area: Rect, paint: impl FnOnce(&cairo::Context)) {
        let Some(window) = self.window else {
            return paint(self.cr);
        };
        // Whole pixels keep neighbors from touching each other's edges.
        let (left, top) = (area.x.floor(), area.y.floor());
        let (width, height) = ((area.right() - left).ceil(), (area.bottom() - top).ceil());
        let area = [left, top, width, height].map(|v| v as f32);
        let node = gsk::CairoNode::new(&graphene::Rect::new(area[0], area[1], area[2], area[3]));
        paint(&node.draw_context());
        window.push(node);
    }
}

/// What is painted in an area, with some number of pixels per pixel.
fn picture(
    area: Rect,
    density: f64,
    paint: impl FnOnce(&cairo::Context),
) -> Result<cairo::ImageSurface, cairo::Error> {
    let [width, height] = [area.width, area.height].map(|v| (v * density).ceil() as i32);
    let image = cairo::ImageSurface::create(cairo::Format::ARgb32, width, height)?;
    image.set_device_scale(density, density);
    let cr = cairo::Context::new(&image)?;
    cr.translate(-area.x, -area.y);
    paint(&cr);
    Ok(image)
}

fn plain(color: Rgb, alpha: f64, area: &graphene::Rect) -> gsk::ColorNode {
    let [red, green, blue] = color.map(|v| v as f32);
    gsk::ColorNode::new(&gdk::RGBA::new(red, green, blue, alpha as f32), area)
}

pub const FONT: &str = "Adwaita Sans";

#[derive(Clone, Copy, Debug)]
pub struct Style {
    pub size: f64,
    pub weight: pango::Weight,
    pub italic: bool,
    pub font: &'static str,
}
impl Style {
    pub fn new(size: f64) -> Self {
        Self {
            size,
            weight: pango::Weight::Normal,
            italic: false,
            font: FONT,
        }
    }
    /// What can be typed looks the same everywhere.
    pub fn code(size: f64) -> Self {
        Self {
            font: "monospace",
            ..Self::new(size)
        }
    }
    pub fn medium(size: f64) -> Self {
        Self {
            weight: pango::Weight::Medium,
            ..Self::new(size)
        }
    }
    pub fn semibold(size: f64) -> Self {
        Self {
            weight: pango::Weight::Semibold,
            ..Self::new(size)
        }
    }
}

/// One line of text.
#[derive(Clone, Debug)]
pub struct Text {
    layout: pango::Layout,
    pub width: f64,
    pub height: f64,
    pub baseline: f64,
}
impl Text {
    pub fn new(context: &pango::Context, text: &str, style: Style) -> Self {
        Self::within(context, text, style, f64::INFINITY)
    }
    /// Text that ends in "…" when it is wider than the given width.
    pub fn within(context: &pango::Context, text: &str, style: Style, width: f64) -> Self {
        let layout = pango::Layout::new(context);
        let mut font = pango::FontDescription::from_string(style.font);
        font.set_weight(style.weight);
        if style.italic {
            font.set_style(pango::Style::Italic);
        }
        font.set_absolute_size(style.size * f64::from(pango::SCALE));
        layout.set_font_description(Some(&font));
        // Digits of equal width keep changing numbers in place.
        let attributes = pango::AttrList::new();
        attributes.insert(pango::AttrFontFeatures::new("tnum=1"));
        layout.set_attributes(Some(&attributes));
        layout.set_single_paragraph_mode(true);
        layout.set_text(text);
        let unit = f64::from(pango::SCALE);
        if f64::from(layout.size().0) / unit > width {
            layout.set_ellipsize(pango::EllipsizeMode::End);
            layout.set_width((width.max(1.0) * unit) as i32);
        }
        let (w, h) = layout.size();
        Self {
            width: f64::from(w) / unit,
            height: f64::from(h) / unit,
            baseline: f64::from(layout.baseline()) / unit,
            layout,
        }
    }
    /// What is written, and how.
    pub fn shows(&self) -> String {
        let font = self.layout.font_description().unwrap_or_default();
        format!("{} {font}", self.layout.text())
    }
    /// Draw with the start of the baseline at a position.
    pub fn at(&self, cr: &cairo::Context, x: f64, baseline: f64) {
        cr.move_to(x, baseline - self.baseline);
        pangocairo::functions::show_layout(cr, &self.layout);
        cr.new_path();
    }
    pub fn centered(&self, cr: &cairo::Context, x: f64, y: f64) {
        self.at(
            cr,
            x - self.width / 2.0,
            y - self.height / 2.0 + self.baseline,
        );
    }
    /// Draw from the left, in the middle of a height.
    pub fn left(&self, cr: &cairo::Context, x: f64, y: f64) {
        self.at(cr, x, y - self.height / 2.0 + self.baseline);
    }
    /// Trace the letters, to put a border behind them.
    pub fn trace(&self, cr: &cairo::Context, x: f64, baseline: f64) {
        cr.move_to(x, baseline - self.baseline);
        pangocairo::functions::layout_path(cr, &self.layout);
    }
}

pub fn rounded(cr: &cairo::Context, bounds: Rect, radius: f64) {
    let r = radius
        .min(bounds.width / 2.0)
        .min(bounds.height / 2.0)
        .max(0.0);
    let (left, top) = (bounds.x + r, bounds.y + r);
    let (right, bottom) = (bounds.right() - r, bounds.bottom() - r);
    cr.new_path();
    for (quarter, (x, y)) in [(right, top), (right, bottom), (left, bottom), (left, top)]
        .into_iter()
        .enumerate()
    {
        let start = (quarter as f64 - 1.0) * FRAC_PI_2;
        cr.arc(x, y, r, start, start + FRAC_PI_2);
    }
    cr.close_path();
}

/// A soft shadow around something that floats above the rest.
pub fn shadow(cr: &cairo::Context, bounds: Rect, radius: f64) {
    const STEPS: u32 = 7;
    ink(cr, [0.0; 3], 0.045);
    for step in 1..=STEPS {
        let by = 4.0 * f64::from(step);
        rounded(
            cr,
            Rect {
                y: bounds.y - by + 5.0,
                ..bounds.grown(by)
            },
            radius + by,
        );
        let _ = cr.fill();
    }
}

/// The sign for problems: a circle with an exclamation mark.
pub fn notice(cr: &cairo::Context, x: f64, y: f64, radius: f64) {
    cr.new_path();
    cr.arc(x, y, radius, 0.0, TAU);
    cr.set_line_width(1.5);
    let _ = cr.stroke();
    cr.set_line_cap(cairo::LineCap::Round);
    cr.move_to(x, y - 0.46 * radius);
    cr.line_to(x, y + 0.06 * radius);
    cr.move_to(x, y + 0.46 * radius);
    cr.line_to(x, y + 0.47 * radius);
    let _ = cr.stroke();
}

/// Trace a slice of a ring with rounded corners. Its sides stay parallel to its neighbors'
/// instead of narrowing towards the center. Returns false when nothing of it is left.
pub fn segment(
    cr: &cairo::Context,
    (inner, outer): (f64, f64),
    (middle, width): (f64, f64),
    gap: f64,
    corner: f64,
) -> bool {
    cr.new_path();
    if width > TAU - 0.001 {
        cr.arc(0.0, 0.0, outer, 0.0, TAU);
        cr.new_sub_path();
        cr.arc_negative(0.0, 0.0, inner, TAU, 0.0);
        cr.close_path();
        return true;
    }
    let half = width / 2.0;
    let mut corner = corner.min((outer - inner) / 2.0);
    if half < FRAC_PI_2 {
        // The most that fits between both sides at the inner edge.
        corner = corner.min((inner * half.sin() - gap / 2.0) / (1.0 - half.sin()));
    }
    if corner <= 0.0 {
        return false;
    }
    let (start, end) = (middle - half, middle + half);
    let turned = |radius: f64| ((gap / 2.0 + corner) / radius).asin();
    let (far, near) = (outer - corner, inner + corner);
    let (far_turn, near_turn) = (turned(far), turned(near));
    let round = |radius: f64, angle: f64, from: f64, to: f64| {
        cr.arc(radius * angle.cos(), radius * angle.sin(), corner, from, to);
    };
    let (first, last) = (start + far_turn, (end - far_turn).max(start + far_turn));
    cr.arc(0.0, 0.0, outer, first, last);
    round(far, last, last, end + FRAC_PI_2);
    let (first, last) = (start + near_turn, (end - near_turn).max(start + near_turn));
    round(near, last, end + FRAC_PI_2, last + PI);
    cr.arc_negative(0.0, 0.0, inner, last, first);
    round(near, first, first + PI, start + 3.0 * FRAC_PI_2);
    let first = start + far_turn;
    round(far, first, start - FRAC_PI_2, first);
    cr.close_path();
    true
}
