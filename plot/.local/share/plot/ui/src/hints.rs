//! What surrounds the graph: buttons at the top, and keys or messages at the bottom.
use crate::{
    actions::Sign,
    icons,
    paint::{self, Rect, Style, Text, ink},
    theme::Palette,
};
use gtk::{cairo, pango};
use plot_core::view::Spot;

const MARGIN: f64 = 12.0;
const SIDE: f64 = 34.0;

pub struct Message {
    pub text: String,
    pub problem: bool,
    /// When it disappears.
    pub until: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Deep,
    Fit,
    Export,
    Help,
}
const BUTTONS: [Button; 4] = [Button::Deep, Button::Fit, Button::Export, Button::Help];

fn places(size: Spot) -> [(Button, Rect); 4] {
    let left = size[0] - MARGIN - SIDE * BUTTONS.len() as f64;
    let mut index = 0.0;
    BUTTONS.map(|button| {
        index += 1.0;
        (
            button,
            Rect::new(left + SIDE * (index - 1.0), MARGIN, SIDE, SIDE),
        )
    })
}
pub fn button_at(size: Spot, at: Spot) -> Option<Button> {
    places(size)
        .into_iter()
        .find(|(_, place)| place.contains(at[0], at[1]))
        .map(|(button, _)| button)
}
/// The buttons and the label below them.
pub fn buttons_bounds(size: Spot) -> Rect {
    let width = SIDE * BUTTONS.len() as f64 + 60.0;
    Rect::new(
        size[0] - MARGIN - width,
        0.0,
        width + MARGIN,
        MARGIN + SIDE + 42.0,
    )
}

pub fn draw_buttons(
    cr: &cairo::Context,
    context: &pango::Context,
    palette: &Palette,
    size: Spot,
    hover: Option<Button>,
    deep: bool,
) {
    let places = places(size);
    pill(
        cr,
        palette,
        Rect::new(places[0].1.x, MARGIN, SIDE * places.len() as f64, SIDE),
    );
    for (button, place) in places {
        let (sign, label, key) = match button {
            Button::Deep if deep => (Sign::Plane, "2D", "Tab"),
            Button::Deep => (Sign::Cube, "3D", "Tab"),
            Button::Fit => (Sign::Fit, "Fit", "Ctrl 0"),
            Button::Export => (Sign::Share, "Export", "Ctrl S"),
            Button::Help => (Sign::Help, "Help", "?"),
        };
        let hot = hover == Some(button);
        let (x, y) = (place.x + place.width / 2.0, place.middle());
        if hot {
            cr.new_path();
            cr.arc(x, y, SIDE / 2.0 - 3.0, 0.0, std::f64::consts::TAU);
            ink(cr, palette.accent, 1.0);
            let _ = cr.fill();
        }
        ink(
            cr,
            if hot {
                palette.on(palette.accent)
            } else {
                palette.ink
            },
            if hot { 1.0 } else { 0.85 },
        );
        icons::draw(cr, sign, x, y, 18.0);
        if hot {
            let hint = [Hint {
                cap: key,
                meaning: label,
            }];
            let width = measure(context, &hint) + 20.0;
            let x = x.min(size[0] - MARGIN - width / 2.0);
            draw_hints(
                cr,
                context,
                palette,
                [x, place.bottom() + 21.0],
                f64::INFINITY,
                &hint,
            );
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hint {
    /// The key, or nothing for an instruction.
    pub cap: &'static str,
    pub meaning: &'static str,
}

fn pill(cr: &cairo::Context, palette: &Palette, bounds: Rect) {
    paint::rounded(cr, bounds, bounds.height / 2.0);
    ink(cr, palette.background, 0.9);
    let _ = cr.fill_preserve();
    ink(cr, palette.ink, 0.1);
    cr.set_line_width(1.0);
    let _ = cr.stroke();
}

const HEIGHT: f64 = 30.0;
/// Between a key and its meaning, and between two keys.
const BETWEEN: f64 = 6.0;
const APART: f64 = 15.0;

fn texts(context: &pango::Context, hint: &Hint) -> (Option<Text>, Text) {
    let cap = (!hint.cap.is_empty()).then(|| Text::new(context, hint.cap, Style::semibold(10.5)));
    (cap, Text::new(context, hint.meaning, Style::new(11.0)))
}
fn wide(cap: &Option<Text>, meaning: &Text) -> f64 {
    cap.as_ref().map_or(0.0, |c| c.width + 11.0 + BETWEEN) + meaning.width
}
fn measure(context: &pango::Context, hints: &[Hint]) -> f64 {
    let widths = hints.iter().map(|h| {
        let (cap, meaning) = texts(context, h);
        wide(&cap, &meaning) + APART
    });
    widths.sum::<f64>() - APART
}

/// Keys that do something here, as many as fit.
pub fn draw_hints(
    cr: &cairo::Context,
    context: &pango::Context,
    palette: &Palette,
    middle: Spot,
    width: f64,
    hints: &[Hint],
) {
    let mut hints = hints;
    while measure(context, hints) + 20.0 > width {
        let Some((_, fewer)) = hints.split_last().filter(|(_, fewer)| !fewer.is_empty()) else {
            return;
        };
        hints = fewer;
    }
    let total = measure(context, hints);
    let y = middle[1];
    pill(
        cr,
        palette,
        Rect::centered(middle[0], y, total + 24.0, HEIGHT),
    );
    let mut x = middle[0] - total / 2.0;
    for hint in hints {
        let (cap, meaning) = texts(context, hint);
        let width = wide(&cap, &meaning);
        if let Some(cap) = &cap {
            let bounds = Rect::centered(x + (cap.width + 11.0) / 2.0, y, cap.width + 11.0, 18.0);
            paint::rounded(cr, bounds, 5.0);
            ink(cr, palette.ink, 0.13);
            let _ = cr.fill();
            ink(cr, palette.ink, 0.95);
            cap.centered(cr, bounds.x + bounds.width / 2.0, y);
        }
        ink(cr, palette.ink, 0.72);
        meaning.left(cr, x + width - meaning.width, y);
        x += width + APART;
    }
}

pub fn draw_message(
    cr: &cairo::Context,
    context: &pango::Context,
    palette: &Palette,
    middle: Spot,
    width: f64,
    message: &Message,
) {
    let text = Text::within(context, &message.text, Style::medium(12.0), width - 70.0);
    let icon = if message.problem { 22.0 } else { 0.0 };
    let bounds = Rect::centered(middle[0], middle[1], text.width + icon + 28.0, HEIGHT);
    pill(cr, palette, bounds);
    if message.problem {
        ink(cr, palette.danger, 1.0);
        paint::notice(cr, bounds.x + 20.0, bounds.middle(), 7.0);
    }
    ink(cr, palette.ink, 0.95);
    text.left(cr, bounds.x + 14.0 + icon, bounds.middle());
}

/// The part of the window that hints and messages may cover.
pub fn hints_bounds(room: Rect) -> Rect {
    Rect::new(
        room.x,
        room.bottom() - MARGIN - HEIGHT - 2.0,
        room.width,
        HEIGHT + 4.0,
    )
}
pub fn hints_middle(room: Rect) -> Spot {
    [
        room.x + room.width / 2.0,
        room.bottom() - MARGIN - HEIGHT / 2.0,
    ]
}
