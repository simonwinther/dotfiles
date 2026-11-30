//! Space-prefixed PDF picker commands and their on-screen menu.
use super::{Palette, SelectionAction};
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
    PdfFiles,
    AllFiles,
    Contents,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Action {
    Contents,
    BrowseAll,
    Select(SelectionAction),
    IncludeHidden,
    WholeComputer,
    Refresh,
    Sort,
}

type Binding = (char, &'static str, Action);

impl View {
    fn bindings(self) -> &'static [Binding] {
        use Action::*;
        match self {
            Self::PdfFiles => &[
                ('s', "Search contents", Contents),
                ('a', "Browse all files", BrowseAll),
                ('c', "Copy PDF", Select(SelectionAction::Copy)),
                ('y', "Copy path", Select(SelectionAction::Path)),
                ('r', "Refresh", Refresh),
                ('t', "Change sort", Sort),
            ],
            Self::Contents => &[
                ('c', "Copy PDF", Select(SelectionAction::Copy)),
                ('y', "Copy path", Select(SelectionAction::Path)),
            ],
            Self::AllFiles => &[
                ('o', "Open selection", Select(SelectionAction::Open)),
                ('g', "Drag selection", Select(SelectionAction::Drag)),
                ('y', "Copy path", Select(SelectionAction::Path)),
                ('r', "Refresh scope", Refresh),
                ('t', "Change sort", Sort),
                ('h', "Include hidden files", IncludeHidden),
                ('w', "Search whole PC", WholeComputer),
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

/// Reserve the menu's rows at the bottom so it cannot obscure files or page images.
pub(super) fn footer_layout(
    bounds: Rect,
    lines: u16,
    menu: Option<View>,
) -> (Rect, Rect, Option<Rect>) {
    let popup = menu.map(|view| {
        let bindings = view.bindings();
        let cell_width = bindings
            .iter()
            .map(|(_, label, _)| label.len() as u16 + 5)
            .max()
            .unwrap();
        let columns = if bindings.len() > 1 && bounds.width >= 2 * cell_width + 2 {
            2
        } else {
            1
        };
        let width = (columns * cell_width + 2).min(bounds.width);
        let height = ((bindings.len() as u16).div_ceil(columns) + 2).min(bounds.height);
        Rect::new(
            bounds.right() - width,
            bounds.bottom() - height,
            width,
            height,
        )
    });
    let footer_height = lines.min(bounds.height);
    let reserved = popup.map_or(footer_height, |r| footer_height.max(r.height));
    let main = Rect {
        height: bounds.height - reserved,
        ..bounds
    };
    let text_width = popup.map_or(bounds.width, |r| (r.x - bounds.x).saturating_sub(1));
    let text = Rect::new(
        bounds.x,
        bounds.bottom() - footer_height,
        text_width,
        footer_height,
    );
    (main, text, popup)
}

pub(super) fn draw(frame: &mut Frame, popup: Rect, view: View, palette: Palette) {
    if popup.is_empty() {
        return;
    }
    let bindings = view.bindings();
    let base = Style::default().bg(palette.bg).fg(palette.fg);
    let accent = Style::default()
        .fg(palette.accent)
        .add_modifier(Modifier::BOLD);
    frame.render_widget(Clear, popup);
    let content = if popup.height >= 3 && popup.width >= 5 {
        let block = Block::bordered()
            .border_type(BorderType::Rounded)
            .title(match view {
                View::AllFiles => " File actions ",
                _ => " PDF actions ",
            })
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
    let columns = (bindings.len() as u16)
        .div_ceil(content.height)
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
            action(View::PdfFiles, KeyCode::Char('s')),
            Some(Action::Contents)
        );
        for view in [View::PdfFiles, View::Contents] {
            for key in ['f', '/', 'o', 'q'] {
                assert_eq!(action(view, KeyCode::Char(key)), None);
            }
        }
        assert_eq!(action(View::Contents, KeyCode::Char('r')), None);
        assert_eq!(
            action(View::PdfFiles, KeyCode::Char('a')),
            Some(Action::BrowseAll)
        );
        assert_eq!(
            action(View::AllFiles, KeyCode::Char('g')),
            Some(Action::Select(SelectionAction::Drag))
        );
        let palette = Palette {
            bg: Color::Black,
            fg: Color::White,
            accent: Color::Green,
            muted: Color::Gray,
            selected: Color::DarkGray,
            border: Color::Gray,
        };
        for view in [View::PdfFiles, View::Contents, View::AllFiles] {
            let mut terminal = Terminal::new(TestBackend::new(40, 12)).unwrap();
            let bounds = Rect::new(2, 1, 36, 10);
            let (main, text, popup) = footer_layout(bounds, 2, Some(view));
            let popup = popup.unwrap();
            assert_eq!(
                (popup.right(), popup.bottom()),
                (bounds.right(), bounds.bottom())
            );
            assert!(main.bottom() <= popup.y && text.right() < popup.x);
            terminal.draw(|f| draw(f, popup, view, palette)).unwrap();
            let buffer = terminal.backend().buffer();
            let rows: Vec<String> = (0..12)
                .map(|y| (0..40).map(|x| buffer[(x, y)].symbol()).collect())
                .collect();
            for (key, label, command) in view.bindings() {
                assert_eq!(action(view, KeyCode::Char(*key)), Some(*command));
                assert!(
                    rows.iter()
                        .any(|row| row.contains(&format!("{key}  {label}")))
                );
            }
            assert!((0..12).all(|y| (0..popup.x).all(|x| buffer[(x, y)].symbol() == " ")));
        }
    }
}
