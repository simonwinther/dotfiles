//! Space-prefixed PDF picker commands and their on-screen menu.
use super::{Palette, SelectionAction};
use crossterm::event::KeyCode;
use ratatui::{
    Frame,
    buffer::Buffer,
    layout::{Constraint, Layout, Position, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::Widget,
};
use std::time::{Duration, Instant};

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
    ChooseFolder,
    SelectedFolder,
    Select(SelectionAction),
    IncludeHidden,
    WholeComputer,
    Refresh,
    Sort,
    History,
    RepeatLast,
}

pub(super) type Binding = (char, &'static str, Action);

impl View {
    pub(super) fn bindings(self) -> &'static [Binding] {
        use Action::*;
        match self {
            Self::PdfFiles => &[
                ('s', "Search contents", Contents),
                ('f', "Choose folder…", ChooseFolder),
                ('p', "PDF's folder", SelectedFolder),
                ('a', "Browse all files", BrowseAll),
                ('c', "Copy PDF", Select(SelectionAction::Copy)),
                ('y', "Copy path", Select(SelectionAction::Path)),
                ('x', "Delete files…", Select(SelectionAction::Trash)),
                (
                    'd',
                    "Open directory",
                    Select(SelectionAction::OpenDirectory),
                ),
                ('r', "Refresh", Refresh),
                ('t', "Change sort", Sort),
                ('l', "History…", History),
                ('.', "Repeat last", RepeatLast),
            ],
            Self::Contents => &[
                ('f', "Choose folder…", ChooseFolder),
                ('p', "PDF's folder", SelectedFolder),
                ('c', "Copy PDF", Select(SelectionAction::Copy)),
                ('y', "Copy path", Select(SelectionAction::Path)),
                ('x', "Delete files…", Select(SelectionAction::Trash)),
                (
                    'd',
                    "Open directory",
                    Select(SelectionAction::OpenDirectory),
                ),
                ('l', "History…", History),
                ('.', "Repeat last", RepeatLast),
            ],
            Self::AllFiles => &[
                ('f', "Choose folder…", ChooseFolder),
                ('p', "File's folder", SelectedFolder),
                ('o', "Open selection", Select(SelectionAction::Open)),
                ('g', "Drag selection", Select(SelectionAction::Drag)),
                ('y', "Copy path", Select(SelectionAction::Path)),
                ('x', "Delete files…", Select(SelectionAction::Trash)),
                (
                    'd',
                    "Open directory",
                    Select(SelectionAction::OpenDirectory),
                ),
                ('r', "Refresh scope", Refresh),
                ('t', "Change sort", Sort),
                ('h', "Include hidden", IncludeHidden),
                ('w', "Search whole PC", WholeComputer),
                ('l', "History…", History),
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

/// How long the menu takes to slide in after Space is pressed.
const OPEN_DURATION: Duration = Duration::from_millis(140);
/// Columns kept free for the status line and hint left of the menu.
const MIN_TEXT_WIDTH: u16 = 32;
const CELL_GAP: u16 = 2;

/// Bottom band below a full-width separator. Its height does not depend on
/// whether the menu is open, so opening it never moves or hides list rows.
pub(super) struct Footer {
    pub main: Rect,
    pub separator: Rect,
    pub status: Rect,
    pub hints: Rect,
    pub menu: Option<Rect>,
}

impl View {
    fn title(self) -> &'static str {
        match self {
            Self::AllFiles => " File actions ",
            _ => " PDF actions ",
        }
    }

    fn cell_width(self) -> u16 {
        let label = self
            .bindings()
            .iter()
            .map(|(_, l, _)| l.len())
            .max()
            .unwrap();
        label as u16 + 3 + CELL_GAP
    }

    /// Use the fewest columns whose rows fit the footer, as space allows.
    fn menu_size(self, width: u16, rows: u16) -> (u16, u16) {
        let count = self.bindings().len() as u16;
        let cell = self.cell_width();
        let room = match width.saturating_sub(MIN_TEXT_WIDTH) {
            room if room + CELL_GAP >= cell => room,
            _ => width,
        };
        let max_columns = ((room + CELL_GAP) / cell).clamp(1, count);
        let columns = (1..=max_columns)
            .find(|&c| count.div_ceil(c) <= rows)
            .unwrap_or(max_columns);
        let width = (columns * cell - CELL_GAP).min(width);
        (width, count.div_ceil(columns))
    }
}

pub(super) fn footer_layout(bounds: Rect, lines: u16, menu: Option<View>) -> Footer {
    let size = menu.map(|view| view.menu_size(bounds.width, lines));
    let rows = size.map_or(lines, |(_, height)| height.max(lines));
    let band = (rows + 1).min(bounds.height);
    let main = Rect {
        height: bounds.height - band,
        ..bounds
    };
    let separator = Rect::new(bounds.x, main.bottom(), bounds.width, band.min(1));
    let text_rows = band.saturating_sub(1);
    let menu = size.map(|(width, height)| {
        Rect::new(
            bounds.right() - width,
            separator.bottom(),
            width,
            height.min(text_rows),
        )
    });
    let text_width = menu.map_or(bounds.width, |m| {
        (m.x - bounds.x).saturating_sub(CELL_GAP + 1)
    });
    let text = Rect::new(bounds.x, separator.bottom(), text_width, text_rows);
    let [status, hints] = Layout::vertical([Constraint::Length(1), Constraint::Min(0)]).areas(text);
    Footer {
        main,
        separator,
        status,
        hints,
        menu,
    }
}

pub(super) fn draw_separator(frame: &mut Frame, separator: Rect, palette: Palette) {
    let line = "─".repeat(usize::from(separator.width));
    frame.render_widget(
        Line::styled(line, Style::default().fg(palette.border)),
        separator,
    );
}

/// Tracks when the menu opened so it can slide in instead of appearing at once.
#[derive(Default)]
pub(super) struct Reveal {
    opened: Option<Instant>,
    animating: bool,
}

impl Reveal {
    /// Eased progress from 0 to 1 while the menu is open.
    pub(super) fn progress(&mut self, open: bool) -> f32 {
        if !open {
            *self = Self::default();
            return 0.0;
        }
        let opened = *self.opened.get_or_insert_with(Instant::now);
        let linear = opened.elapsed().as_secs_f32() / OPEN_DURATION.as_secs_f32();
        self.animating = linear < 1.0;
        1.0 - (1.0 - linear.min(1.0)).powi(3)
    }

    pub(super) fn animating(&self) -> bool {
        self.animating
    }
}

/// Slides the hint in from the left.
pub(super) fn draw_hint(frame: &mut Frame, area: Rect, palette: Palette, progress: f32) {
    let hint = Line::from(vec![
        Span::raw("Choose an action  ·  "),
        Span::styled(
            "Esc",
            Style::default()
                .fg(palette.accent)
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw(" cancel"),
    ])
    .style(Style::default().fg(palette.muted).bg(palette.bg));
    let width = (hint.width() as u16).min(area.width);
    let piece_area = Rect {
        width,
        height: area.height.min(1),
        ..area
    };
    let mut piece = Buffer::empty(piece_area);
    hint.render(piece_area, &mut piece);
    let offset = -((1.0 - progress) * f32::from(width)).round() as i32;
    blit(frame.buffer_mut(), &piece, offset, piece_area);
}

/// Slides the borderless menu, and its title in the separator, in from the right.
pub(super) fn draw(
    frame: &mut Frame,
    footer: &Footer,
    view: View,
    palette: Palette,
    progress: f32,
) {
    let Some(menu) = footer.menu.filter(|m| !m.is_empty()) else {
        return;
    };
    let base = Style::default().bg(palette.bg).fg(palette.fg);
    let accent = Style::default()
        .fg(palette.accent)
        .add_modifier(Modifier::BOLD);
    // Widen the slide for a title longer than a one-column menu.
    let width = menu
        .width
        .max(view.title().len() as u16 + 2)
        .min(menu.right() - footer.separator.x);
    let title_row = Rect {
        x: menu.right() - width,
        width,
        ..footer.separator
    };
    let area = menu.union(title_row);
    let mut piece = Buffer::empty(area);
    piece.set_style(area, base);
    if !title_row.is_empty() {
        Line::from(vec![
            Span::styled("─", Style::default().fg(palette.border)),
            Span::styled(view.title(), accent),
            Span::styled(
                "─".repeat(usize::from(width)),
                Style::default().fg(palette.border),
            ),
        ])
        .render(title_row, &mut piece);
    }

    // In a short terminal, fit all keys first and let long labels clip.
    let bindings = view.bindings();
    let columns = (bindings.len() as u16)
        .div_ceil(menu.height)
        .min(menu.width);
    let cell = view.cell_width().min(menu.width / columns);
    for (index, (key, label, _)) in bindings
        .iter()
        .take(usize::from(columns) * usize::from(menu.height))
        .enumerate()
    {
        let index = index as u16;
        let x = menu.x + index % columns * cell;
        let width = if index % columns == columns - 1 {
            menu.right() - x
        } else {
            cell
        };
        Line::from(vec![
            Span::styled(key.to_string(), accent),
            Span::raw("  "),
            Span::raw(*label),
        ])
        .style(base)
        .render(Rect::new(x, menu.y + index / columns, width, 1), &mut piece);
    }
    let offset = ((1.0 - progress) * f32::from(area.width)).round() as i32;
    blit(frame.buffer_mut(), &piece, offset, area);
}

/// Copies `piece` shifted horizontally by `offset`, dropping cells outside `clip`.
fn blit(target: &mut Buffer, piece: &Buffer, offset: i32, clip: Rect) {
    let clip = clip.intersection(target.area);
    for y in piece.area.top()..piece.area.bottom() {
        for x in piece.area.left()..piece.area.right() {
            let Ok(shifted) = u16::try_from(i32::from(x) + offset) else {
                continue;
            };
            if clip.contains(Position::new(shifted, y)) {
                target[(shifted, y)] = piece[(x, y)].clone();
            }
        }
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
            for key in ['/', 'o', 'q'] {
                assert_eq!(action(view, KeyCode::Char(key)), None);
            }
        }
        for view in [View::PdfFiles, View::Contents, View::AllFiles] {
            assert_eq!(action(view, KeyCode::Char('f')), Some(Action::ChooseFolder));
            assert_eq!(
                action(view, KeyCode::Char('p')),
                Some(Action::SelectedFolder)
            );
            assert_eq!(
                action(view, KeyCode::Char('d')),
                Some(Action::Select(SelectionAction::OpenDirectory))
            );
            assert_eq!(
                action(view, KeyCode::Char('x')),
                Some(Action::Select(SelectionAction::Trash))
            );
        }
        assert_eq!(action(View::Contents, KeyCode::Char('r')), None);
        for view in [View::PdfFiles, View::Contents, View::AllFiles] {
            assert_eq!(action(view, KeyCode::Char('l')), Some(Action::History));
        }
        for view in [View::PdfFiles, View::Contents] {
            assert_eq!(action(view, KeyCode::Char('.')), Some(Action::RepeatLast));
        }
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
        for (view, lines) in [
            (View::PdfFiles, 3),
            (View::Contents, 2),
            (View::AllFiles, 3),
        ] {
            let bounds = Rect::new(2, 1, 116, 20);
            let closed = footer_layout(bounds, lines, None);
            let footer = footer_layout(bounds, lines, Some(view));
            let menu = footer.menu.unwrap();
            assert_eq!(
                footer.main, closed.main,
                "opening the menu must not move the list"
            );
            assert_eq!(footer.separator, closed.separator);
            assert_eq!(
                (menu.right(), menu.y),
                (bounds.right(), footer.separator.bottom())
            );
            assert!(footer.hints.right() < menu.x);

            for (progress, visible) in [(0.0, false), (1.0, true)] {
                let mut terminal = Terminal::new(TestBackend::new(120, 22)).unwrap();
                terminal
                    .draw(|f| {
                        draw_separator(f, footer.separator, palette);
                        draw(f, &footer, view, palette, progress);
                        draw_hint(f, footer.hints, palette, progress);
                    })
                    .unwrap();
                let buffer = terminal.backend().buffer();
                let rows: Vec<String> = (0..22)
                    .map(|y| (0..120).map(|x| buffer[(x, y)].symbol()).collect())
                    .collect();
                let separator = &rows[usize::from(footer.separator.y)];
                assert!(separator.trim().starts_with('─'));
                assert_eq!(separator.contains(view.title()), visible);
                let hint = &rows[usize::from(footer.hints.y)];
                assert_eq!(hint.contains("Choose an action  ·  Esc cancel"), visible);
                if visible {
                    let esc = hint.find("Esc").unwrap();
                    let esc_x = hint[..esc].chars().count() as u16;
                    assert_eq!(buffer[(esc_x, footer.hints.y)].fg, palette.accent);
                    for x in footer.hints.x..esc_x + 10 {
                        assert_eq!(buffer[(x, footer.hints.y)].bg, palette.bg);
                    }
                }
                assert!(
                    !rows
                        .iter()
                        .any(|row| row.contains('╭') || row.contains('╰'))
                );
                for (key, label, command) in view.bindings() {
                    assert_eq!(action(view, KeyCode::Char(*key)), Some(*command));
                    let shown = rows
                        .iter()
                        .any(|row| row.contains(&format!("{key}  {label}")));
                    assert_eq!(shown, visible);
                }
            }
        }
    }

    #[test]
    fn narrow_terminals_grow_the_footer_instead_of_dropping_keys() {
        let bounds = Rect::new(0, 0, 24, 20);
        let footer = footer_layout(bounds, 2, Some(View::AllFiles));
        let menu = footer.menu.unwrap();
        assert_eq!(menu.height, View::AllFiles.bindings().len() as u16);
        assert_eq!(footer.main.bottom(), footer.separator.y);
        assert_eq!(footer.separator.bottom(), menu.y);
    }
}
