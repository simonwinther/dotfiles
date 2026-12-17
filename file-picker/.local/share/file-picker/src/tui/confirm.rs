//! Confirm an immutable selection before moving any files to Trash.
use super::*;
use unicode_width::UnicodeWidthChar;

fn decision(key: KeyEvent) -> Option<bool> {
    if key.kind != KeyEventKind::Press {
        return None;
    }
    match key.code {
        KeyCode::Char('y') if key.modifiers.is_empty() => Some(true),
        KeyCode::Esc | KeyCode::Enter | KeyCode::Char('n') => Some(false),
        KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => Some(false),
        _ => None,
    }
}

fn wrapped_paths(paths: &[PathBuf], width: u16) -> Vec<String> {
    let mut lines = Vec::new();
    let width = usize::from(width.max(1));
    for path in paths {
        let mut line = String::new();
        let mut columns = 0;
        for character in display_path(path).chars() {
            let size = character.width().unwrap_or(0);
            if columns + size > width && !line.is_empty() {
                lines.push(std::mem::take(&mut line));
                columns = 0;
            }
            line.push(character);
            columns += size;
        }
        lines.push(line);
    }
    lines
}

fn draw(frame: &mut Frame, paths: &[PathBuf], offset: usize, palette: Palette) {
    let area = frame.area();
    frame.render_widget(Clear, area);
    frame.render_widget(
        Block::default().style(Style::default().fg(palette.fg).bg(palette.bg)),
        area,
    );
    let width = area.width.min(100);
    let lines = wrapped_paths(paths, width.saturating_sub(2));
    let height = area
        .height
        .min(lines.len().saturating_add(5).min(u16::MAX as usize) as u16);
    let popup = Rect::new(
        area.x + (area.width - width) / 2,
        area.y + (area.height - height) / 2,
        width,
        height,
    );
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .title(format!(" Move {} file(s) to Trash? ", paths.len()))
        .title_bottom(" y confirm · Enter / n / Esc cancel · ↑/↓ scroll ")
        .border_style(Style::default().fg(palette.accent));
    let inner = block.inner(popup);
    frame.render_widget(block, popup);
    let [message, list] =
        Layout::vertical([Constraint::Length(2), Constraint::Min(0)]).areas(inner);
    frame.render_widget(
        Paragraph::new("Files can be restored from Trash. Cancel is the default."),
        message,
    );
    frame.render_widget(
        List::new(lines.into_iter().skip(offset).map(ListItem::new)),
        list,
    );
}

pub(super) fn run(
    terminal: &mut ratatui::DefaultTerminal,
    paths: &[PathBuf],
    palette: Palette,
) -> Result<bool> {
    let mut offset = 0;
    loop {
        let last = wrapped_paths(paths, terminal.size()?.width.min(100).saturating_sub(2))
            .len()
            .saturating_sub(1);
        offset = offset.min(last);
        terminal.draw(|frame| draw(frame, paths, offset, palette))?;
        match event::read()? {
            Event::Key(key) => {
                if let Some(confirmed) = decision(key) {
                    return Ok(confirmed);
                }
                if key.kind == KeyEventKind::Release {
                    continue;
                }
                match key.code {
                    KeyCode::Down | KeyCode::Char('j') => offset = (offset + 1).min(last),
                    KeyCode::Up | KeyCode::Char('k') => offset = offset.saturating_sub(1),
                    _ => {}
                }
            }
            Event::Resize(_, _) => {}
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::{Terminal, backend::TestBackend};

    #[test]
    fn long_paths_wrap_without_losing_any_characters() {
        let paths = [PathBuf::from("/tmp/a very long ø filename.pdf")];
        assert_eq!(wrapped_paths(&paths, 8).concat(), display_path(&paths[0]));
        assert!(wrapped_paths(&paths, 8).len() > 1);
    }

    #[test]
    fn confirmation_requires_an_explicit_y_press() {
        for code in [KeyCode::Enter, KeyCode::Esc, KeyCode::Char('n')] {
            assert_eq!(
                decision(KeyEvent::new(code, KeyModifiers::NONE)),
                Some(false)
            );
        }
        assert_eq!(
            decision(KeyEvent::new(KeyCode::Char('y'), KeyModifiers::NONE)),
            Some(true)
        );
        assert_eq!(
            decision(KeyEvent::new_with_kind(
                KeyCode::Char('y'),
                KeyModifiers::NONE,
                KeyEventKind::Repeat
            )),
            None
        );
        assert_eq!(
            decision(KeyEvent::new(KeyCode::Char('y'), KeyModifiers::ALT)),
            None
        );
    }

    #[test]
    fn confirmation_shows_exact_selection_and_can_scroll_without_rendering_controls() {
        let paths = [
            PathBuf::from("/tmp/first.pdf"),
            PathBuf::from("/tmp/ø\nlast.pdf"),
        ];
        let palette = Palette::current();
        for (width, height) in [(100, 15), (10, 4), (1, 1)] {
            let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
            terminal
                .draw(|frame| draw(frame, &paths, 1, palette))
                .unwrap();
            if width == 100 {
                let buffer = terminal.backend().buffer();
                let text = (0..height)
                    .map(|y| {
                        (0..width)
                            .map(|x| buffer[(x, y)].symbol())
                            .collect::<String>()
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                assert!(text.contains("Move 2 file(s) to Trash?"));
                assert!(text.contains("/tmp/ø�last.pdf"));
                assert!(!text.contains("first.pdf"));
            }
        }
    }
}
