//! Everything the window shows and does, apart from GTK itself.
use crate::{
    actions::{self, Act, Command, Menu, State},
    document::{Document, Handle, Saved},
    engine::{Drawing, Job, Row, Stage},
    fit::{Fit, is_deep, spread},
    graph::Graph,
    help::{Help, Pick},
    hints::{self, Button, Hint, Message},
    hover::{self, Found},
    list::{Content, Hit, List, Look},
    motion::{Eased, ease},
    paint::{Brush, Rect, Style, Text, ink, rounded},
    plane::SPACING,
    ring::{Part, Ring},
    suggest::Suggestions,
    theme::Palette,
    worker::{Finished, Worker},
};
mod edit;
mod input;
mod paint;
#[cfg(test)]
mod tests;
use gtk::{cairo, gdk, pango};
use plot_core::{
    format,
    mesh::Space,
    sheet::Line,
    syntax,
    view::{Spot, View},
    write,
};
use std::{f64::consts::FRAC_PI_2, ops::Range, path::PathBuf, time::Duration};

/// What only the window itself can do.
#[derive(Clone, Debug, PartialEq)]
pub enum Wish {
    /// Type in this text, with a part of it selected.
    Edit(String, Range<usize>),
    /// Stop typing.
    Leave,
    Copy(String),
    CopyPicture,
    Paste,
    Save(&'static str),
    Browse,
    Open(PathBuf),
    New,
    Recent,
    Close,
}

/// What happened to a key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Taken {
    Yes,
    No,
    /// A new line has been started, and the key belongs into it.
    Written,
}

/// Parts of the window that are painted on their own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layer {
    Graph,
    Found,
    List,
    Buttons,
    Hints,
    Over,
}
impl Layer {
    pub const ALL: [Layer; 6] = [
        Layer::Graph,
        Layer::Found,
        Layer::List,
        Layer::Buttons,
        Layer::Hints,
        Layer::Over,
    ];
}

/// How far the pointer may move during a click.
const SLACK: f64 = 4.0;
const NOTCH: f64 = 1.25;
/// Seconds without movement until the picture becomes a fine one.
const CALM: f64 = 0.12;
const SAVING: f64 = 1.0;
/// How long a slider needs from one end to the other.
const SWEEP: f64 = 6.0;
const TRANSFORMATION: f64 = 1.6;
/// Waiting this long for a drawing keeps graph and pointer together. After that, the old
/// one has to do.
const PATIENCE: Duration = Duration::from_millis(7);

/// The selected rows, in the order they were chosen. Keys act on the last one.
#[derive(Debug, Default)]
struct Selection {
    rows: Vec<usize>,
}
impl Selection {
    fn last(&self) -> Option<usize> {
        self.rows.last().copied()
    }
    fn is_several(&self) -> bool {
        self.rows.len() > 1
    }
    fn set(&mut self, row: Option<usize>) {
        self.rows.clear();
        self.rows.extend(row);
    }
    /// Add a row, or take it out again.
    fn toggle(&mut self, row: usize) {
        match self.rows.iter().position(|r| *r == row) {
            Some(at) => _ = self.rows.remove(at),
            None => self.rows.push(row),
        }
    }
}

struct Editing {
    row: usize,
    cursor: usize,
    suggestions: Suggestions,
}

/// What the pressed button does.
enum Hold {
    /// Nothing yet, because the pointer has not moved.
    Click {
        button: u32,
        at: Spot,
        handle: Option<Handle>,
        row: Option<usize>,
        /// Whether the other selected rows stay selected.
        more: bool,
    },
    Move {
        last: Spot,
    },
    Turn {
        last: Spot,
    },
    Slide(usize),
    Drag {
        handle: Handle,
        off: Spot,
    },
    /// The button that opened the ring is still down.
    Flick {
        at: Spot,
    },
}

struct Glide {
    from: Stage,
    to: Stage,
    passed: f64,
    duration: f64,
    /// Return to the plane at the end.
    flat: bool,
}

struct Play {
    row: usize,
    /// How far, and whether forward.
    share: f64,
    forward: bool,
}

pub struct App {
    context: pango::Context,
    worker: Worker,
    pub document: Document,
    /// What the rows mean, as far as that is known.
    lines: Vec<Line>,
    drawing: Option<Drawing>,
    pub palette: Palette,
    size: Spot,
    density: f64,

    view: View,
    space: Space,
    deep: bool,
    /// Someone has chosen between plane and space.
    chosen: bool,
    pub pi: bool,
    pub paper: bool,

    list: List,
    scroll: Eased,
    selected: Selection,
    editing: Option<Editing>,
    /// The unknown letters of the line with this text become sliders once they are known.
    owed: Option<String>,
    ring: Option<Ring>,
    help: Option<Help>,
    message: Option<Message>,

    pointer: Option<Spot>,
    hit: Hit,
    button: Option<Button>,
    found: Option<Found>,
    hold: Option<Hold>,
    glide: Option<Glide>,
    play: Option<Play>,

    /// Seconds on the window's clock.
    now: f64,
    /// The lines that stood out in the last drawing that was asked for.
    raised: Vec<usize>,
    /// The graph has to be drawn again, and when it last moved.
    stale: bool,
    posted: bool,
    moved: Option<f64>,
    fit: Option<Fit>,
    /// When the sheet last changed without being saved.
    changed: Option<f64>,
    dirty: [bool; Layer::ALL.len()],
    wishes: Vec<Wish>,
}

fn held(state: gdk::ModifierType) -> (bool, bool) {
    (
        state.contains(gdk::ModifierType::CONTROL_MASK),
        state.contains(gdk::ModifierType::SHIFT_MASK),
    )
}

impl App {
    pub fn new(context: pango::Context, worker: Worker, palette: Palette) -> Self {
        let size = [1200.0, 760.0];
        Self {
            context,
            worker,
            document: Document::new(vec![]),
            lines: vec![],
            drawing: None,
            palette,
            size,
            density: 1.0,
            view: View::standard(size),
            space: Space::default(),
            deep: false,
            chosen: false,
            pi: false,
            paper: false,
            list: List::default(),
            scroll: Eased::default(),
            selected: Selection::default(),
            editing: None,
            owed: None,
            ring: None,
            help: None,
            message: None,
            pointer: None,
            hit: Hit::Nothing,
            button: None,
            found: None,
            hold: None,
            glide: None,
            play: None,
            now: 0.0,
            raised: vec![],
            stale: true,
            posted: false,
            moved: None,
            fit: None,
            changed: None,
            dirty: [true; Layer::ALL.len()],
            wishes: vec![],
        }
    }

    // ---- Sheets ----

    /// Show a sheet, from the place where it was left if that is known.
    pub fn load(&mut self, saved: &Saved, range: Option<(f64, f64)>) {
        self.document = Document::new(saved.rows.clone());
        (self.lines, self.drawing, self.play, self.glide) = (vec![], None, None, None);
        (self.editing, self.owed, self.ring) = (None, None, None);
        self.selected.set(None);
        self.pi = saved.pi;
        self.chosen = false;
        self.view = saved
            .view(self.size)
            .unwrap_or_else(|| View::standard(self.size));
        self.deep = false;
        self.space = Space::default();
        self.fit = None;
        if let Some(space) = saved.space() {
            (self.space, self.deep) = (space, true);
        } else if saved.view(self.size).is_none() {
            self.fit = Some(Fit::First(range));
        }
        self.scroll = Eased::default();
        self.refresh();
        self.changed = None;
        self.arrange();
    }
    pub fn saved(&self) -> Saved {
        let (view, space) = if self.deep {
            (None, Some(&self.space))
        } else {
            (Some(&self.view), None)
        };
        Saved::new(&self.document.rows, view, space, self.pi)
    }
    /// Whether it is time to save, which is asked for only once.
    pub fn take_save(&mut self) -> bool {
        let due = self.changed.is_some_and(|since| self.now - since >= SAVING);
        if due {
            self.changed = None;
        }
        due
    }

    /// Something in the sheet is different.
    fn refresh(&mut self) {
        self.stale = true;
        self.changed = Some(self.now);
        self.align();
        self.dirty = [true; Layer::ALL.len()];
    }
    /// Only the visible part is different.
    fn shifted(&mut self) {
        self.stale = true;
        self.moved = Some(self.now);
        self.changed.get_or_insert(self.now);
        self.touch(&[Layer::Graph, Layer::Found]);
    }
    fn touch(&mut self, layers: &[Layer]) {
        for layer in layers {
            self.dirty[*layer as usize] = true;
        }
    }

    /// Give every row its meaning, even if the latest drawing knows other rows.
    fn align(&mut self) {
        let Some(drawing) = &self.drawing else {
            self.lines
                .resize_with(self.document.rows.len(), Line::default);
            return;
        };
        let rows = &mut self.document.rows;
        let same = drawing.rows.len() == rows.len();
        self.lines = rows
            .iter_mut()
            .enumerate()
            .map(|(i, row)| {
                let is = |r: &Row| r.text == row.text;
                let at = Some(i).filter(|i| drawing.rows.get(*i).is_some_and(is));
                let at = at.or_else(|| drawing.rows.iter().position(is));
                if let Some(at) = at {
                    row.color = row.color.or(drawing.colors[at]);
                }
                // A line that is being typed looks almost like it did a moment ago.
                at.or(same.then_some(i))
                    .map_or_else(Line::default, |at| drawing.lines[at].clone())
            })
            .collect();
    }

    // ---- Time ----

    fn stage(&self) -> Stage {
        if self.deep {
            Stage::Space(self.space)
        } else {
            Stage::Plane(self.view)
        }
    }
    /// The part of the graph that the list leaves free.
    fn room(&self) -> Rect {
        let left = if self.size[0] > 640.0 {
            self.list.bounds.right()
        } else {
            0.0
        };
        Rect::new(left, 0.0, (self.size[0] - left).max(1.0), self.size[1])
    }

    /// Go on to a moment on the window's clock. Returns whether something still moves.
    pub fn advance(&mut self, now: f64) -> bool {
        // After a rest, the first step is as long as any other.
        let elapsed = (now - self.now).clamp(0.0, 0.05);
        self.now = now;
        let mut moving = false;
        moving |= self.glide_on(elapsed);
        moving |= self.play_on(elapsed);
        if self.scroll.step(elapsed) {
            self.touch(&[Layer::List]);
            moving = true;
        }
        if self.ring.as_mut().is_some_and(|r| r.advance(elapsed)) {
            self.touch(&[Layer::Over]);
            moving = true;
        }
        if self.message.as_ref().is_some_and(|m| m.until <= now) {
            self.message = None;
            self.touch(&[Layer::Hints]);
        }
        let calm = self.moved.is_some_and(|at| now - at >= CALM);
        if calm && !moving {
            // Replace the rough picture of a moving graph.
            self.moved = None;
            self.stale = true;
        }
        self.draw();
        if self.editing.is_none() && self.ring.is_none() && self.is_current() {
            self.settle();
        }
        self.arrange();
        moving || self.raised != self.raising()
    }

    /// Seconds until something happens by itself.
    pub fn due(&self) -> Option<f64> {
        let times = [
            self.message.as_ref().map(|m| m.until),
            self.moved.map(|at| at + CALM),
            self.changed.map(|at| at + SAVING),
            (self.posted && self.worker.is_busy()).then_some(self.now + 0.1),
        ];
        times
            .into_iter()
            .flatten()
            .min_by(f64::total_cmp)
            .map(|at| (at - self.now).max(0.001))
    }

    /// Ask for a new drawing if there is reason to, and take over the latest one.
    fn draw(&mut self) {
        let strong = self.raising();
        if self.stale || self.raised != strong {
            self.raised.clone_from(&strong);
            self.stale = false;
            self.posted = true;
            let play = self.play.as_ref().filter(|p| !self.is_slider(p.row));
            self.worker.post(Job {
                rows: self.document.rows.clone(),
                stage: self.stage(),
                size: self.size,
                density: self.density,
                middle: self.middle(),
                rough: self.moved.is_some() || self.glide.is_some(),
                play: play.map(|p| (p.row, ease(p.share))),
                strong,
                palette: self.palette,
                fit: self.fit,
            });
        }
        if !self.posted {
            return;
        }
        self.worker.hurry();
        match self.worker.take(PATIENCE) {
            None => {}
            Some(Finished::Failed) => {
                self.posted = self.worker.is_busy();
                self.say("This could not be drawn", true);
            }
            Some(Finished::Endless) => {
                self.posted = self.worker.is_busy();
                self.say("This takes too long to draw", true);
            }
            Some(Finished::Drawing(drawing)) => {
                self.posted = self.worker.is_busy();
                self.adopt(*drawing);
            }
        }
    }

    fn adopt(&mut self, drawing: Drawing) {
        let answered = drawing.fit.is_some() && drawing.fit == self.fit;
        let goal = drawing.goal;
        let first = self.drawing.is_none();
        self.drawing = Some(drawing);
        self.align();
        self.touch(&[Layer::Graph, Layer::Found, Layer::List, Layer::Hints]);
        if answered {
            let fit = self.fit.take();
            match (goal, fit) {
                (Some(Stage::Plane(view)), Some(Fit::First(_))) => {
                    (self.view, self.deep) = (view.resized(self.size), false)
                }
                (Some(Stage::Space(space)), Some(Fit::First(_))) => {
                    (self.space, self.deep) = (space, true);
                    // The drawing was made before the list had its width.
                    self.stale = true;
                }
                (Some(goal), _) => self.glide_to(goal, 0.3),
                _ => {}
            }
            self.touch(&[Layer::Buttons]);
        }
        if first && self.is_current() {
            self.changed = None;
        }
        self.look();
    }
    /// Whether the drawing shows what the rows say now.
    fn is_current(&self) -> bool {
        self.drawing.as_ref().is_some_and(|drawing| {
            let (drawn, rows) = (&drawing.rows, &self.document.rows);
            drawn.len() == rows.len() && drawn.iter().zip(rows).all(|(a, b)| a.text == b.text)
        })
    }

    /// Finish what had to wait for the meaning of the lines.
    fn settle(&mut self) {
        let owed = self
            .owed
            .take()
            .and_then(|text| self.document.rows.iter().position(|r| r.text == text));
        if let Some(row) = owed
            && let Some(line) = self.lines.get(row)
            && !line.missing.is_empty()
        {
            let missing = line.missing.clone();
            // The equations of one system stay together.
            let row = line.system.iter().copied().max().unwrap_or(row);
            self.document.define(row, &missing);
            self.document.commit();
            // The first slider is ready for the arrow keys.
            self.selected.set(Some(row + 1));
            self.refresh();
            return;
        }
        let deep = is_deep(&self.lines, &self.document.rows);
        if !self.chosen && deep != self.deep && self.glide.is_none() {
            self.switch(deep);
        }
    }

    /// Change between plane and space, with a camera that starts or ends above the plane.
    fn switch(&mut self, deep: bool) {
        let above = |space: Space| Space {
            turn: 0.0,
            tilt: FRAC_PI_2,
            ..space
        };
        if deep {
            let usual = Space {
                turn: self.space.turn,
                tilt: self.space.tilt,
                ..Space::default()
            };
            let usual = if usual.tilt > 1.4 {
                Space::default()
            } else {
                usual
            };
            self.space = above(usual);
            self.deep = true;
            self.glide = Some(Glide {
                from: Stage::Space(self.space),
                to: Stage::Space(usual),
                passed: 0.0,
                duration: 0.6,
                flat: false,
            });
            self.fit = Some(Fit::Everything);
        } else {
            let from = self.space;
            self.glide = Some(Glide {
                from: Stage::Space(from),
                to: Stage::Space(above(from)),
                passed: 0.0,
                duration: 0.3,
                flat: true,
            });
        }
        self.shifted();
        self.touch(&[Layer::Buttons, Layer::Hints]);
    }

    fn glide_to(&mut self, goal: Stage, duration: f64) {
        // Finding a box for new things must not stop the camera on its way.
        if let (Some(glide), Stage::Space(goal)) = (&mut self.glide, goal)
            && let (Stage::Space(from), Stage::Space(to)) = (&mut glide.from, &mut glide.to)
            && !glide.flat
        {
            (from.center, from.half) = (goal.center, goal.half);
            *to = Space {
                turn: to.turn,
                tilt: to.tilt,
                ..goal
            };
            return;
        }
        self.glide = Some(Glide {
            from: self.stage(),
            to: goal,
            passed: 0.0,
            duration,
            flat: false,
        });
    }
    fn glide_on(&mut self, elapsed: f64) -> bool {
        let Some(glide) = &mut self.glide else {
            return false;
        };
        glide.passed += elapsed;
        let amount = ease(glide.passed / glide.duration);
        match (&glide.from, &glide.to) {
            (Stage::Plane(from), Stage::Plane(to)) => {
                self.view = from.between(to, amount).resized(self.size)
            }
            (Stage::Space(from), Stage::Space(to)) => self.space = from.between(to, amount),
            _ => {}
        }
        if glide.passed >= glide.duration {
            if glide.flat {
                self.deep = false;
                // Come back with the usual angle next time.
                self.space = Space::default();
                self.touch(&[Layer::Buttons, Layer::Hints]);
            }
            self.glide = None;
        }
        self.shifted();
        true
    }

    fn is_slider(&self, row: usize) -> bool {
        self.lines.get(row).is_some_and(|l| l.slider)
    }
    fn play_on(&mut self, elapsed: f64) -> bool {
        let Some(play) = &mut self.play else {
            return false;
        };
        let row = play.row;
        if let Some(slider) = self.document.slider(row, &self.lines) {
            play.share += if play.forward { elapsed } else { -elapsed } / SWEEP;
            if !(0.0..=1.0).contains(&play.share) {
                play.forward = play.share < 0.0;
                play.share = play.share.clamp(0.0, 1.0);
            }
            // Fine enough for smooth curves, without a flicker of digits.
            let steps = 400.0;
            let share = (play.share * steps).round() / steps;
            let value = slider.low + share * (slider.high - slider.low);
            self.document.set_number(
                row,
                plot_core::format::rounded(value, (slider.high - slider.low) / steps),
            );
            self.stale = true;
            self.align();
            self.touch(&[Layer::Graph, Layer::Found, Layer::List]);
            return true;
        }
        play.share += elapsed / TRANSFORMATION;
        let done = play.share >= 1.0;
        if done {
            self.play = None;
            self.touch(&[Layer::List]);
        }
        self.stale = true;
        self.touch(&[Layer::Graph]);
        !done
    }
    fn toggle_play(&mut self, row: usize) {
        if self.play.take().is_some_and(|p| p.row == row) {
            if self.is_slider(row) {
                self.document.commit();
            }
            self.refresh();
            return;
        }
        let share = self
            .document
            .slider(row, &self.lines)
            .map_or(0.0, |s| s.share());
        self.play = Some(Play {
            row,
            share,
            forward: share < 0.999,
        });
        self.refresh();
    }

    /// Lay out the list for its current content, if that has changed.
    pub fn arrange(&mut self) {
        if !self.dirty[Layer::List as usize] {
            return;
        }
        let before = self.room();
        let content = Content {
            document: &self.document,
            lines: &self.lines,
            editing: self.editing.as_ref().map(|e| e.row),
            unfinished: self
                .editing
                .as_ref()
                .is_some_and(|e| e.suggestions.is_open()),
            scroll: self.scroll.value,
            size: self.size,
        };
        self.list.arrange(&self.context, &content);
        if self.scroll.target > self.list.excess {
            self.scroll.target = self.list.excess;
        }
        if self.room() != before {
            self.touch(&[Layer::Graph, Layer::Hints]);
            self.stale |= self.deep;
        }
    }

    // ---- Window ----

    /// Lay out the list first, because the graph gets what it leaves.
    pub fn resize(&mut self, size: Spot, density: f64) {
        if size == self.size && density == self.density {
            return;
        }
        self.size = size;
        self.density = density;
        self.view = self.view.resized(size);
        if let Some(Glide {
            from: Stage::Plane(from),
            to: Stage::Plane(to),
            ..
        }) = &mut self.glide
        {
            (*from, *to) = (from.resized(size), to.resized(size));
        }
        if let Some(help) = &mut self.help {
            help.resize(&self.context, size);
        }
        self.stale = true;
        self.dirty = [true; Layer::ALL.len()];
        self.arrange();
        let clearing = self.clearing();
        if let Some(ring) = &mut self.ring {
            ring.stay(clearing);
        }
    }
    pub fn recolor(&mut self, palette: Palette) {
        self.palette = palette;
        self.stale = true;
        self.dirty = [true; Layer::ALL.len()];
    }
    pub fn density(&self) -> f64 {
        self.density
    }
    pub fn size(&self) -> Spot {
        self.size
    }
    pub fn take_wishes(&mut self) -> Vec<Wish> {
        std::mem::take(&mut self.wishes)
    }
    /// Where the entry for typing belongs, and whether the line is wrong.
    pub fn entry(&self) -> Option<Rect> {
        let editing = self.editing.as_ref()?;
        self.list.cards.get(editing.row)?.entry
    }
    pub fn title(&self) -> String {
        let first = self
            .document
            .rows
            .iter()
            .find(|r| !r.text.trim().is_empty());
        first.map_or_else(
            || "Plot".into(),
            |row| format!("{} – Plot", row.text.trim()),
        )
    }
    /// Everything that a picture of the graph needs.
    pub fn export(&self) -> crate::export::Export<'_> {
        let size = [self.room().width, self.size[1]];
        crate::export::Export {
            rows: &self.document.rows,
            stage: self.exported(),
            size,
            scale: 2.0,
            middle: size.map(|v| v / 2.0),
            palette: if self.paper {
                self.palette.paper()
            } else {
                self.palette
            },
            pi: self.pi,
            legend: true,
        }
    }
    /// The free part of the graph, without what lies below the list.
    fn exported(&self) -> Stage {
        let room = self.room();
        match self.stage() {
            Stage::Plane(view) => {
                let corner = |x: f64, y: f64| view.to_plane([x, y]);
                let (low, high) = (corner(room.x, room.bottom()), corner(room.right(), room.y));
                Stage::Plane(View::new(
                    (low[0], high[0]),
                    (low[1], high[1]),
                    [room.width, room.height],
                ))
            }
            space => space,
        }
    }
    pub fn is_empty(&self) -> bool {
        self.document.rows.is_empty()
    }
}
