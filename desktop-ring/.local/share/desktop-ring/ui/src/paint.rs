//! Colors, text and shapes shared by the ring and the display editor.
use super::geometry::Rect;
use desktop_ring::core::config::Theme;
use gtk::{cairo, gdk, pango};
use std::f64::consts::{FRAC_PI_2, PI, TAU};

pub type Rgb = (f64, f64, f64);

pub fn blend(a: Rgb, b: Rgb, t: f64) -> Rgb {
    (
        a.0 + (b.0 - a.0) * t,
        a.1 + (b.1 - a.1) * t,
        a.2 + (b.2 - a.2) * t,
    )
}
pub fn rgb(cr: &cairo::Context, c: Rgb, alpha: f64) {
    cr.set_source_rgba(c.0, c.1, c.2, alpha);
}

/// The WCAG contrast ratio, from 1 for equal colors to 21 for black on white.
fn contrast(a: Rgb, b: Rgb) -> f64 {
    let linear = |v: f64| {
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    let luminance = |c: Rgb| 0.2126 * linear(c.0) + 0.7152 * linear(c.1) + 0.0722 * linear(c.2);
    let (a, b) = (luminance(a) + 0.05, luminance(b) + 0.05);
    a.max(b) / a.min(b)
}

#[derive(Clone, Copy)]
pub struct Palette {
    pub background: Rgb,
    pub foreground: Rgb,
    pub accent: Rgb,
    pub danger: Rgb,
    /// Neutral text that keeps a hint of the foreground's color.
    pub ink: Rgb,
}
impl Palette {
    pub fn new(theme: &Theme) -> Self {
        let color = |value: &str, fallback: Rgb| {
            gdk::RGBA::parse(value).map_or(fallback, |c| {
                (c.red().into(), c.green().into(), c.blue().into())
            })
        };
        let defaults = Theme::default();
        let read = |value: &str, default: &str| color(value, color(default, (0.5, 0.5, 0.5)));
        let background = read(&theme.background, &defaults.background);
        let foreground = read(&theme.foreground, &defaults.foreground);
        let (black, white) = ((0.0, 0.0, 0.0), (1.0, 1.0, 1.0));
        let extreme = if contrast(background, white) > contrast(background, black) {
            white
        } else {
            black
        };
        Self {
            background,
            foreground,
            accent: read(&theme.accent, &defaults.accent),
            danger: read(&theme.danger, &defaults.danger),
            ink: blend(foreground, extreme, 0.55),
        }
    }
    /// Whichever of the palette's two ends is easier to read on a filled color.
    pub fn on(&self, fill: Rgb) -> Rgb {
        if contrast(fill, self.background) >= contrast(fill, self.ink) {
            self.background
        } else {
            self.ink
        }
    }
}

/// How far text may shrink before it wraps or is cut.
pub const SMALLEST: f64 = 0.85;

#[derive(Clone, Copy)]
pub struct Style<'a> {
    pub font: &'a str,
    pub size: f64,
    pub weight: pango::Weight,
    pub lines: i32,
}
impl Style<'_> {
    fn layout(self, context: &pango::Context, text: &str) -> pango::Layout {
        let layout = pango::Layout::new(context);
        // Normalize paragraphs so Pango's line limit covers the whole label.
        layout.set_text(&text.split_whitespace().collect::<Vec<_>>().join(" "));
        let attributes = pango::AttrList::new();
        attributes.insert(pango::AttrFontFeatures::new("tnum=1"));
        layout.set_attributes(Some(&attributes));
        self.resize(&layout, 1.0);
        layout
    }
    fn resize(self, layout: &pango::Layout, factor: f64) {
        let mut font = pango::FontDescription::from_string(self.font);
        font.set_weight(self.weight);
        font.set_absolute_size(self.size * factor * f64::from(pango::SCALE));
        layout.set_font_description(Some(&font));
    }
    /// The width of the text on a single line.
    pub fn width(self, context: &pango::Context, text: &str) -> f64 {
        f64::from(self.layout(context, text).size().0) / f64::from(pango::SCALE) + 2.0
    }
}

/// Centered text, laid out once and drawn every frame.
pub struct Text {
    layout: pango::Layout,
    pub bounds: Rect,
}
impl Text {
    /// Fit the text by shrinking it slightly, then by wrapping, and only then by cutting it.
    pub fn new(context: &pango::Context, text: &str, style: Style, bounds: Rect) -> Self {
        let layout = style.layout(context, text);
        let width = (bounds.width.max(1.0) * f64::from(pango::SCALE)) as i32;
        let one_line = f64::from(layout.size().0) * SMALLEST <= f64::from(width);
        layout.set_width(width);
        layout.set_height(if one_line { -1 } else { -style.lines });
        layout.set_alignment(pango::Alignment::Center);
        layout.set_wrap(pango::WrapMode::WordChar);
        layout.set_ellipsize(pango::EllipsizeMode::End);
        for factor in [1.0, 0.95, 0.9, SMALLEST] {
            style.resize(&layout, factor);
            if !layout.is_ellipsized() {
                break;
            }
        }
        Self { layout, bounds }
    }
    /// Draw without scaling: glyphs are cached per size, so animating it is expensive.
    pub fn draw(&self, cr: &cairo::Context) {
        let height = f64::from(self.layout.size().1) / f64::from(pango::SCALE);
        cr.move_to(
            self.bounds.x,
            self.bounds.y + (self.bounds.height - height) / 2.0,
        );
        pangocairo::functions::show_layout(cr, &self.layout);
        cr.new_path();
    }
}

pub fn rounded(cr: &cairo::Context, bounds: Rect, radius: f64) {
    let r = radius.min(bounds.width / 2.0).min(bounds.height / 2.0);
    let (left, top) = (bounds.x + r, bounds.y + r);
    let (right, bottom) = (bounds.x + bounds.width - r, bounds.y + bounds.height - r);
    cr.new_path();
    for (quarter, (x, y)) in [(right, top), (right, bottom), (left, bottom), (left, top)]
        .into_iter()
        .enumerate()
    {
        let start = (quarter as f64 - 1.0) * FRAC_PI_2;
        cr.arc(x, y, r.max(0.0), start, start + FRAC_PI_2);
    }
    cr.close_path();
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
        let (x, y) = (radius * angle.cos(), radius * angle.sin());
        cr.arc(x, y, corner, from, to);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_on_filled_colors_is_readable_in_dark_and_light_palettes() {
        for (background, foreground, accent) in [
            ("#0f1a14", "#a8e6a1", "#6bbf7a"),
            ("#1a1b26", "#c0caf5", "#7aa2f7"),
            ("#fafafa", "#383a42", "#4078f2"),
        ] {
            let palette = Palette::new(&Theme {
                background: background.into(),
                foreground: foreground.into(),
                accent: accent.into(),
                ..Theme::default()
            });
            assert!(contrast(palette.ink, palette.background) > 7.0);
            assert!(contrast(palette.on(palette.accent), palette.accent) > 3.9);
        }
    }

    #[test]
    fn segments_keep_their_gap_and_vanish_instead_of_wrapping_around() {
        let surface = cairo::ImageSurface::create(cairo::Format::A8, 8, 8).unwrap();
        let cr = cairo::Context::new(&surface).unwrap();
        let ring = (80.0, 200.0);
        for count in 2..=8 {
            let width = TAU / count as f64;
            assert!(segment(&cr, ring, (0.0, width), 6.0, 10.0));
            let edge = |radius: f64, distance: f64| {
                let angle = width / 2.0 - (distance / radius).asin();
                (radius * angle.cos(), radius * angle.sin())
            };
            for radius in [100.0, 140.0, 180.0] {
                let (inside, outside) = (edge(radius, 3.5), edge(radius, 2.5));
                assert!(cr.in_fill(inside.0, inside.1).unwrap(), "{count} {radius}");
                assert!(!cr.in_fill(outside.0, outside.1).unwrap());
            }
            assert!(!cr.in_fill(-140.0, 1.0).unwrap(), "{count} wrapped around");
        }
        assert!(!segment(&cr, ring, (0.0, 0.02), 6.0, 10.0));
    }
}
