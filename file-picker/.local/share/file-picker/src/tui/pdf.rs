//! PDF passage search in the same terminal as the filename picker.
use super::*;
use crate::pdf_passages::{Passage, PassageScan};
use crate::pdf_preview::PagePreview;

pub(super) enum Exit {
    Back,
    Closed,
    Selected(Selection),
    /// Search the same query again inside a folder.
    Scope(ScopeTarget, String),
    History(trails::Request),
}

pub(super) enum ScopeTarget {
    Choose,
    Folder(PathBuf),
}

struct Search {
    root: PathBuf,
    matcher: Nucleo<Passage>,
    highlighter: Matcher,
    query: String,
    cursor: usize,
    mode: Mode,
    selected: usize,
    offset: usize,
    rows: usize,
    preview: PagePreview,
    accept: bool,
    jump: Option<jump::Jump>,
    reveal: leader::Reveal,
    help: help::Help,
}

impl Search {
    fn new(root: PathBuf, query: String) -> Self {
        let mut search = Self {
            root,
            matcher: Nucleo::new(Config::DEFAULT, Arc::new(|| {}), Some(2), 1),
            highlighter: Matcher::new(Config::DEFAULT),
            cursor: query.len(),
            query,
            mode: Mode::Insert,
            selected: 0,
            offset: 0,
            rows: 1,
            preview: PagePreview::new(),
            accept: false,
            jump: None,
            reveal: leader::Reveal::default(),
            help: help::Help::default(),
        };
        search.reparse();
        search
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
        self.accept = false;
    }

    fn selected(&self, choice: Choice) -> Option<Exit> {
        let item = self
            .matcher
            .snapshot()
            .get_matched_item(self.selected as u32)?;
        Some(Exit::Selected(Selection {
            paths: vec![item.data.path.to_path_buf()],
            action: match choice {
                Choice::Default => SelectionAction::OpenPdf(Some(item.data.page)),
                Choice::Action(action) => action,
            },
        }))
    }

    fn key(&mut self, key: KeyEvent, matching: bool) -> Option<Exit> {
        if key.kind == KeyEventKind::Release {
            return None;
        }
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
            return Some(Exit::Closed);
        }
        if self
            .help
            .key(key, self.mode == Mode::Normal && self.jump.is_none())
        {
            return None;
        }
        if self.mode == Mode::Leader {
            self.mode = Mode::Normal;
            return match leader::action(leader::View::Contents, key.code)? {
                leader::Action::Select(action) => self.selected(Choice::Action(action)),
                leader::Action::ChooseFolder => {
                    Some(Exit::Scope(ScopeTarget::Choose, self.query.clone()))
                }
                leader::Action::SelectedFolder => {
                    let Some(Exit::Selected(selection)) = self.selected(Choice::Default) else {
                        return None;
                    };
                    let folder = selection.paths[0].parent()?.to_owned();
                    Some(Exit::Scope(ScopeTarget::Folder(folder), self.query.clone()))
                }
                leader::Action::History => Some(Exit::History(trails::Request::Browse)),
                leader::Action::RepeatLast => Some(Exit::History(trails::Request::RepeatLast)),
                _ => None,
            };
        }
        let count = self.matcher.snapshot().matched_item_count() as usize;
        let visible = count.saturating_sub(self.offset).min(self.rows);
        match jump::key(&mut self.jump, &key, visible) {
            jump::Outcome::Ignored => {}
            jump::Outcome::Handled => return None,
            jump::Outcome::Row(row) => {
                self.selected = self.offset + row;
                self.mode = Mode::Normal;
                return None;
            }
        }
        let key = self.mode.translate(key)?;
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let last = (self.matcher.snapshot().matched_item_count() as usize).saturating_sub(1);
        match key.code {
            KeyCode::Esc => return Some(Exit::Back),
            KeyCode::Char('f') if ctrl => self.selected = (self.selected + self.rows).min(last),
            KeyCode::Char('b') if ctrl => self.selected = self.selected.saturating_sub(self.rows),
            KeyCode::Enter if !matching => return self.selected(Choice::Default),
            KeyCode::Enter => self.accept = true,
            KeyCode::Up => self.selected = self.selected.saturating_sub(1),
            KeyCode::Down => self.selected = (self.selected + 1).min(last),
            KeyCode::Char('n') if ctrl => self.selected = (self.selected + 1).min(last),
            KeyCode::Char('p') if ctrl => self.selected = self.selected.saturating_sub(1),
            KeyCode::PageUp => self.selected = self.selected.saturating_sub(self.rows),
            KeyCode::PageDown => self.selected = (self.selected + self.rows).min(last),
            KeyCode::Char('d') if ctrl => {
                self.selected = (self.selected + (self.rows / 2).max(1)).min(last)
            }
            KeyCode::Char('u') if ctrl => {
                self.selected = self.selected.saturating_sub((self.rows / 2).max(1))
            }
            KeyCode::Home if self.mode != Mode::Insert => self.selected = 0,
            KeyCode::End if self.mode != Mode::Insert => self.selected = last,
            _ if self.mode == Mode::Insert
                && input::edit(&mut self.query, &mut self.cursor, key) =>
            {
                self.reparse()
            }
            _ => {}
        }
        None
    }

    fn draw(&mut self, frame: &mut Frame, palette: Palette, indexing: bool) {
        let area = frame.area();
        let base = Style::default().fg(palette.fg).bg(palette.bg);
        let accent = Style::default()
            .fg(palette.accent)
            .add_modifier(Modifier::BOLD);
        let muted = Style::default().fg(palette.muted);
        frame.render_widget(Block::default().style(base), area);
        let inner = area.inner(ratatui::layout::Margin::new(2, 1));
        let leader_open = self.mode == Mode::Leader;
        let footer = leader::footer_layout(inner, 2, leader_open.then_some(leader::View::Contents));
        let reveal = self.reveal.progress(leader_open);
        let (main, status) = (footer.main, footer.status);
        leader::draw_separator(frame, footer.separator, palette);
        let [title, query, body] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Length(3),
            Constraint::Min(1),
        ])
        .areas(main);
        let mut heading = vec![Span::styled("Search PDF contents", accent)];
        if self.root != home() {
            heading.push(Span::styled(
                format!(" in {}", display_path(&self.root)),
                Style::default().fg(palette.accent),
            ));
        }
        frame.render_widget(Paragraph::new(Line::from(heading)), title);
        if self.mode == Mode::Normal {
            help::badge(frame, title, palette);
        }
        let snapshot = self.matcher.snapshot();
        let count = snapshot.matched_item_count() as usize;
        input::QueryBar {
            text: &self.query,
            cursor: self.cursor,
            mode: Some(self.mode),
            count: format!("{count} / {} passages", snapshot.item_count()),
            focused: !self.help.open && self.jump.is_none(),
        }
        .draw(frame, query, palette);
        let panes = [Constraint::Percentage(48), Constraint::Percentage(52)];
        let [list, preview] = if body.width < 66 {
            Layout::vertical(panes).areas(body)
        } else {
            Layout::horizontal(panes).areas(body)
        };
        self.rows = (usize::from(list.height) / 2).max(1);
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
        let items = snapshot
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
                let file = item
                    .data
                    .path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy();
                let name: String = file
                    .chars()
                    .map(|c| if c.is_control() { '�' } else { c })
                    .collect();
                let mut heading: Vec<Span> =
                    jump.map(|j| j.span(row, palette)).into_iter().collect();
                heading.push(Span::raw(format!("p. {}  {name}", item.data.page)));
                ListItem::new(vec![
                    Line::from(heading),
                    snippet(
                        &item.data.text,
                        &indices,
                        usize::from(list.width.saturating_sub(2)),
                        muted,
                        accent,
                    ),
                ])
            })
            .collect::<Vec<_>>();
        let mut state =
            ListState::default().with_selected((count > 0).then_some(self.selected - self.offset));
        frame.render_stateful_widget(
            List::new(items)
                .highlight_symbol("› ")
                .highlight_spacing(HighlightSpacing::Always)
                .highlight_style(Style::default().bg(palette.selected)),
            list,
            &mut state,
        );
        if count == 0 {
            frame.render_widget(
                Paragraph::new(if indexing {
                    "Reading PDFs…"
                } else {
                    "No matching passages"
                })
                .style(muted),
                list,
            );
        }
        if leader_open {
            leader::draw(frame, &footer, leader::View::Contents, palette, reveal);
        }
        let current = snapshot.get_matched_item(self.selected as u32);
        let page = current.map(|item| (item.data.path.as_ref(), item.data.page));
        let label = page.map_or_else(
            || " Page ".into(),
            |(path, n)| format!(" p. {n}  {} ", display_path(path)),
        );
        let border = Block::bordered()
            .border_type(BorderType::Rounded)
            .title(label)
            .border_style(Style::default().fg(palette.border));
        let page_area = border.inner(preview);
        frame.render_widget(border, preview);
        self.preview.update(page, page_area);
        self.preview.draw(frame, page_area);
        if indexing {
            frame.render_widget(Paragraph::new("Reading PDFs…").style(muted), status);
        }
        let hints = match self.mode {
            _ if self.jump.is_some() => "Type a label to select its row   Alt+S/Esc cancel",
            Mode::Insert => "Type to search   Alt+S jump   Enter open page   Esc normal mode",
            Mode::Leader => "",
            _ => "Space actions   j/k move   Alt+S jump   / edit   Enter open page   Esc back",
        };
        frame.render_widget(Paragraph::new(hints).style(muted), footer.hints);
        if leader_open {
            leader::draw_hint(frame, footer.hints, palette, reveal);
        }
        self.help.draw(frame, leader::View::Contents, palette);
    }
}

fn snippet<'a>(
    text: &'a str,
    indices: &[u32],
    width: usize,
    muted: Style,
    accent: Style,
) -> Line<'a> {
    // Keep a few words before the first hit, even deep inside a paragraph.
    let start = indices
        .first()
        .copied()
        .unwrap_or(0)
        .saturating_sub((width / 4) as u32) as usize;
    let mut spans = Vec::new();
    let mut remaining = width;
    if start > 0 {
        spans.push(Span::styled("…", muted));
        remaining = remaining.saturating_sub(1);
    }
    for (i, g) in text.graphemes(true).enumerate().skip(start) {
        if g.width() > remaining {
            break;
        }
        remaining -= g.width();
        let style = if indices.binary_search(&(i as u32)).is_ok() {
            accent
        } else {
            muted
        };
        spans.push(Span::styled(g, style));
    }
    Line::from(spans)
}

pub(super) fn pick(
    terminal: &mut ratatui::DefaultTerminal,
    options: &Options,
    query: String,
    palette: Palette,
    observe: &mut dyn FnMut(&str),
) -> Result<(Exit, String)> {
    let mut search = Search::new(options.root.clone(), query);
    let mut scan = PassageScan::start(options, search.matcher.injector())?;
    let mut indexing = true;
    let mut redraw = true;
    loop {
        if indexing && scan.poll()? {
            indexing = false;
            redraw = true;
        }
        observe(&search.query);
        // Freeze the snapshot while jump labels refer to the visible rows.
        let (changed, running) = if search.jump.is_none() {
            let status = search.matcher.tick(2);
            (status.changed, status.running)
        } else {
            (false, true)
        };
        redraw |= changed | search.preview.poll();
        if search.accept && !search.help.open && !running {
            search.accept = false;
            if let Some(exit) = search.selected(Choice::Default) {
                return Ok((exit, search.query));
            }
        }
        if redraw {
            terminal.draw(|frame| search.draw(frame, palette, indexing))?;
            search.preview.after_draw()?;
            redraw = search.reveal.animating();
        }
        let delay = if redraw || indexing || running {
            16
        } else {
            80
        };
        if !event::poll(Duration::from_millis(delay))? {
            continue;
        }
        redraw = true;
        match event::read()? {
            Event::Key(key) => {
                if let Some(exit) = search.key(key, running) {
                    if let Exit::Selected(selection) = &exit
                        && selection.action == SelectionAction::Trash
                        && !confirm::run(terminal, &selection.paths, palette)?
                    {
                        continue;
                    }
                    return Ok((exit, search.query));
                }
            }
            Event::Paste(text)
                if !search.help.open && search.jump.is_none() && search.mode == Mode::Insert =>
            {
                input::insert_text(&mut search.query, &mut search.cursor, &text);
                search.reparse();
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jump_labels_select_a_passage_from_insert_mode() {
        let mut search = Search::new(home(), String::new());
        let injector = search.matcher.injector();
        for page in 1..=3 {
            injector.push(
                Passage {
                    path: Path::new("/tmp/notes.pdf").into(),
                    page,
                    text: format!("passage {page}"),
                },
                |item, cols| cols[0] = item.text.as_str().into(),
            );
        }
        while search.matcher.tick(10).running {}
        search.rows = 3;
        search.key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::ALT), false);
        search.key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE), false);
        assert_eq!(search.selected, 2);
        assert!(search.mode == Mode::Normal);
        assert!(search.query.is_empty());
        search.key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::ALT), false);
        assert!(
            search
                .key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE), false)
                .is_none()
        );
        assert!(search.jump.is_none());
    }

    #[test]
    fn help_is_normal_mode_only_and_escape_returns_to_the_same_search() {
        let mut search = Search::new(home(), String::new());
        let press =
            |search: &mut Search, code| search.key(KeyEvent::new(code, KeyModifiers::NONE), false);
        press(&mut search, KeyCode::Char('?'));
        assert_eq!(search.query, "?");
        assert!(!search.help.open);
        press(&mut search, KeyCode::Esc);
        press(&mut search, KeyCode::Char('?'));
        assert!(search.help.open);
        assert!(press(&mut search, KeyCode::Enter).is_none());
        assert!(press(&mut search, KeyCode::Esc).is_none());
        assert!(!search.help.open);
        assert!(search.mode == Mode::Normal);
        assert_eq!(search.query, "?");
    }

    #[test]
    fn escape_leaves_editing_then_returns_to_pdf_files() {
        let mut search = Search::new(home(), "paper".into());
        let press =
            |search: &mut Search, code| search.key(KeyEvent::new(code, KeyModifiers::NONE), false);
        assert!(press(&mut search, KeyCode::Esc).is_none());
        assert!(press(&mut search, KeyCode::Char('j')).is_none());
        assert_eq!(search.query, "paper");
        assert!(matches!(press(&mut search, KeyCode::Esc), Some(Exit::Back)));
    }
}
