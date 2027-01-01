//! Single-line editing shared by the search bar and authentication prompts.
use crate::{draw, layout::Rect, text::Text, theme::Color};
use smithay_client_toolkit::seat::keyboard::Keysym;
use std::{cell::Cell, ops::Deref};
use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone, Debug, Default)]
pub struct LineEdit {
    value: String,
    // Byte offset at a grapheme boundary.
    caret: usize,
    // Keep the viewport still when clicking inside a long line.
    scroll: Cell<f32>,
}

impl From<&str> for LineEdit {
    fn from(value: &str) -> Self {
        Self {
            value: value.into(),
            caret: value.len(),
            scroll: Cell::default(),
        }
    }
}

impl Deref for LineEdit {
    type Target = str;

    fn deref(&self) -> &str {
        &self.value
    }
}

impl LineEdit {
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    pub fn take(&mut self) -> String {
        std::mem::take(self).value
    }

    fn previous(&self) -> usize {
        self[..self.caret]
            .grapheme_indices(true)
            .next_back()
            .map_or(0, |(i, _)| i)
    }

    fn next(&self) -> usize {
        self.caret
            + self[self.caret..]
                .graphemes(true)
                .next()
                .map_or(0, str::len)
    }

    pub fn move_caret(&mut self, key: Keysym) -> bool {
        self.caret = match key {
            Keysym::Left => self.previous(),
            Keysym::Right => self.next(),
            Keysym::Home => 0,
            Keysym::End => self.len(),
            _ => return false,
        };
        true
    }

    /// Return true only if the text changed and results need refreshing.
    pub fn edit(&mut self, key: Keysym, input: Option<&str>, limit: usize) -> bool {
        let (start, end, replacement) = match key {
            Keysym::BackSpace => (self.previous(), self.caret, ""),
            Keysym::Delete => (self.caret, self.next(), ""),
            _ => {
                let Some(value) = input else { return false };
                if self.len() + value.len() > limit || value.chars().any(char::is_control) {
                    return false;
                }
                (self.caret, self.caret, value)
            }
        };
        if start == end && replacement.is_empty() {
            return false;
        }
        self.value.replace_range(start..end, replacement);
        // An insertion or deletion can join the neighboring graphemes.
        let target = start + replacement.len();
        self.caret = self
            .grapheme_indices(true)
            .map(|(i, _)| i)
            .find(|&i| i >= target)
            .unwrap_or(self.len());
        true
    }
}

pub struct Field {
    pub clip: Rect,
    pub baseline: f32,
    pub size: f32,
    pub secret: bool,
}

impl Field {
    pub fn place(&self, line: &mut LineEdit, text: &mut Text, x: f32, scale: f32) {
        let mut left = (self.clip.x - line.scroll.get()) * scale;
        let x = x * scale;
        line.caret = line
            .grapheme_indices(true)
            .find_map(|(index, grapheme)| {
                let width = text.width(if self.secret { "•" } else { grapheme }, self.size * scale);
                let before = x < left + width * 0.5;
                left += width;
                before.then_some(index)
            })
            .unwrap_or(line.len());
    }

    pub fn draw(
        &self,
        line: &LineEdit,
        p: &mut tiny_skia::Pixmap,
        text: &mut Text,
        scale: f32,
        color: Color,
        caret: Option<Color>,
    ) {
        let masked;
        let (value, before) = if self.secret {
            masked = "•".repeat(line.graphemes(true).count());
            let bytes = "•".len() * line[..line.caret].graphemes(true).count();
            (&masked[..], &masked[..bytes])
        } else {
            (&line[..], &line[..line.caret])
        };
        let clip = self.clip.scale(scale);
        let size = self.size * scale;
        let baseline = self.baseline * scale;
        let position = text.width(before, size);
        let width = position + text.width(&value[before.len()..], size);
        let visible = (clip.w - 2.0 * scale).max(0.0);
        let scroll = (line.scroll.get() * scale)
            .min((width - visible).max(0.0))
            .clamp((position - visible).max(0.0), position);
        line.scroll.set(scroll / scale);
        let x = clip.x - scroll;
        text.draw_clipped(p, value, x, baseline, size, color, clip);
        if let Some(color) = caret {
            let thickness = (2.0 * scale).round().max(1.0);
            let rect = Rect::new(
                (x + position - thickness / 2.0).round(),
                (baseline - size - scale).round(),
                thickness,
                (size + 6.0 * scale).round(),
            );
            draw::rounded(p, rect, thickness / 2.0, color);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::Theme;
    use tiny_skia::Pixmap;

    #[test]
    fn editing_the_middle_keeps_the_suffix_and_respects_graphemes() {
        let mut line = LineEdit::from("ae\u{301}👩‍💻å");
        line.move_caret(Keysym::Home);
        assert!(!line.edit(Keysym::BackSpace, None, 256));
        line.move_caret(Keysym::Right);
        assert!(line.edit(Keysym::Delete, None, 256));
        line.move_caret(Keysym::Right);
        assert!(line.edit(Keysym::BackSpace, None, 256));
        assert!(line.edit(Keysym::b, Some("b"), 256));
        assert_eq!(&*line, "abå");
        line.move_caret(Keysym::End);
        assert!(!line.edit(Keysym::Delete, None, 256));
        line.move_caret(Keysym::Left);
        assert!(line.edit(Keysym::c, Some("c"), 256));
        assert_eq!(line.take(), "abcå");
        assert!(line.is_empty());
    }

    #[test]
    fn rejected_input_leaves_the_caret_in_place() {
        let mut line = LineEdit::from("ac");
        line.move_caret(Keysym::Left);
        assert!(!line.edit(Keysym::a, Some("å"), 3));
        assert!(!line.edit(Keysym::Return, Some("\n"), 3));
        assert!(line.edit(Keysym::b, Some("b"), 3));
        assert_eq!(&*line, "abc");
    }

    #[test]
    fn clicking_a_scrolled_field_uses_the_rendered_glyph_positions() {
        let theme = Theme::default();
        let mut text = Text::new(&theme.font).unwrap();
        let mut p = Pixmap::new(240, 100).unwrap();
        let field = Field {
            clip: Rect::new(10.0, 0.0, 80.0, 40.0),
            baseline: 24.0,
            size: 13.0,
            secret: false,
        };
        for s in [1.0, 1.25, 2.0] {
            let mut line = LineEdit::from("abcdefghijklmnop");
            field.draw(
                &line,
                &mut p,
                &mut text,
                s,
                theme.text(),
                Some(theme.blue()),
            );
            let scroll = line.scroll.get();
            assert!(scroll > 0.0);
            let x = field.clip.x + text.width("abcdefghij", field.size * s) / s - scroll;
            field.place(&mut line, &mut text, x, s);
            assert_eq!(line.caret, 10);
            field.draw(
                &line,
                &mut p,
                &mut text,
                s,
                theme.text(),
                Some(theme.blue()),
            );
            assert!((line.scroll.get() - scroll).abs() < 0.01);
            line.edit(Keysym::x, Some("x"), 256);
            assert_eq!(&*line, "abcdefghijxklmnop");
            line.move_caret(Keysym::Home);
            field.draw(
                &line,
                &mut p,
                &mut text,
                s,
                theme.text(),
                Some(theme.blue()),
            );
            assert_eq!(line.scroll.get(), 0.0);
        }
    }

    #[test]
    fn secret_fields_draw_and_hit_test_only_bullets() {
        let theme = Theme::default();
        let mut text = Text::new(&theme.font).unwrap();
        let mut field = Field {
            clip: Rect::new(10.0, 0.0, 80.0, 40.0),
            baseline: 24.0,
            size: 13.0,
            secret: true,
        };
        let mut line = LineEdit::from("e\u{301}ø");
        let x = field.clip.x + text.width("•", field.size);
        field.place(&mut line, &mut text, x, 1.0);
        assert_eq!(line.caret, "e\u{301}".len());
        let mut masked = Pixmap::new(100, 40).unwrap();
        field.draw(
            &line,
            &mut masked,
            &mut text,
            1.0,
            theme.text(),
            Some(theme.blue()),
        );
        field.secret = false;
        let mut bullets = LineEdit::from("••");
        bullets.move_caret(Keysym::Left);
        let mut expected = Pixmap::new(100, 40).unwrap();
        field.draw(
            &bullets,
            &mut expected,
            &mut text,
            1.0,
            theme.text(),
            Some(theme.blue()),
        );
        assert!(masked.data() == expected.data());
    }
}
