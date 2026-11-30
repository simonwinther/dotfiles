//! Space-prefixed PDF picker commands and their on-screen menu.
use super::Palette;
use crossterm::event::KeyCode;
use ratatui::{
    Frame,
    layout::Rect,
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Block, BorderType, Clear},
};

#[derive(Clone, Copy)]
pub(super) enum View {
    Files,
    Contents,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Action {
    Edit,
    Files,
    Contents,
    Open,
    CopyPath,
    Refresh,
    Sort,
    Close,
}

type Binding = (char, &'static str, Action);

impl View {
    fn bindings(self) -> &'static [Binding] {
        use Action::*;
        match self {
            Self::Files => &[
                ('f', "Filter filenames", Edit),
                ('s', "Search contents", Contents),
                ('o', "Open PDF", Open),
                ('y', "Copy path", CopyPath),
                ('r', "Refresh", Refresh),
                ('t', "Change sort", Sort),
                ('q', "Close picker", Close),
            ],
            Self::Contents => &[
                ('/', "Edit search", Edit),
                ('f', "Find by filename", Files),
                ('o', "Open page", Open),
                ('y', "Copy path", CopyPath),
                ('q', "Close picker", Close),
            ],
        }
    }
}

pub(super) fn action(view: View, key: KeyCode) -> Option<Action> {
    let KeyCode::Char(key) = key else {
        return None;
    };
    view.bindings()
        .iter()
        .find(|(binding, _, _)| *binding == key)
        .map(|(_, _, action)| *action)
}

pub(super) fn draw(frame: &mut Frame, bounds: Rect, view: View, palette: Palette) {
    if bounds.is_empty() {
        return;
    }
    let bindings = view.bindings();
    let longest = bindings
        .iter()
        .map(|(_, label, _)| label.len())
        .max()
        .unwrap() as u16;
    let cell_width = longest + 5;
    let columns = if bounds.width >= 2 * cell_width + 2 {
        2
    } else {
        1
    };
    let rows = (bindings.len() as u16).div_ceil(columns);
    let height = (rows + 2).min(bounds.height);
    let popup = Rect::new(
        bounds.x,
        bounds.bottom() - height,
        (columns * cell_width + 2).min(bounds.width),
        height,
    );
    let base = Style::default().bg(palette.bg).fg(palette.fg);
    let accent = Style::default()
        .fg(palette.accent)
        .add_modifier(Modifier::BOLD);
    frame.render_widget(Clear, popup);
    let content = if popup.height >= 3 && popup.width >= 5 {
        let block = Block::bordered()
            .border_type(BorderType::Rounded)
            .title(" PDF actions ")
            .border_style(Style::default().fg(palette.border))
            .title_style(accent)
            .style(base);
        let inner = block.inner(popup);
        frame.render_widget(block, popup);
        inner
    } else {
        frame.render_widget(Block::default().style(base), popup);
        popup
    };

    // In a short split, fit all keys first and let Ratatui clip long labels.
    let columns = columns
        .max((bindings.len() as u16).div_ceil(content.height))
        .min(content.width);
    let width = content.width / columns;
    for (index, (key, label, _)) in bindings
        .iter()
        .take(usize::from(columns) * usize::from(content.height))
        .enumerate()
    {
        let index = index as u16;
        let cell = Rect::new(
            content.x + index % columns * width,
            content.y + index / columns,
            width,
            1,
        );
        frame.render_widget(
            Line::from(vec![
                Span::styled(key.to_string(), accent),
                Span::raw("  "),
                Span::raw(*label),
            ])
            .style(base),
            cell,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::{Terminal, backend::TestBackend, style::Color};

    #[test]
    fn menu_lists_only_commands_available_in_the_current_view() {
        assert_eq!(
            action(View::Files, KeyCode::Char('s')),
            Some(Action::Contents)
        );
        assert_eq!(
            action(View::Contents, KeyCode::Char('f')),
            Some(Action::Files)
        );
        assert_eq!(action(View::Contents, KeyCode::Char('r')), None);
        let palette = Palette {
            bg: Color::Black,
            fg: Color::White,
            accent: Color::Green,
            muted: Color::Gray,
            selected: Color::DarkGray,
            border: Color::Gray,
        };
        for view in [View::Files, View::Contents] {
            let mut terminal = Terminal::new(TestBackend::new(40, 12)).unwrap();
            let pane = Rect::new(0, 0, 21, 12);
            terminal.draw(|f| draw(f, pane, view, palette)).unwrap();
            let buffer = terminal.backend().buffer();
            let rows: Vec<String> = (0..12)
                .map(|y| (0..21).map(|x| buffer[(x, y)].symbol()).collect())
                .collect();
            for (key, label, command) in view.bindings() {
                assert_eq!(action(view, KeyCode::Char(*key)), Some(*command));
                assert!(
                    rows.iter()
                        .any(|row| row.contains(&format!("{key}  {label}")))
                );
            }
            assert!((0..12).all(|y| (21..40).all(|x| buffer[(x, y)].symbol() == " ")));
        }
    }
}
