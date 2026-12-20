//! Fuzzy folder chooser that narrows the picker to one directory tree.
use super::*;
use std::collections::HashMap;

pub(super) struct Folder {
    pub path: PathBuf,
    pub files: usize,
    display: String,
}

/// Every folder below `root` that contains at least one of `paths`, ordered by
/// first appearance so folders holding the newest files come first. `first`
/// (normally the selected file's folder) leads the list when present.
pub(super) fn folders<'a>(
    root: &Path,
    paths: impl IntoIterator<Item = &'a Path>,
    first: Option<&Path>,
) -> Vec<Folder> {
    let mut order: Vec<&Path> = Vec::new();
    let mut counts: HashMap<&Path, usize> = HashMap::new();
    for path in paths {
        for folder in path.ancestors().skip(1) {
            if folder == root || !folder.starts_with(root) {
                break;
            }
            let count = counts.entry(folder).or_insert_with(|| {
                order.push(folder);
                0
            });
            *count += 1;
        }
    }
    if let Some(index) = first.and_then(|first| order.iter().position(|f| *f == first)) {
        let folder = order.remove(index);
        order.insert(0, folder);
    }
    order
        .into_iter()
        .map(|path| Folder {
            files: counts[path],
            display: path
                .strip_prefix(root)
                .unwrap_or(path)
                .to_string_lossy()
                .chars()
                .map(|c| if c.is_control() { '�' } else { c })
                .collect(),
            path: path.to_owned(),
        })
        .collect()
}

struct Chooser {
    matcher: Nucleo<Folder>,
    highlighter: Matcher,
    query: String,
    cursor: usize,
    selected: usize,
    offset: usize,
    rows: usize,
    jump: Option<jump::Jump>,
    unit: &'static str,
    root: String,
}

enum Outcome {
    Pending,
    Cancelled,
    Chosen,
}

impl Chooser {
    fn new(root: &Path, unit: &'static str) -> Self {
        Self {
            matcher: Nucleo::new(Config::DEFAULT.match_paths(), Arc::new(|| {}), Some(2), 1),
            highlighter: Matcher::new(Config::DEFAULT.match_paths()),
            query: String::new(),
            cursor: 0,
            selected: 0,
            offset: 0,
            rows: 1,
            jump: None,
            unit,
            root: display_path(root),
        }
    }

    fn populate(&mut self, folders: Vec<Folder>) {
        let injector = self.matcher.injector();
        for folder in folders {
            injector.push(folder, |folder, columns| {
                columns[0] = folder.display.as_str().into();
            });
        }
    }

    fn count(&self) -> usize {
        self.matcher.snapshot().matched_item_count() as usize
    }

    fn current(&self) -> Option<PathBuf> {
        self.matcher
            .snapshot()
            .get_matched_item(self.selected as u32)
            .map(|item| item.data.path.clone())
    }

    fn move_by(&mut self, delta: isize) {
        self.selected = self
            .selected
            .saturating_add_signed(delta)
            .min(self.count().saturating_sub(1));
    }

    fn key(&mut self, key: KeyEvent) -> Outcome {
        if key.kind == KeyEventKind::Release {
            return Outcome::Pending;
        }
        let visible = self.count().saturating_sub(self.offset).min(self.rows);
        match jump::key(&mut self.jump, &key, visible) {
            jump::Outcome::Ignored => {}
            jump::Outcome::Handled => return Outcome::Pending,
            jump::Outcome::Row(row) => {
                self.selected = self.offset + row;
                return Outcome::Pending;
            }
        }
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let half_page = (self.rows / 2).max(1) as isize;
        match key.code {
            KeyCode::Esc => return Outcome::Cancelled,
            KeyCode::Char('c') if ctrl => return Outcome::Cancelled,
            KeyCode::Enter => return Outcome::Chosen,
            KeyCode::Down => self.move_by(1),
            KeyCode::Up => self.move_by(-1),
            KeyCode::Char('j' | 'n') if ctrl => self.move_by(1),
            KeyCode::Char('k' | 'p') if ctrl => self.move_by(-1),
            KeyCode::Char('d') if ctrl => self.move_by(half_page),
            KeyCode::Char('u') if ctrl => self.move_by(-half_page),
            KeyCode::PageDown => self.move_by(self.rows as isize),
            KeyCode::PageUp => self.move_by(-(self.rows as isize)),
            _ if input::edit(&mut self.query, &mut self.cursor, key) => self.reparse(),
            _ => {}
        }
        Outcome::Pending
    }

    fn reparse(&mut self) {
        self.matcher.pattern.reparse(
            0,
            &self.query,
            CaseMatching::Smart,
            Normalization::Smart,
            false,
        );
        self.selected = 0;
        self.offset = 0;
    }

    fn draw(&mut self, frame: &mut Frame, palette: Palette, empty: &str) {
        let area = frame.area();
        frame.render_widget(Clear, area);
        frame.render_widget(
            Block::default().style(Style::default().fg(palette.fg).bg(palette.bg)),
            area,
        );
        let muted = Style::default().fg(palette.muted);
        let accent = Style::default()
            .fg(palette.accent)
            .add_modifier(Modifier::BOLD);
        let inner = area.inner(ratatui::layout::Margin::new(2, 1));
        let [title, search, list, hints] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Length(3),
            Constraint::Min(1),
            Constraint::Length(1),
        ])
        .areas(inner);
        frame.render_widget(
            Paragraph::new(Line::from(vec![
                Span::styled("Search in folder", accent),
                Span::styled(format!(" under {}", self.root), muted),
            ])),
            title,
        );
        let snapshot = self.matcher.snapshot();
        let count = snapshot.matched_item_count() as usize;
        input::QueryBar {
            text: &self.query,
            cursor: self.cursor,
            mode: None,
            count: format!("{count} / {} folders", snapshot.item_count()),
            focused: self.jump.is_none(),
        }
        .draw(frame, search, palette);
        self.rows = usize::from(list.height).max(1);
        self.selected = self.selected.min(count.saturating_sub(1));
        self.offset = self
            .offset
            .clamp((self.selected + 1).saturating_sub(self.rows), self.selected);
        let end = (self.offset + self.rows).min(count);
        if self
            .jump
            .as_ref()
            .is_some_and(|jump| !jump.covers(end - self.offset))
        {
            self.jump = None;
        }
        let jump = self.jump.as_ref();
        let items: Vec<_> =
            snapshot
                .matched_items(self.offset as u32..end as u32)
                .enumerate()
                .map(|(row, item)| {
                    let mut indices = Vec::new();
                    snapshot.pattern().column_pattern(0).indices(
                        item.matcher_columns[0].slice(..),
                        &mut self.highlighter,
                        &mut indices,
                    );
                    indices.sort_unstable();
                    indices.dedup();
                    let mut spans: Vec<_> =
                        jump.map(|j| j.span(row, palette)).into_iter().collect();
                    spans.extend(item.data.display.graphemes(true).enumerate().map(
                        |(i, grapheme)| {
                            let style = if indices.binary_search(&(i as u32)).is_ok() {
                                accent
                            } else {
                                Style::default().fg(palette.fg)
                            };
                            Span::styled(grapheme.to_owned(), style)
                        },
                    ));
                    let unit = match item.data.files {
                        1 => self.unit.trim_end_matches('s'),
                        _ => self.unit,
                    };
                    spans.push(Span::styled(format!("  {} {unit}", item.data.files), muted));
                    ListItem::new(Line::from(spans))
                })
                .collect();
        let mut state =
            ListState::default().with_selected((count > 0).then_some(self.selected - self.offset));
        frame.render_stateful_widget(
            List::new(items)
                .highlight_symbol("> ")
                .highlight_spacing(HighlightSpacing::Always)
                .highlight_style(Style::default().bg(palette.selected)),
            list,
            &mut state,
        );
        if count == 0 {
            frame.render_widget(Paragraph::new(empty).style(muted), list);
        }
        frame.render_widget(
            Paragraph::new(if self.jump.is_some() {
                "Type a label to select its row   Alt+S/Esc cancel"
            } else {
                "Type to filter   Ctrl+J/K move   Alt+S jump   Enter search this folder   Esc cancel"
            })
            .style(muted),
            hints,
        );
    }
}

pub(super) fn choose(
    terminal: &mut ratatui::DefaultTerminal,
    picker: &mut Picker,
) -> Result<Option<PathBuf>> {
    let mut chooser = Chooser::new(&picker.options.root, picker.unit());
    let mut loading = true;
    let mut first = true;
    let mut redraw = true;
    let mut accept = false;
    loop {
        if loading && let Some(folders) = picker.poll_folders(first) {
            chooser.populate(folders);
            loading = false;
            redraw = true;
        }
        first = false;
        // Freeze the snapshot while jump labels refer to the visible rows.
        let status = if chooser.jump.is_none() {
            chooser.matcher.tick(2)
        } else {
            nucleo::Status {
                changed: false,
                running: true,
            }
        };
        let running = loading || status.running;
        if accept && !running {
            return Ok(chooser.current());
        }
        if redraw || status.changed {
            let empty = if loading {
                "Loading folders…"
            } else if chooser.matcher.snapshot().item_count() == 0 {
                picker.error.as_deref().unwrap_or("No matching folders")
            } else {
                "No matching folders"
            };
            terminal.draw(|frame| chooser.draw(frame, picker.palette, empty))?;
            redraw = false;
        }
        let delay = if status.running {
            8
        } else if loading {
            40
        } else {
            250
        };
        if !event::poll(Duration::from_millis(delay))? {
            continue;
        }
        redraw = true;
        match event::read()? {
            Event::Key(key) => match chooser.key(key) {
                Outcome::Cancelled => return Ok(None),
                Outcome::Chosen => accept = true,
                Outcome::Pending => {}
            },
            Event::Paste(text) if chooser.jump.is_none() => {
                input::insert_text(&mut chooser.query, &mut chooser.cursor, &text);
                chooser.reparse();
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::{Terminal, backend::TestBackend};
    use std::time::Instant;

    fn settle(chooser: &mut Chooser) {
        let start = Instant::now();
        while chooser.matcher.tick(10).running {
            assert!(start.elapsed() < Duration::from_secs(3));
            thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn folders_count_nested_files_below_the_root_only() {
        let paths = [
            PathBuf::from("/notes/ml/lectures/week2.pdf"),
            PathBuf::from("/notes/ml/lectures/week1.pdf"),
            PathBuf::from("/notes/os/slides.pdf"),
            PathBuf::from("/notes/top.pdf"),
            PathBuf::from("/elsewhere/stray.pdf"),
        ];
        let found = folders(
            Path::new("/notes"),
            paths.iter().map(PathBuf::as_path),
            Some(Path::new("/notes/os")),
        );
        let summary: Vec<_> = found
            .iter()
            .map(|folder| (folder.path.to_str().unwrap(), folder.files))
            .collect();
        assert_eq!(
            summary,
            [
                ("/notes/os", 1),
                ("/notes/ml/lectures", 2),
                ("/notes/ml", 2),
            ]
        );
    }

    #[test]
    fn jump_labels_select_a_folder_without_typing_into_the_query() {
        let paths = [
            PathBuf::from("/n/a/1.pdf"),
            PathBuf::from("/n/b/2.pdf"),
            PathBuf::from("/n/c/3.pdf"),
        ];
        let mut chooser = Chooser::new(Path::new("/n"), "PDFs");
        chooser.populate(folders(
            Path::new("/n"),
            paths.iter().map(PathBuf::as_path),
            None,
        ));
        settle(&mut chooser);
        chooser.rows = 3;
        chooser.key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::ALT));
        chooser.key(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::NONE));
        assert!(chooser.query.is_empty());
        assert_eq!(chooser.current(), Some(PathBuf::from("/n/b")));
    }

    #[test]
    fn typing_filters_folders_and_enter_chooses_the_highlighted_one() {
        let paths = [
            PathBuf::from("/n/Machine Learning/Lectures/a.pdf"),
            PathBuf::from("/n/Operating Systems/b.pdf"),
        ];
        let mut chooser = Chooser::new(Path::new("/n"), "PDFs");
        for c in "operating".chars() {
            chooser.key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
        }
        chooser.populate(folders(
            Path::new("/n"),
            paths.iter().map(PathBuf::as_path),
            None,
        ));
        settle(&mut chooser);
        assert_eq!(chooser.count(), 1);
        assert!(matches!(
            chooser.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)),
            Outcome::Chosen
        ));
        assert_eq!(
            chooser.current(),
            Some(PathBuf::from("/n/Operating Systems"))
        );
        assert!(matches!(
            chooser.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)),
            Outcome::Cancelled
        ));

        let mut terminal = Terminal::new(TestBackend::new(80, 12)).unwrap();
        terminal
            .draw(|frame| chooser.draw(frame, Palette::current(), "No matching folders"))
            .unwrap();
        let buffer = terminal.backend().buffer();
        let text: String = (0..12)
            .flat_map(|y| (0..80).map(move |x| (x, y)))
            .map(|position| buffer[position].symbol().to_owned())
            .collect();
        assert!(text.contains("> Operating Systems  1 PDF"));
        assert!(text.contains("1 / 3 folders"));
    }
}
