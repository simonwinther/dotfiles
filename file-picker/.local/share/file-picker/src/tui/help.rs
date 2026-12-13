//! Contextual, scrollable keyboard reference for the modal picker views.
use super::*;

#[derive(Default)]
pub(super) struct Help {
    pub open: bool,
    offset: u16,
}

impl Help {
    pub fn key(&mut self, key: KeyEvent, normal: bool) -> bool {
        let question = key.code == KeyCode::Char('?')
            && !key
                .modifiers
                .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);
        if self.open {
            match key.code {
                KeyCode::Esc => self.open = false,
                _ if question => self.open = false,
                KeyCode::Down | KeyCode::Char('j') => self.offset = self.offset.saturating_add(1),
                KeyCode::Up | KeyCode::Char('k') => self.offset = self.offset.saturating_sub(1),
                KeyCode::PageDown => self.offset = self.offset.saturating_add(10),
                KeyCode::PageUp => self.offset = self.offset.saturating_sub(10),
                KeyCode::Home | KeyCode::Char('g') => self.offset = 0,
                _ => {}
            }
            return true;
        }
        if question && normal {
            self.open = true;
            self.offset = 0;
            return true;
        }
        false
    }

    pub fn draw(&mut self, frame: &mut Frame, view: leader::View, palette: Palette) {
        if !self.open {
            return;
        }
        let lines = lines(view);
        let area = frame.area();
        let width = area.width.min(84);
        let height = area.height.min(lines.len() as u16 + 2);
        let popup = Rect::new(
            area.x + (area.width - width) / 2,
            area.y + (area.height - height) / 2,
            width,
            height,
        );
        let block = Block::bordered()
            .border_type(BorderType::Rounded)
            .title(" Keyboard help ")
            .title_bottom(" Esc / ? close · ↑/↓ scroll ")
            .style(Style::default().fg(palette.fg).bg(palette.bg))
            .border_style(Style::default().fg(palette.accent));
        self.offset = self
            .offset
            .min((lines.len() as u16).saturating_sub(block.inner(popup).height));
        frame.render_widget(Clear, popup);
        frame.render_widget(
            Paragraph::new(lines).block(block).scroll((self.offset, 0)),
            popup,
        );
    }
}

pub(super) fn badge(frame: &mut Frame, heading: Rect, palette: Palette) {
    if heading.width > 0 {
        frame.render_widget(
            Paragraph::new("?").style(Style::default().fg(palette.accent)),
            Rect::new(heading.right() - 1, heading.y, 1, heading.height),
        );
    }
}

fn lines(view: leader::View) -> Vec<Line<'static>> {
    let contents = matches!(view, leader::View::Contents);
    let pdf = matches!(view, leader::View::PdfFiles);
    let mut rows = vec![
        "Normal mode",
        "?                 Show this help",
        "i / /             Edit the search query",
        "j / k · ↑ / ↓     Next / previous result",
        "gg / G            First / last result",
        "Ctrl+N / Ctrl+P   Next / previous result",
        "Ctrl+D / Ctrl+U   Half page down / up",
        "Ctrl+F / Ctrl+B   Page down / up",
        "PageDown / PageUp Page down / up",
        "Home / End        First / last result",
        "Space             Show available actions; Esc cancels",
    ];
    rows.push(if contents {
        "Enter             Open the selected PDF page"
    } else if pdf {
        "Enter             Open the selected PDF"
    } else {
        "Enter             Copy selected files"
    });
    rows.push(if contents {
        "Esc / q           Return to the PDF list"
    } else if pdf {
        "Esc / q           Leave a chosen folder, then close the picker"
    } else {
        "Esc / q           Leave a chosen folder, then return to the PDFs"
    });
    rows.extend(["", "Space actions"]);
    let mut lines: Vec<Line<'static>> = rows.into_iter().map(Line::raw).collect();
    for (key, label, _) in view.bindings() {
        lines.push(Line::raw(format!("Space {key}           {label}")));
    }
    let mut shortcuts = vec![
        "",
        "Available while searching or navigating",
        "Ctrl+C            Close the picker",
    ];
    if !contents {
        shortcuts.extend([
            "Alt+S             Show jump labels; type a label to select its row",
            "                  A completed jump enters normal mode",
            "Alt+S / Esc       Cancel jump labels",
            "Backspace         Remove the last jump-label character",
            "Ctrl+O            Open selected files",
            "Ctrl+G            Drag selected files",
            "Ctrl+Y            Copy one selected file path",
            "Ctrl+T            Switch newest-first / name order",
            "Ctrl+R            Refresh the filename list",
        ]);
        if !pdf {
            shortcuts.extend([
                "Tab / Shift+Tab   Mark / unmark a file and move down / up",
                "Ctrl+A            Include hidden, dependency and cache files",
                "Ctrl+S            Search readable files across the whole PC",
            ]);
        }
    }
    shortcuts.extend([
        "",
        "Insert mode",
        "Text / paste      Edit the query (including ? and spaces)",
        "Esc               Return to normal mode",
        "← / →             Move the text cursor",
        "Home / End        Start / end of query",
        "Ctrl+E            End of query",
        "Backspace/Ctrl+H  Delete the previous character",
        "Delete            Delete the next character",
        "Ctrl+W            Delete the previous word",
        "Ctrl+K            Delete to end of query",
        "Ctrl+L            Clear the query",
        "Enter / ↑ / ↓     Accept / navigate results",
    ]);
    lines.extend(shortcuts.into_iter().map(Line::raw));
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::{Terminal, backend::TestBackend};

    #[test]
    fn help_filters_actions_and_remains_scrollable_in_small_terminals() {
        let pdf = lines(leader::View::PdfFiles);
        let contents = lines(leader::View::Contents);
        let all = lines(leader::View::AllFiles);
        let text = |lines: &[Line<'_>]| {
            lines
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("\n")
        };
        assert!(text(&pdf).contains("Alt+S"));
        assert!(!text(&contents).contains("Alt+S"));
        assert!(!text(&pdf).contains("Tab / Shift+Tab"));
        assert!(text(&all).contains("Tab / Shift+Tab"));
        assert!(text(&contents).contains("Open directory"));
        let palette = Palette::current();
        for (width, height) in [(84, 20), (32, 8), (1, 1)] {
            let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
            let mut help = Help {
                open: true,
                offset: u16::MAX,
            };
            terminal
                .draw(|frame| help.draw(frame, leader::View::AllFiles, palette))
                .unwrap();
            if width == 84 {
                let buffer = terminal.backend().buffer();
                let rendered = (0..height)
                    .map(|y| {
                        (0..width)
                            .map(|x| buffer[(x, y)].symbol())
                            .collect::<String>()
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                assert!(
                    rendered.contains("Ctrl+L"),
                    "the final controls must be reachable by scrolling"
                );
                assert!(rendered.contains("Esc / ? close"));
            }
        }
    }
}
