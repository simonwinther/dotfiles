//! The formulas on the left, one card for each line of the sheet.
use crate::{
    actions::Sign,
    document::{Document, Slider},
    engine::Row,
    icons,
    paint::{self, Rect, Style, Text, ink},
    theme::{Palette, Rgb, blend},
    typeset::{AROUND, Math, Setter},
};
use gtk::{cairo, pango};
use plot_core::{
    sheet::Line,
    syntax::{self, Body, Expr, Statement},
    write,
};
use std::{collections::HashMap, f64::consts::TAU};

pub const MARGIN: f64 = 12.0;
const WIDTH: f64 = 300.0;
const WIDEST: f64 = 520.0;
const GAP: f64 = 5.0;
const CORNER: f64 = 11.0;
const SIZE: f64 = 16.5;
/// Where formulas begin, right of the marker.
const INDENT: f64 = 34.0;
const LEAST: f64 = 42.0;
const PADDING: f64 = 11.0;
const ENTRY: f64 = 26.0;
const TRACK: f64 = 20.0;

/// What an empty sheet suggests to start with.
pub const EXAMPLES: [&str; 5] = [
    "f(x) = sin(x)/x",
    "v = (3, 2)",
    "A = [1, 1; 0, 1]",
    "x^2 + y^2 = 9",
    "z = cos(x) sin(y)",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Hit {
    #[default]
    Nothing,
    Card(usize),
    /// Shows or hides a line, or plays a slider.
    Marker(usize),
    Track(usize),
    Remove(usize),
    Add,
    /// One of the formulas that an empty sheet suggests.
    Example(usize),
    /// The pointer is on this line's curve instead.
    Curve(usize),
}
impl Hit {
    pub fn row(self) -> Option<usize> {
        match self {
            Hit::Card(row)
            | Hit::Marker(row)
            | Hit::Track(row)
            | Hit::Remove(row)
            | Hit::Curve(row) => Some(row),
            _ => None,
        }
    }
}

#[derive(Clone, Default)]
struct Typeset {
    /// What it was made from. A line that is being typed can keep its old meaning for a moment.
    statement: Option<Statement>,
    math: Math,
    result: Option<Math>,
}

pub struct Card {
    pub bounds: Rect,
    /// Where the text is typed while the line is being edited.
    pub entry: Option<Rect>,
    pub slider: Option<(Slider, Rect)>,
    math: Typeset,
    /// Where the formula and its result start on their baselines.
    places: [(f64, f64); 2],
    /// Formulas that are too wide are drawn smaller.
    scales: [f64; 2],
    problem: Option<Text>,
    middle: f64,
}

#[derive(Default)]
pub struct List {
    pub cards: Vec<Card>,
    pub add: Rect,
    examples: Vec<(Rect, Math)>,
    pub bounds: Rect,
    /// How far the cards can be scrolled.
    pub excess: f64,
    known: HashMap<String, Typeset>,
}

pub struct Content<'a> {
    pub document: &'a Document,
    pub lines: &'a [Line],
    pub editing: Option<usize>,
    /// The word at the cursor may still become the name of a function.
    pub unfinished: bool,
    pub scroll: f64,
    pub size: [f64; 2],
}

/// Whether the formula looks different from how it was typed.
fn differs(line: &Line, text: &str) -> bool {
    let Some(statement) = &line.statement else {
        return false;
    };
    let plain = matches!(
        &statement.body,
        Body::Value(Expr::Number(_) | Expr::Name(_))
    );
    !(plain && statement.name.is_none()
        || matches!(statement.body, Body::Note(_))
        || text.trim().is_empty())
}

impl List {
    pub fn arrange(&mut self, context: &pango::Context, content: &Content) {
        let mut old = std::mem::take(&mut self.known);
        let setter = Setter {
            context,
            digits: 10,
        };
        let rows = &content.document.rows;
        let maths: Vec<Typeset> = rows
            .iter()
            .zip(content.lines)
            .map(|(row, line)| {
                let shown = line.shown.as_ref().map(write::plain).unwrap_or_default();
                let key = format!("{}\n{shown}\n{:?}", row.text, line.number);
                let math = old
                    .remove(&key)
                    .or_else(|| self.known.get(&key).cloned())
                    .filter(|known| known.statement == line.statement)
                    .unwrap_or_else(|| Typeset {
                        statement: line.statement.clone(),
                        math: match &line.statement {
                            Some(statement) => setter.statement(statement, SIZE),
                            None => setter.letters(row.text.trim(), 14.0),
                        },
                        result: line
                            .shown
                            .as_ref()
                            .map(|shown| setter.outcome(shown, line.number, SIZE)),
                    });
                self.known.insert(key, math.clone());
                math
            })
            .collect();
        // The list grows with its widest formula, but leaves most of the window to the graph.
        let widest = maths.iter().map(|m| m.math.width).fold(0.0, f64::max) + INDENT + 26.0;
        let width = widest
            .clamp(WIDTH, WIDEST)
            .min(0.46 * content.size[0])
            .max(200.0);
        let mut y = MARGIN - content.scroll;
        self.cards.clear();
        for (row, math) in maths.into_iter().enumerate() {
            let line = &content.lines[row];
            let editing = content.editing == Some(row);
            let card = card(
                context,
                content,
                (row, line),
                math,
                editing,
                Rect::new(MARGIN, y, width, 0.0),
            );
            y = card.bounds.bottom() + GAP;
            self.cards.push(card);
        }
        self.add = Rect::new(MARGIN, y, width, 36.0);
        y += 36.0 + GAP;
        self.examples.clear();
        for text in EXAMPLES.iter().filter(|_| rows.is_empty()) {
            let Ok(statement) = syntax::parse(text, &|_: &str| None, true) else {
                continue;
            };
            let math = setter.statement(&statement, 15.0);
            let height = (math.height() + 18.0).max(36.0);
            self.examples
                .push((Rect::new(MARGIN, y, width, height), math));
            y += height + GAP;
        }
        self.excess = (y - GAP + MARGIN + content.scroll - content.size[1]).max(0.0);
        self.bounds = Rect::new(
            0.0,
            0.0,
            width + 2.0 * MARGIN,
            content.size[1].min(y + MARGIN),
        );
    }

    pub fn hit(&self, x: f64, y: f64) -> Hit {
        for (row, card) in self.cards.iter().enumerate() {
            let b = card.bounds;
            if !b.contains(x, y) {
                continue;
            }
            if card.entry.is_none() && x > b.right() - 26.0 && y < b.y + 26.0 {
                return Hit::Remove(row);
            }
            if card
                .slider
                .as_ref()
                .is_some_and(|(_, track)| track.grown(9.0).contains(x, y))
            {
                return Hit::Track(row);
            }
            return if x < b.x + INDENT - 4.0 {
                Hit::Marker(row)
            } else {
                Hit::Card(row)
            };
        }
        let example = self
            .examples
            .iter()
            .position(|(bounds, _)| bounds.contains(x, y));
        if self.add.contains(x, y) {
            Hit::Add
        } else {
            example.map_or(Hit::Nothing, Hit::Example)
        }
    }

    /// The scroll position at which a card is completely visible.
    pub fn reveal(&self, row: usize, scroll: f64, height: f64) -> f64 {
        let Some(card) = self.cards.get(row) else {
            return scroll;
        };
        let (top, bottom) = (card.bounds.y - MARGIN, card.bounds.bottom() + MARGIN);
        let scroll = if bottom > height {
            scroll + bottom - height
        } else {
            scroll
        };
        if top < 0.0 { scroll + top } else { scroll }.clamp(0.0, self.excess)
    }

    pub fn draw(
        &self,
        cr: &cairo::Context,
        context: &pango::Context,
        palette: &Palette,
        rows: &[Row],
        lines: &[Line],
        look: &Look,
    ) {
        for (row, card) in self.cards.iter().enumerate() {
            if card.bounds.bottom() < 0.0 || card.bounds.y > look.height {
                continue;
            }
            card.draw(cr, palette, &rows[row], &lines[row], row, look);
        }
        faint(cr, palette, self.add, look.hover == Hit::Add);
        icons::draw(cr, Sign::Plus, self.add.x + 17.0, self.add.middle(), 15.0);
        Text::new(context, "New formula", Style::medium(12.5)).left(
            cr,
            self.add.x + INDENT,
            self.add.middle(),
        );
        for (i, (bounds, math)) in self.examples.iter().enumerate() {
            faint(cr, palette, *bounds, look.hover == Hit::Example(i));
            math.draw(
                cr,
                bounds.x + INDENT,
                bounds.middle() + (math.above - math.below) / 2.0,
            );
        }
    }
}

/// A card for something that is not there yet, and the ink for its content.
fn faint(cr: &cairo::Context, palette: &Palette, bounds: Rect, hot: bool) {
    paint::rounded(cr, bounds, CORNER);
    ink(cr, palette.surface(), if hot { 0.93 } else { 0.7 });
    let _ = cr.fill_preserve();
    ink(cr, palette.ink, 0.08);
    cr.set_line_width(1.0);
    let _ = cr.stroke();
    ink(cr, palette.ink, if hot { 0.95 } else { 0.6 });
}

fn card(
    context: &pango::Context,
    content: &Content,
    (row, line): (usize, &Line),
    math: Typeset,
    editing: bool,
    place: Rect,
) -> Card {
    let (left, right) = (place.x + INDENT, place.right() - 24.0);
    let room = right - left;
    let mut y = place.y;
    let text = &content.document.rows[row].text;
    let entry = editing.then(|| Rect::new(left - 1.0, y + 8.0, place.right() - left - 9.0, ENTRY));
    let mut middle = y + LEAST / 2.0;
    let mut places = [(left, 0.0); 2];
    let mut scales = [1.0; 2];
    let written = !editing || differs(line, text);
    if editing {
        y += 8.0 + ENTRY;
        middle = place.y + 8.0 + ENTRY / 2.0;
    }
    if written {
        scales[0] = (room / math.math.width.max(1.0)).clamp(0.62, 1.0);
        let (mut above, mut below) = (math.math.above * scales[0], math.math.below * scales[0]);
        // The result follows on the same line when there is room for it.
        let after = left + math.math.width * scales[0] + AROUND * SIZE;
        if let Some(result) = math
            .result
            .as_ref()
            .filter(|r| scales[0] == 1.0 && after + r.width <= right)
        {
            (above, below) = (above.max(result.above), below.max(result.below));
            places[1].0 = after;
        }
        let free = if editing {
            0.0
        } else {
            (LEAST - 2.0 * PADDING - above - below).max(0.0) / 2.0
        };
        let top = if editing { y + 5.0 } else { y + PADDING + free };
        places[0] = (left, top + above);
        places[1].1 = places[0].1;
        y = top + above + below + free;
        if !editing {
            middle = places[0].1 - 0.36 * SIZE * scales[0];
        }
    }
    if let Some(result) = math.result.as_ref().filter(|_| places[1].0 == left) {
        scales[1] = (room / result.width.max(1.0)).clamp(0.62, 1.0);
        y += 7.0;
        places[1] = (left, y + result.above * scales[1]);
        y = places[1].1 + result.below * scales[1];
    }
    let shown = line
        .problem
        .as_ref()
        .filter(|p| !(editing && (p.unfinished || content.unfinished)) && !text.trim().is_empty());
    let problem = shown.map(|p| Text::within(context, &p.message, Style::new(11.5), room + 12.0));
    if let Some(problem) = &problem {
        y += 4.0 + problem.height;
    }
    let slider = content
        .document
        .slider(row, content.lines)
        .filter(|_| !editing)
        .map(|slider| {
            y += TRACK;
            (
                slider,
                Rect::new(left, y - 5.0, place.right() - 16.0 - left, 3.0),
            )
        });
    let bottom = (y + if slider.is_some() { 9.0 } else { PADDING }).max(place.y + LEAST);
    let bounds = Rect {
        height: bottom - place.y,
        ..place
    };
    Card {
        bounds,
        entry,
        slider,
        math: Typeset {
            math: if written { math.math } else { Math::default() },
            ..math
        },
        places,
        scales,
        problem,
        middle,
    }
}

/// How the list looks right now.
pub struct Look<'a> {
    pub selected: &'a [usize],
    pub editing: Option<usize>,
    pub hover: Hit,
    pub playing: Option<usize>,
    pub height: f64,
}

impl Card {
    fn draw(
        &self,
        cr: &cairo::Context,
        palette: &Palette,
        row: &Row,
        line: &Line,
        index: usize,
        look: &Look,
    ) {
        let editing = look.editing == Some(index);
        let selected = look.selected.contains(&index) && !editing;
        let hot = look.hover.row() == Some(index);
        let own = row
            .color
            .filter(|_| !line.objects.is_empty())
            .map_or(palette.accent, |c| palette.series(c));
        let (fill, on) = if selected {
            (own, palette.on(own))
        } else {
            (palette.surface(), palette.ink)
        };
        let fill = if hot && !selected {
            blend(fill, palette.ink, 0.05)
        } else {
            fill
        };
        paint::rounded(cr, self.bounds, CORNER);
        ink(cr, fill, if selected { 1.0 } else { 0.93 });
        let _ = cr.fill_preserve();
        let (edge, alpha, width) = if editing {
            (own, 0.9, 1.5)
        } else {
            (palette.ink, if selected { 0.0 } else { 0.1 }, 1.0)
        };
        ink(cr, edge, alpha);
        cr.set_line_width(width);
        let _ = cr.stroke();

        let faint = if row.hidden { 0.5 } else { 1.0 };
        let inks = if selected {
            [on; 3]
        } else {
            [own, on, palette.danger]
        };
        self.marker(
            cr,
            (row, line),
            inks,
            look.hover == Hit::Marker(index),
            look.playing == Some(index),
        );
        let _ = cr.save();
        cr.rectangle(
            self.bounds.x,
            self.bounds.y,
            self.bounds.width - 6.0,
            self.bounds.height,
        );
        cr.clip();
        let strength = if editing { 0.72 } else { 0.97 };
        for (math, i, alpha) in [
            (Some(&self.math.math), 0, strength),
            (self.math.result.as_ref(), 1, strength * 0.82),
        ] {
            let Some(math) = math else { continue };
            let ((x, y), scale) = (self.places[i], self.scales[i]);
            let _ = cr.save();
            cr.translate(x, y);
            cr.scale(scale, scale);
            ink(cr, on, alpha * faint);
            math.draw(cr, 0.0, 0.0);
            let _ = cr.restore();
        }
        let _ = cr.restore();
        if let Some(problem) = &self.problem {
            ink(cr, on, 0.8);
            let end = self.bounds.bottom() - PADDING + 1.0;
            problem.left(cr, self.bounds.x + INDENT, end - problem.height / 2.0);
        }
        if let Some((slider, track)) = &self.slider {
            track_line(
                cr,
                slider,
                *track,
                (if selected { on } else { palette.accent }, on),
                hot || selected,
            );
        }
        if hot && !editing && !matches!(look.hover, Hit::Curve(_)) {
            let over = look.hover == Hit::Remove(index);
            ink(cr, on, if over { 1.0 } else { 0.5 });
            icons::cross(cr, self.bounds.right() - 14.0, self.bounds.y + 14.0, 3.6);
        }
    }

    /// The sign at the left, with inks for curves, sliders and problems.
    fn marker(
        &self,
        cr: &cairo::Context,
        (row, line): (&Row, &Line),
        [curve, slider, problem]: [Rgb; 3],
        hot: bool,
        playing: bool,
    ) {
        let (x, y) = (self.bounds.x + 17.0, self.middle);
        if self.problem.is_some() {
            ink(cr, problem, 1.0);
            paint::notice(cr, x, y, 6.5);
        } else if line.slider {
            ink(cr, slider, if hot { 1.0 } else { 0.7 });
            icons::draw(
                cr,
                if playing { Sign::Pause } else { Sign::Play },
                x,
                y,
                15.0,
            );
        } else if !line.objects.is_empty() {
            cr.new_path();
            cr.arc(x, y, if hot { 6.2 } else { 5.2 }, 0.0, TAU);
            ink(cr, curve, 1.0);
            if row.hidden {
                cr.set_line_width(1.6);
                let _ = cr.stroke();
            } else {
                let _ = cr.fill();
            }
        }
    }
}

/// A level line with a knob.
fn track_line(
    cr: &cairo::Context,
    slider: &Slider,
    track: Rect,
    (color, on): (Rgb, Rgb),
    knob: bool,
) {
    let y = track.middle();
    cr.set_line_cap(cairo::LineCap::Round);
    cr.set_line_width(3.0);
    cr.new_path();
    cr.move_to(track.x, y);
    cr.line_to(track.right(), y);
    ink(cr, on, 0.18);
    let _ = cr.stroke();
    let at = track.x + track.width * slider.share();
    // Fill from zero, which is where the value has no effect.
    let zero = track.x
        + track.width
            * Slider {
                value: 0.0,
                ..*slider
            }
            .share();
    cr.move_to(zero, y);
    cr.line_to(at, y);
    ink(cr, color, 1.0);
    let _ = cr.stroke();
    cr.arc(at, y, if knob { 6.0 } else { 4.5 }, 0.0, TAU);
    let _ = cr.fill();
}
