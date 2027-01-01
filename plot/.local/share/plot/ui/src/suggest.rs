//! Functions that fit to what is being typed.
use crate::{
    paint::{self, Rect, Style, Text, ink},
    theme::Palette,
};
use gtk::{cairo, pango};
use plot_core::{
    functions::{self, Function},
    view::Spot,
};

const MOST: usize = 5;
const ROW: f64 = 26.0;
const PADDING: f64 = 5.0;

struct Item {
    function: &'static Function,
    usage: Text,
    about: Text,
}

#[derive(Default)]
pub struct Suggestions {
    items: Vec<Item>,
    chosen: Option<usize>,
    /// Where the word begins that a suggestion replaces. Without one, the item only
    /// explains the function around the cursor.
    word: Option<usize>,
}

fn is_part(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// The name of the function whose parentheses surround the end of a text.
fn around(text: &str) -> Option<&str> {
    let mut depth = 0;
    let open = text.char_indices().rev().find(|(_, c)| {
        depth += match c {
            ')' => 1,
            '(' => -1,
            _ => 0,
        };
        depth < 0
    });
    let before = &text[..open?.0];
    Some(&before[word_start(before)..])
}
fn word_start(text: &str) -> usize {
    text.char_indices()
        .rev()
        .take_while(|(_, c)| is_part(*c))
        .last()
        .map_or(text.len(), |(at, _)| at)
}

impl Suggestions {
    pub fn update(&mut self, context: &pango::Context, text: &str, cursor: usize) {
        (self.items, self.chosen, self.word) = (vec![], None, None);
        let Some(before) = text.get(..cursor) else {
            return;
        };
        let start = word_start(before);
        let word = &before[start..];
        let mut found = vec![];
        // One letter is more likely a variable than the beginning of a name.
        if word.chars().count() > 1 && !word.starts_with(|c: char| c.is_ascii_digit()) {
            found = functions::complete(word);
        }
        let called = text[cursor..].starts_with('(');
        if !found.is_empty() && !called {
            self.word = Some(start);
        } else {
            found = around(before)
                .and_then(functions::find)
                .into_iter()
                .collect();
        }
        found.truncate(MOST);
        self.items = found
            .into_iter()
            .map(|function| Item {
                function,
                usage: Text::new(context, function.usage, Style::code(12.0)),
                about: Text::new(context, function.about, Style::new(11.5)),
            })
            .collect();
    }

    /// Choose another suggestion. Returns false when there is none in that direction.
    pub fn turn(&mut self, down: bool) -> bool {
        if self.word.is_none() || self.items.is_empty() || self.chosen.is_none() && !down {
            return false;
        }
        let last = self.items.len() - 1;
        self.chosen = match self.chosen {
            None => Some(0),
            Some(0) if !down => None,
            Some(i) => Some(if down { (i + 1).min(last) } else { i - 1 }),
        };
        true
    }
    pub fn choose(&mut self, index: usize) {
        self.chosen = Some(index);
    }
    pub fn is_open(&self) -> bool {
        self.word.is_some() && !self.items.is_empty()
    }
    /// The text with the suggestion in it, and where the cursor goes.
    pub fn accept(&self, text: &str, cursor: usize, first: bool) -> Option<(String, usize)> {
        let start = self.word?;
        let item = self.items.get(self.chosen.or(first.then_some(0))?)?;
        let typed = &text[start..cursor];
        let name = item
            .function
            .names
            .iter()
            .find(|n| n.starts_with(typed))
            .unwrap_or(&item.function.names[0]);
        let head = format!("{}{name}(", &text[..start]);
        let cursor = head.len();
        Some((head + &text[start + typed.len()..], cursor))
    }

    pub fn bounds(&self, card: Rect) -> Option<Rect> {
        let usage = self.items.iter().map(|i| i.usage.width).fold(0.0, f64::max);
        let width = self.items.iter().map(|i| i.about.width).fold(0.0, f64::max) + usage + 46.0;
        let height = ROW * self.items.len() as f64 + 2.0 * PADDING;
        (!self.items.is_empty())
            .then(|| Rect::new(card.x + 24.0, card.bottom() + 4.0, width, height))
    }
    pub fn covers(&self, card: Rect, at: Spot) -> bool {
        self.bounds(card).is_some_and(|b| b.contains(at[0], at[1]))
    }
    pub fn at(&self, card: Rect, at: Spot) -> Option<usize> {
        let bounds = self
            .bounds(card)
            .filter(|_| self.covers(card, at) && self.word.is_some())?;
        Some((((at[1] - bounds.y - PADDING) / ROW).max(0.0) as usize).min(self.items.len() - 1))
    }

    pub fn draw(&self, cr: &cairo::Context, palette: &Palette, card: Rect) {
        let Some(bounds) = self.bounds(card) else {
            return;
        };
        paint::shadow(cr, bounds, 11.0);
        paint::rounded(cr, bounds, 11.0);
        ink(cr, palette.surface(), 0.98);
        let _ = cr.fill_preserve();
        ink(cr, palette.ink, 0.12);
        cr.set_line_width(1.0);
        let _ = cr.stroke();
        let usage = self.items.iter().map(|i| i.usage.width).fold(0.0, f64::max);
        for (i, item) in self.items.iter().enumerate() {
            let row = Rect::new(
                bounds.x + PADDING,
                bounds.y + PADDING + ROW * i as f64,
                bounds.width - 2.0 * PADDING,
                ROW,
            );
            let chosen = self.chosen == Some(i);
            let on = if chosen {
                palette.on(palette.accent)
            } else {
                palette.ink
            };
            if chosen {
                paint::rounded(cr, row, 7.0);
                ink(cr, palette.accent, 1.0);
                let _ = cr.fill();
            }
            ink(cr, on, 0.95);
            item.usage.left(cr, row.x + 9.0, row.middle());
            ink(cr, on, if chosen { 0.9 } else { 0.66 });
            item.about.left(cr, row.x + usage + 27.0, row.middle());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gtk::pango::prelude::*;

    fn suggest(text: &str) -> Suggestions {
        let context = pangocairo::FontMap::default().create_context();
        let mut suggestions = Suggestions::default();
        suggestions.update(&context, text, text.len());
        suggestions
    }

    #[test]
    fn words_complete_and_calls_explain() {
        let typed = suggest("2 inte");
        assert!(typed.is_open());
        assert_eq!(
            typed.accept("2 inte", 6, false),
            None,
            "Enter finishes the line instead"
        );
        assert_eq!(
            typed.accept("2 inte", 6, true),
            Some(("2 integral(".into(), 11))
        );
        let mut open = suggest("de");
        assert!(!open.turn(false) && open.turn(true));
        assert!(open.accept("de", 2, false).is_some());
        let inside = suggest("1 + det(inv(A), ");
        assert!(!inside.is_open() && inside.items[0].function.names[0] == "det");
        for text in ["", "x", "a = 2", "sin(x) ", "123"] {
            assert!(suggest(text).items.is_empty(), "{text}");
        }
    }
}
