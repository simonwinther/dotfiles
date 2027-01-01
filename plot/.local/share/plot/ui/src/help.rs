//! A sheet over the graph with examples, keys and every function.
use crate::{
    paint::{self, Rect, Style, Text, ink},
    theme::Palette,
    typeset::{Math, Setter},
};
use gtk::{cairo, gdk, pango};
use plot_core::{
    functions::{FUNCTIONS, Function, Group},
    syntax,
    view::Spot,
};

const ROW: f64 = 34.0;
const TAB: f64 = 34.0;
const SIDE: f64 = 150.0;
const HEAD: f64 = 58.0;
const PADDING: f64 = 14.0;

/// What to see, and the formulas that show it.
const EXAMPLES: [(&str, &str); 23] = [
    ("Function and slope", "f(x) = x^3 - 3x, f'(x)"),
    (
        "Area below a curve",
        "f(x) = sin(x) + 1, integral(f, 0, pi)",
    ),
    (
        "Where curves meet",
        "f(x) = x^2, g(x) = x + 2, intersect(f, g), area(f, g)",
    ),
    ("Tangent on a slider", "f(x) = x^2/4, tangent(f, a)"),
    ("Taylor polynomial", "f(x) = cos(x), taylor(f, 0, 4)"),
    ("Part of a function", "x^2 {-1 < x < 2}"),
    ("Different cases", "-x if x < 0 else x^2"),
    ("Circle and region", "x^2 + y^2 = 9, y > x"),
    ("Polar curve", "r = 1 + cos(θ)"),
    ("Path over time", "(3 cos(t), 2 sin(2t))"),
    ("Two vectors", "u = (3, 1), v = (1, 2), u + v, angle(u, v)"),
    ("What a matrix does", "A = [1, 1; 0, 1], v = (1, 2), A v"),
    ("Eigenvectors", "A = [2, 1; 1, 2], eigenvectors(A)"),
    (
        "Characteristic polynomial",
        "A = [2, 1; 1, 2], det(A - x I)",
    ),
    (
        "Linear equations",
        "2x + y = 3, x - y = 0, solve(2x + y = 3, x - y = 0)",
    ),
    ("Vector field", "[-y, x]"),
    ("Differential equation", "y' = x - y, ode(x - y, (0, 1))"),
    (
        "System of equations",
        "A = [0, 1; -1, -0.4], x' = A x, ode(A, (3, 0))",
    ),
    ("Pendulum", "θ' = ω, ω' = -sin(θ)"),
    ("Surface", "z = sin(x) cos(y)"),
    (
        "Where surfaces meet",
        "f(x, y) = x^2 + y^2, g(x, y) = x + 4, intersect(f, g)",
    ),
    (
        "Vectors in space",
        "u = (1, 2, 1), v = (2, 0, 1), cross(u, v)",
    ),
    (
        "Line through data",
        "d = {(1, 1), (2, 3), (3, 4), (4, 6)}, fit(d, 1)",
    ),
];

const KEYS: [(&str, &str); 26] = [
    ("Type", "Start a formula"),
    ("Enter", "Finish or edit a formula"),
    ("Tab", "Complete a name, or change between 2D and 3D"),
    ("Esc", "Go back, and close at last"),
    ("Space", "Show actions"),
    ("↑ ↓", "Select a formula"),
    ("Ctrl ↑ ↓", "Select the next formula as well"),
    ("Ctrl A", "Select all formulas"),
    ("← →", "Move a slider"),
    ("Delete", "Remove a formula"),
    ("Shift ↑ ↓ ← →", "Move or turn the view"),
    ("Home", "Reset the view"),
    ("Ctrl 0", "Fit everything"),
    ("Ctrl + −", "Zoom"),
    ("Ctrl Z", "Undo"),
    ("Ctrl Shift Z", "Redo"),
    ("Ctrl C", "Copy the formula or the picture"),
    ("Ctrl V", "Paste formulas"),
    ("Ctrl D", "Duplicate a formula"),
    ("Ctrl H", "Hide a formula"),
    ("Ctrl S", "Export"),
    ("Ctrl N  Ctrl O", "Start or open a sheet"),
    ("Shift click", "Select several, to use them together"),
    ("Double click", "Edit a curve, or add a point"),
    ("Right click", "Show actions there, and flick to choose one"),
    ("Shift or Ctrl and wheel", "Stretch one axis"),
];

#[derive(Clone, Debug, PartialEq)]
pub enum Pick {
    /// Add these formulas.
    Add(&'static str),
    /// Start a formula with this function.
    Write(&'static str),
}

struct Entry {
    left: Text,
    right: Result<Math, Text>,
    pick: Option<Pick>,
}

pub struct Help {
    bounds: Rect,
    tab: usize,
    query: String,
    entries: Vec<Entry>,
    /// Where the second column begins.
    column: f64,
    scroll: f64,
    hover: Option<usize>,
}

fn tabs() -> impl Iterator<Item = &'static str> {
    ["Examples", "Keys"]
        .into_iter()
        .chain(Group::ALL.iter().map(|(_, name)| *name))
}

impl Help {
    pub fn new(context: &pango::Context, size: Spot) -> Self {
        let mut help = Self {
            bounds: Rect::default(),
            tab: 0,
            query: String::new(),
            entries: vec![],
            column: 0.0,
            scroll: 0.0,
            hover: None,
        };
        help.resize(context, size);
        help
    }
    pub fn resize(&mut self, context: &pango::Context, size: Spot) {
        let (width, height) = ((size[0] - 40.0).min(820.0), (size[1] - 40.0).min(580.0));
        self.bounds = Rect::centered(
            size[0] / 2.0,
            size[1] / 2.0,
            width.max(200.0),
            height.max(160.0),
        );
        self.fill(context);
    }

    fn list(&self) -> Rect {
        let b = self.bounds;
        Rect::new(
            b.x + SIDE + PADDING,
            b.y + HEAD,
            b.width - SIDE - 2.0 * PADDING,
            b.height - HEAD - 8.0,
        )
    }

    fn fill(&mut self, context: &pango::Context) {
        let (query, tab) = (self.query.to_lowercase(), self.tab);
        let label = |text: &str| Text::new(context, text, Style::medium(12.5));
        let setter = Setter { context, digits: 6 };
        let function = |f: &'static Function| Entry {
            left: Text::new(context, f.usage, Style::code(12.0)),
            right: Err(Text::new(context, f.about, Style::new(12.0))),
            pick: Some(Pick::Write(f.names[0])),
        };
        let example = |(about, formulas): &(&'static str, &'static str)| {
            let known = |name: &str| {
                formulas
                    .contains(&format!("{name}(x) ="))
                    .then_some(syntax::Sort::Function)
            };
            let parts = syntax::split(formulas).into_iter().filter_map(|text| {
                syntax::parse(&text, &known, true)
                    .ok()
                    .map(|s| setter.statement(&s, 14.0))
            });
            Entry {
                left: label(about),
                right: parts
                    .reduce(|a, b| a.then(20.0, b))
                    .ok_or_else(|| label(formulas)),
                pick: Some(Pick::Add(formulas)),
            }
        };
        let has = |text: &str| text.to_lowercase().contains(&query);
        self.entries = if !query.is_empty() {
            let mut found: Vec<&Function> = FUNCTIONS
                .iter()
                .filter(|f| has(f.usage) || has(f.about) || f.names.iter().any(|n| has(n)))
                .collect();
            // Names say more than explanations.
            found.sort_by_key(|f| !f.names.iter().any(|n| n.starts_with(&query)));
            let examples = EXAMPLES
                .iter()
                .filter(|(about, formulas)| has(about) || has(formulas));
            found
                .into_iter()
                .map(function)
                .chain(examples.map(example))
                .collect()
        } else if tab == 0 {
            EXAMPLES.iter().map(example).collect()
        } else if tab == 1 {
            KEYS.iter()
                .map(|(key, does)| Entry {
                    left: label(key),
                    right: Err(Text::new(context, does, Style::new(12.0))),
                    pick: None,
                })
                .collect()
        } else {
            let group = Group::ALL[tab - 2].0;
            FUNCTIONS
                .iter()
                .filter(|f| f.group == group)
                .map(function)
                .collect()
        };
        let widest = self
            .entries
            .iter()
            .map(|e| e.left.width)
            .fold(0.0, f64::max);
        self.column = (widest + 34.0).min(0.62 * self.list().width);
        self.hover = None;
        self.scroll(-self.scroll);
    }

    /// Forget the search. Returns false if there was none.
    pub fn clear(&mut self) -> bool {
        !std::mem::take(&mut self.query).is_empty()
    }
    /// Use a key, which may pick something.
    pub fn key(&mut self, context: &pango::Context, key: gdk::Key, control: bool) -> Option<Pick> {
        use gdk::Key;
        let count = self.entries.len();
        let turn = |tab: usize, by: usize| (tab + by) % tabs().count();
        match key {
            Key::Return | Key::KP_Enter => {
                return self.entries.get(self.hover.unwrap_or(0))?.pick.clone();
            }
            Key::Up | Key::Down if count > 0 => {
                let next = match self.hover {
                    None => 0,
                    Some(i) => {
                        if key == Key::Down {
                            (i + 1).min(count - 1)
                        } else {
                            i.saturating_sub(1)
                        }
                    }
                };
                self.hover = Some(next);
                let (top, height) = (ROW * next as f64, self.list().height);
                self.scroll = self.scroll.min(top).max(top + ROW - height);
                return None;
            }
            Key::Page_Down | Key::Page_Up => {
                let page = self.list().height - ROW;
                self.scroll(if key == Key::Page_Down { page } else { -page });
                return None;
            }
            Key::Tab | Key::Right => (self.tab, self.query) = (turn(self.tab, 1), String::new()),
            Key::ISO_Left_Tab | Key::Left => {
                (self.tab, self.query) = (turn(self.tab, tabs().count() - 1), String::new())
            }
            Key::BackSpace => {
                self.query.pop();
            }
            Key::Escape => {}
            _ => {
                let letter = key
                    .to_unicode()
                    .filter(|c| !c.is_control() && !control && self.query.len() < 40);
                // Asking for help twice must not search for a question mark.
                self.query.extend(letter.filter(|c| *c != '?'));
            }
        }
        self.fill(context);
        None
    }
    pub fn scroll(&mut self, by: f64) {
        let excess = (ROW * self.entries.len() as f64 - self.list().height).max(0.0);
        self.scroll = (self.scroll + by).clamp(0.0, excess);
    }

    fn tab_at(&self, at: Spot) -> Option<usize> {
        let (x, y) = (at[0] - self.bounds.x - 8.0, at[1] - self.bounds.y - PADDING);
        let inside = (0.0..SIDE).contains(&x) && y >= 0.0;
        Some((y / TAB) as usize).filter(|tab| inside && *tab < tabs().count())
    }
    fn entry_at(&self, at: Spot) -> Option<usize> {
        let list = self.list();
        let index = (at[1] - list.y + self.scroll) / ROW;
        Some(index as usize).filter(|i| list.contains(at[0], at[1]) && *i < self.entries.len())
    }
    pub fn motion(&mut self, at: Spot) -> bool {
        let hover = self.entry_at(at);
        std::mem::replace(&mut self.hover, hover) != hover
    }
    /// Nothing means outside, and an empty answer means that something else was pressed.
    pub fn press(&mut self, context: &pango::Context, at: Spot) -> Option<Option<Pick>> {
        if !self.bounds.contains(at[0], at[1]) {
            return None;
        }
        if let Some(tab) = self.tab_at(at) {
            (self.tab, self.query) = (tab, String::new());
            self.fill(context);
        }
        Some(self.entry_at(at).and_then(|i| self.entries[i].pick.clone()))
    }

    pub fn bounds(&self) -> Rect {
        self.bounds.grown(40.0)
    }
    pub fn draw(&self, cr: &cairo::Context, context: &pango::Context, palette: &Palette) {
        let b = self.bounds;
        paint::shadow(cr, b, 15.0);
        paint::rounded(cr, b, 15.0);
        ink(cr, palette.surface(), 0.985);
        let _ = cr.fill_preserve();
        ink(cr, palette.ink, 0.1);
        cr.set_line_width(1.0);
        let _ = cr.stroke();
        for (i, name) in tabs().enumerate() {
            let row = Rect::new(
                b.x + 8.0,
                b.y + PADDING + TAB * i as f64,
                SIDE - 8.0,
                TAB - 4.0,
            );
            let chosen = i == self.tab && self.query.is_empty();
            if chosen {
                paint::rounded(cr, row, 9.0);
                ink(cr, palette.accent, 1.0);
                let _ = cr.fill();
            }
            ink(
                cr,
                if chosen {
                    palette.on(palette.accent)
                } else {
                    palette.ink
                },
                if chosen { 1.0 } else { 0.85 },
            );
            Text::new(
                context,
                name,
                if chosen {
                    Style::semibold(12.5)
                } else {
                    Style::medium(12.5)
                },
            )
            .left(cr, row.x + 12.0, row.middle());
        }
        let list = self.list();
        let head = b.y + PADDING + TAB / 2.0;
        let (text, alpha) = if self.query.is_empty() {
            ("Type to search", 0.5)
        } else {
            (self.query.as_str(), 0.95)
        };
        ink(cr, palette.ink, alpha);
        let title = Text::within(context, text, Style::medium(15.0), list.width);
        title.left(cr, list.x + 10.0, head - 2.0);
        if !self.query.is_empty() {
            ink(cr, palette.accent, 1.0);
            cr.rectangle(list.x + 12.0 + title.width, head - 11.0, 1.5, 18.0);
            let _ = cr.fill();
        }
        let _ = cr.save();
        cr.rectangle(list.x, list.y, list.width, list.height);
        cr.clip();
        if self.entries.is_empty() {
            ink(cr, palette.ink, 0.66);
            Text::new(context, "Nothing found", Style::new(12.5)).left(
                cr,
                list.x + 10.0,
                list.y + ROW / 2.0,
            );
        }
        for (i, entry) in self.entries.iter().enumerate() {
            let row = Rect::new(
                list.x,
                list.y + ROW * i as f64 - self.scroll,
                list.width,
                ROW,
            );
            if !row.meets(&list) {
                continue;
            }
            let hot = self.hover == Some(i) && entry.pick.is_some();
            if hot {
                paint::rounded(
                    cr,
                    Rect {
                        height: ROW - 2.0,
                        ..row
                    },
                    9.0,
                );
                ink(cr, palette.ink, 0.08);
                let _ = cr.fill();
            }
            let y = row.middle() - 1.0;
            ink(cr, palette.ink, 0.95);
            entry.left.left(cr, row.x + 10.0, y);
            let x = row.x + 10.0 + self.column;
            match &entry.right {
                Ok(math) => {
                    let room = row.right() - x - 10.0;
                    let _ = cr.save();
                    cr.translate(x, y);
                    let scale = (room / math.width)
                        .min((ROW - 4.0) / math.height())
                        .min(1.0);
                    cr.scale(scale, scale);
                    ink(cr, palette.ink, 0.85);
                    math.draw(cr, 0.0, (math.above - math.below) / 2.0);
                    let _ = cr.restore();
                }
                Err(text) => {
                    ink(cr, palette.ink, 0.72);
                    text.left(cr, x, y);
                }
            }
        }
        let _ = cr.restore();
        let whole = ROW * self.entries.len() as f64;
        if whole > list.height {
            let (top, share) = (self.scroll / whole, list.height / whole);
            paint::rounded(
                cr,
                Rect::new(
                    b.right() - 9.0,
                    list.y + top * list.height,
                    4.0,
                    share * list.height,
                ),
                2.0,
            );
            ink(cr, palette.ink, 0.22);
            let _ = cr.fill();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gtk::pango::prelude::*;
    use plot_core::sheet::evaluate;

    #[test]
    fn every_example_works() {
        for (about, formulas) in EXAMPLES {
            let texts = syntax::split(formulas);
            let lines = evaluate(&texts, [(-10.0, 10.0); 3], true);
            for (text, line) in texts.iter().zip(&lines) {
                assert_eq!(line.problem, None, "{about}: {text}");
            }
            assert!(
                lines
                    .iter()
                    .any(|l| !l.objects.is_empty() || l.shown.is_some()),
                "{about}"
            );
        }
    }

    #[test]
    fn everything_is_found_by_name_and_by_meaning() {
        let context = pangocairo::FontMap::default().create_context();
        let mut help = Help::new(&context, [1000.0, 700.0]);
        assert_eq!(
            help.key(&context, gdk::Key::Return, false),
            Some(Pick::Add(EXAMPLES[0].1))
        );
        for letter in "eigenval".chars() {
            assert_eq!(
                help.key(
                    &context,
                    gdk::Key::from_name(letter.to_string()).unwrap(),
                    false
                ),
                None
            );
        }
        assert_eq!(
            help.key(&context, gdk::Key::Return, false),
            Some(Pick::Write("eigenvalues"))
        );
        assert!(help.clear() && !help.clear());
        for _ in 0..tabs().count() {
            help.key(&context, gdk::Key::Tab, false);
            assert!(help.entries.len() > 5, "{}", help.tab);
        }
        assert_eq!(help.press(&context, [1.0, 1.0]), None);
    }
}
