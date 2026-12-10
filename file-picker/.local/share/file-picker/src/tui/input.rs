//! Query editing and the PDF picker's Vim key bindings.
use super::*;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Mode {
    #[default]
    Insert,
    Normal,
    PendingG,
    Leader,
}

impl Mode {
    pub(super) fn label(self) -> &'static str {
        if self == Self::Insert {
            "INSERT"
        } else {
            "NORMAL"
        }
    }

    pub(super) fn translate(&mut self, mut key: KeyEvent) -> Option<KeyEvent> {
        if key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
        {
            if *self == Self::PendingG {
                *self = Self::Normal;
            }
            if key.modifiers == KeyModifiers::CONTROL {
                key.code = match key.code {
                    KeyCode::Char('j') => KeyCode::Down,
                    KeyCode::Char('k') => KeyCode::Up,
                    code => code,
                };
            }
            return Some(key);
        }
        if *self == Self::Insert {
            if key.code == KeyCode::Esc {
                *self = Self::Normal;
                return None;
            }
            return Some(key);
        }
        let second_g = *self == Self::PendingG;
        *self = Self::Normal;
        key.code = match key.code {
            KeyCode::Char('i' | '/') => {
                *self = Self::Insert;
                return None;
            }
            KeyCode::Char(' ') => {
                *self = Self::Leader;
                return None;
            }
            KeyCode::Char('j') => KeyCode::Down,
            KeyCode::Char('k') => KeyCode::Up,
            KeyCode::Char('g') if second_g => KeyCode::Home,
            KeyCode::Char('g') => {
                *self = Self::PendingG;
                return None;
            }
            KeyCode::Char('G') => KeyCode::End,
            KeyCode::Char('q') => KeyCode::Esc,
            KeyCode::Char(_) => return None,
            code => code,
        };
        Some(key)
    }
}

pub(super) fn insert_text(query: &mut String, cursor: &mut usize, text: &str) {
    let text: String = text.chars().filter(|c| !c.is_control()).collect();
    query.insert_str(*cursor, &text);
    *cursor += text.len();
}

/// Returns true when the matcher needs a new query.
pub(super) fn edit(query: &mut String, cursor: &mut usize, key: KeyEvent) -> bool {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    let prefix = &query[..*cursor];
    match key.code {
        KeyCode::Left => *cursor = prefix.char_indices().last().map_or(0, |(i, _)| i),
        KeyCode::Right => *cursor += query[*cursor..].chars().next().map_or(0, char::len_utf8),
        KeyCode::Home => *cursor = 0,
        KeyCode::End => *cursor = query.len(),
        KeyCode::Char('e') if ctrl => *cursor = query.len(),
        KeyCode::Backspace | KeyCode::Char('h') if key.code == KeyCode::Backspace || ctrl => {
            if let Some((start, _)) = prefix.char_indices().last() {
                query.drain(start..*cursor);
                *cursor = start;
                return true;
            }
        }
        KeyCode::Delete if *cursor < query.len() => {
            query.remove(*cursor);
            return true;
        }
        KeyCode::Char('w') if ctrl => {
            let start = prefix
                .trim_end()
                .char_indices()
                .rev()
                .find(|(_, c)| c.is_whitespace())
                .map_or(0, |(i, c)| i + c.len_utf8());
            query.drain(start..*cursor);
            *cursor = start;
            return true;
        }
        KeyCode::Char('k') if ctrl => {
            query.truncate(*cursor);
            return true;
        }
        KeyCode::Char('l') if ctrl => {
            query.clear();
            *cursor = 0;
            return true;
        }
        KeyCode::Char(c)
            if !ctrl && !key.modifiers.contains(KeyModifiers::ALT) && !c.is_control() =>
        {
            query.insert(*cursor, c);
            *cursor += c.len_utf8();
            return true;
        }
        _ => {}
    }
    false
}

pub(super) struct QueryBar<'a> {
    pub text: &'a str,
    pub cursor: usize,
    pub mode: Option<Mode>,
    pub count: String,
    pub focused: bool,
}

impl QueryBar<'_> {
    pub fn draw(self, frame: &mut Frame, area: Rect, palette: Palette) {
        let title = match self.mode {
            Some(mode) => format!(" {} ", mode.label()),
            None => " Search ".into(),
        };
        let fits_on_top = title.len() + self.count.len() + 5 <= usize::from(area.width);
        let counter = Line::styled(
            format!(" {} ", self.count),
            Style::default().fg(palette.muted),
        )
        .right_aligned();
        let block = Block::bordered()
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(palette.border))
            .title(title);
        let block = if fits_on_top {
            block.title_top(counter)
        } else {
            block.title_bottom(counter)
        };
        let input = block.inner(area);
        let before = UnicodeWidthStr::width(&self.text[..self.cursor]);
        let column = before.min(input.width.saturating_sub(1) as usize);
        frame.render_widget(
            Paragraph::new(self.text)
                .scroll((0, (before - column).min(u16::MAX as usize) as u16))
                .block(block),
            area,
        );
        if self.focused && !input.is_empty() && self.mode.is_none_or(|mode| mode == Mode::Insert) {
            frame.set_cursor_position((input.x + column as u16, input.y));
        }
    }
}
