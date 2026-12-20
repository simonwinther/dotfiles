//! Atuin-style history view: fuzzy-search earlier picker trails and replay one.
use super::*;
use crate::history::{self, Entry, Outcome, Ranking, Step, Trail, View};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Request {
    Browse,
    RepeatLast,
}

/// Where to land: the views, folders and queries to rebuild, in order.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Replay {
    pub steps: Vec<Step>,
    /// Exact replays restore queries and select the file chosen last time.
    pub exact: bool,
    pub focus: Option<PathBuf>,
}

impl Replay {
    pub fn exact(trail: &Trail) -> Self {
        let ends_in_contents = trail.steps.last().is_some_and(|s| s.view == View::Contents);
        Self {
            steps: trail.steps.clone(),
            exact: true,
            focus: trail
                .outcome
                .as_ref()
                .filter(|_| !ends_in_contents)
                .and_then(|outcome| outcome.paths.first().cloned()),
        }
    }

    /// Walk the same views and folders, then wait for a new query.
    pub fn route(steps: Vec<Step>) -> Self {
        Self {
            steps,
            exact: false,
            focus: None,
        }
    }
}

fn file_name(path: &Path) -> String {
    display_path(Path::new(path.file_name().unwrap_or(path.as_os_str())))
}

fn place(view: View) -> &'static str {
    match view {
        View::Pdfs => "PDFs",
        View::Files => "files",
        View::Contents => "contents",
    }
}

/// One line such as `PDFs › in uni/ml › contents “backprop” → opened week3.pdf p.12`.
pub(super) fn describe(steps: &[Step], outcome: Option<&Outcome>) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut previous: Option<&Step> = None;
    for step in steps {
        let mut part = Vec::new();
        if previous.is_none_or(|p| p.view != step.view) {
            part.push(place(step.view).to_owned());
        }
        let moved = previous.map_or(step.root != home(), |p| p.root != step.root);
        if moved {
            let relative = previous
                .and_then(|p| step.root.strip_prefix(&p.root).ok())
                .filter(|relative| !relative.as_os_str().is_empty());
            part.push(match relative {
                Some(relative) => format!("in {}", relative.display()),
                None => format!("in {}", display_path(&step.root)),
            });
        }
        if step.all && previous.is_none_or(|p| !p.all) && step.root != Path::new("/") {
            part.push("+hidden".into());
        }
        if !step.query.is_empty() {
            part.push(format!("“{}”", step.query));
        }
        if !part.is_empty() {
            parts.push(part.join(" "));
        }
        previous = Some(step);
    }
    let mut text = parts.join(" › ");
    if let Some(outcome) = outcome {
        let target = match outcome.paths.as_slice() {
            [path] => file_name(path),
            paths => format!("{} files", paths.len()),
        };
        text.push_str(&format!(" → {} {target}", outcome.action.verb()));
        if let Some(page) = outcome.page {
            text.push_str(&format!(" p.{page}"));
        }
    }
    text.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

fn meta(ranking: Ranking, entry: &Entry, now: u64) -> String {
    match ranking {
        Ranking::Recent => history::ago(entry.trail.at, now),
        _ => format!("×{}", entry.count),
    }
}

struct Row {
    entry: Entry,
    display: String,
}

struct Chooser {
    path: PathBuf,
    trails: Vec<Trail>,
    ranking: Ranking,
    matcher: Nucleo<Row>,
    highlighter: Matcher,
    query: String,
    cursor: usize,
    selected: usize,
    offset: usize,
    rows: usize,
    jump: Option<jump::Jump>,
    now: u64,
    error: Option<String>,
}

enum Response {
    Pending,
    Cancelled,
    Chosen,
}

impl Chooser {
    fn new(path: PathBuf, trails: Vec<Trail>, now: u64) -> Self {
        let mut chooser = Self {
            path,
            trails,
            ranking: Ranking::Recent,
            matcher: Nucleo::new(Config::DEFAULT, Arc::new(|| {}), Some(2), 1),
            highlighter: Matcher::new(Config::DEFAULT),
            query: String::new(),
            cursor: 0,
            selected: 0,
            offset: 0,
            rows: 1,
            jump: None,
            now,
            error: None,
        };
        chooser.fill();
        chooser
    }

    /// Rank the trails for the current tab; matching keeps this order for an empty query.
    fn fill(&mut self) {
        self.matcher = Nucleo::new(Config::DEFAULT, Arc::new(|| {}), Some(2), 1);
        let injector = self.matcher.injector();
        for entry in history::rank(&self.trails, self.ranking, self.now) {
            let display = describe(&entry.trail.steps, entry.trail.outcome.as_ref());
            injector.push(Row { entry, display }, |row, columns| {
                columns[0] = row.display.as_str().into();
            });
        }
        self.reparse();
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

    fn count(&self) -> usize {
        self.matcher.snapshot().matched_item_count() as usize
    }

    fn current(&self) -> Option<&Entry> {
        self.matcher
            .snapshot()
            .get_matched_item(self.selected as u32)
            .map(|item| &item.data.entry)
    }

    fn replay(&self) -> Option<Replay> {
        let entry = self.current()?;
        Some(match self.ranking {
            Ranking::Routes => Replay::route(entry.trail.steps.clone()),
            _ => Replay::exact(&entry.trail),
        })
    }

    fn forget(&mut self) {
        let Some(chosen) = self.current().map(|entry| entry.trail.clone()) else {
            return;
        };
        let ranking = self.ranking;
        let same = |trail: &Trail| ranking.covers(trail, &chosen);
        match history::forget(&self.path, same) {
            Ok(()) => {
                self.trails.retain(|trail| !same(trail));
                self.error = None;
            }
            Err(error) => self.error = Some(format!("Could not forget: {error}")),
        }
        let selected = self.selected;
        self.fill();
        self.selected = selected;
    }

    fn move_by(&mut self, delta: isize) {
        self.selected = self
            .selected
            .saturating_add_signed(delta)
            .min(self.count().saturating_sub(1));
    }

    fn key(&mut self, key: KeyEvent) -> Response {
        if key.kind == KeyEventKind::Release {
            return Response::Pending;
        }
        let visible = self.count().saturating_sub(self.offset).min(self.rows);
        match jump::key(&mut self.jump, &key, visible) {
            jump::Outcome::Ignored => {}
            jump::Outcome::Handled => return Response::Pending,
            jump::Outcome::Row(row) => {
                self.selected = self.offset + row;
                return Response::Pending;
            }
        }
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let half_page = (self.rows / 2).max(1) as isize;
        match key.code {
            KeyCode::Esc => return Response::Cancelled,
            KeyCode::Char('c') if ctrl => return Response::Cancelled,
            KeyCode::Enter => return Response::Chosen,
            KeyCode::Tab => {
                self.ranking = self.ranking.next(false);
                self.fill();
            }
            KeyCode::Char('r') if ctrl => {
                self.ranking = self.ranking.next(false);
                self.fill();
            }
            KeyCode::BackTab => {
                self.ranking = self.ranking.next(true);
                self.fill();
            }
            KeyCode::Char('x') if ctrl => self.forget(),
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
        Response::Pending
    }

    fn draw(&mut self, frame: &mut Frame, palette: Palette) {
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
        let [title, search, list, status, hints] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Length(3),
            Constraint::Min(1),
            Constraint::Length(1),
            Constraint::Length(1),
        ])
        .areas(inner);
        let mut heading = vec![Span::styled("History", accent), Span::raw("   ")];
        for ranking in Ranking::ALL {
            let style = if ranking == self.ranking {
                Style::default()
                    .fg(palette.accent)
                    .bg(palette.selected)
                    .add_modifier(Modifier::BOLD)
            } else {
                muted
            };
            heading.push(Span::styled(format!(" {} ", ranking.label()), style));
            heading.push(Span::raw(" "));
        }
        frame.render_widget(Paragraph::new(Line::from(heading)), title);
        let snapshot = self.matcher.snapshot();
        let count = snapshot.matched_item_count() as usize;
        let unit = match self.ranking {
            Ranking::Routes => "routes",
            Ranking::Searches => "searches",
            _ => "trails",
        };
        input::QueryBar {
            text: &self.query,
            cursor: self.cursor,
            mode: None,
            count: format!("{count} / {} {unit}", snapshot.item_count()),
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
        let meta_width = 5;
        let (ranking, now) = (self.ranking, self.now);
        let items: Vec<_> = snapshot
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
                let meta = meta(ranking, &item.data.entry, now);
                let mut spans: Vec<_> = jump.map(|j| j.span(row, palette)).into_iter().collect();
                spans.push(Span::styled(format!("{meta:>meta_width$}  "), muted));
                // Keep the end of long trails, where the outcome is, in view.
                let graphemes: Vec<_> = item.data.display.graphemes(true).collect();
                let label_width = jump.map_or(0, |j| j.width(row));
                let available =
                    usize::from(list.width).saturating_sub(meta_width + 4 + label_width);
                let mut width = item.data.display.width();
                let mut start = 0;
                if width > available {
                    while start < graphemes.len() && width > available.saturating_sub(1) {
                        width = width.saturating_sub(graphemes[start].width());
                        start += 1;
                    }
                    spans.push(Span::styled("…", muted));
                }
                for (i, grapheme) in graphemes.iter().enumerate().skip(start) {
                    let style = if indices.binary_search(&(i as u32)).is_ok() {
                        accent
                    } else {
                        Style::default().fg(palette.fg)
                    };
                    spans.push(Span::styled((*grapheme).to_owned(), style));
                }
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
            let empty = if snapshot.item_count() > 0 {
                "No matching history"
            } else if self.ranking == Ranking::Routes {
                "Routes appear once a session moves between folders or views"
            } else {
                "History fills as you open, copy and search files"
            };
            frame.render_widget(Paragraph::new(empty).style(muted), list);
        }
        let detail = self.error.clone().unwrap_or_else(|| match self.ranking {
            Ranking::Recent => "Newest first; Enter lands on the same result".into(),
            Ranking::Frequent => "Most repeated trails, recent repeats weigh more".into(),
            Ranking::Searches => "Everything you searched for, where you searched it".into(),
            Ranking::Routes => {
                "Frequent paths through folders and views; Enter is ready to type".into()
            }
        });
        frame.render_widget(Paragraph::new(detail).style(muted), status);
        frame.render_widget(
            Paragraph::new(if self.jump.is_some() {
                "Type a label to select its row   Alt+S/Esc cancel"
            } else {
                "Type to search   Tab/Ctrl+R next tab   Alt+S jump   Enter replay   Ctrl+X forget   Esc back"
            })
            .style(muted),
            hints,
        );
    }
}

pub(super) fn choose(
    terminal: &mut ratatui::DefaultTerminal,
    path: &Path,
    session: &str,
    palette: Palette,
) -> Result<Option<Replay>> {
    let trails = history::load_except(path, session);
    let mut chooser = Chooser::new(path.to_owned(), trails, history::now());
    let mut accept = false;
    loop {
        // Freeze the snapshot while jump labels refer to the visible rows.
        let running = chooser.jump.is_some() || chooser.matcher.tick(2).running;
        if accept && !running {
            return Ok(chooser.replay());
        }
        terminal.draw(|frame| chooser.draw(frame, palette))?;
        if !event::poll(Duration::from_millis(if running { 8 } else { 250 }))? {
            continue;
        }
        match event::read()? {
            Event::Key(key) => match chooser.key(key) {
                Response::Cancelled => return Ok(None),
                Response::Chosen => accept = true,
                Response::Pending => {}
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
    use crate::history::Action;
    use ratatui::{Terminal, backend::TestBackend};
    use std::time::Instant;

    fn settle(chooser: &mut Chooser) {
        let start = Instant::now();
        while chooser.matcher.tick(10).running {
            assert!(start.elapsed() < Duration::from_secs(3));
            thread::sleep(Duration::from_millis(1));
        }
    }

    fn step(view: View, root: PathBuf, query: &str) -> Step {
        Step {
            view,
            root,
            all: false,
            query: query.into(),
        }
    }

    fn lecture_trail(at: u64, query: &str) -> Trail {
        let ml = home().join("uni/ml");
        Trail {
            at,
            steps: vec![
                step(View::Pdfs, home(), ""),
                step(View::Pdfs, ml.clone(), ""),
                step(View::Contents, ml.clone(), query),
            ],
            outcome: Some(Outcome {
                action: Action::OpenPdf,
                paths: vec![ml.join("week3.pdf")],
                page: Some(12),
            }),
        }
    }

    #[test]
    fn trails_read_as_a_short_path_through_views_and_folders() {
        let trail = lecture_trail(0, "backprop");
        assert_eq!(
            describe(&trail.steps, trail.outcome.as_ref()),
            "PDFs › in uni/ml › contents “backprop” → opened week3.pdf p.12"
        );
        let copied = describe(
            &[
                step(View::Pdfs, home(), "lab"),
                step(View::Files, PathBuf::from("/"), "x\ny"),
            ],
            Some(&Outcome {
                action: Action::Copy,
                paths: vec!["/a".into(), "/b".into()],
                page: None,
            }),
        );
        assert_eq!(copied, "PDFs “lab” › files in / “x y” → copied 2 files");
    }

    #[test]
    fn tabs_search_replay_and_forget_trails() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("history.jsonl");
        let now = 1_000_000;
        let trails = [
            lecture_trail(now - 300, "loss"),
            lecture_trail(now - 200, "kernel"),
            Trail {
                at: now - 100,
                steps: vec![step(View::Pdfs, home(), "taxes")],
                outcome: None,
            },
        ];
        for trail in &trails {
            history::save(&path, "", trail).unwrap();
        }
        let mut chooser = Chooser::new(path.clone(), history::load(&path), now);
        settle(&mut chooser);
        assert_eq!(chooser.count(), 3);
        assert_eq!(chooser.current().unwrap().trail, trails[2]);

        for c in "kernel".chars() {
            chooser.key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
        }
        settle(&mut chooser);
        assert_eq!(chooser.count(), 1);
        let replay = chooser.replay().unwrap();
        assert!(replay.exact);
        assert_eq!(replay.steps, trails[1].steps);
        assert_eq!(replay.focus, None, "content results are found by query");

        chooser.key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
        assert_eq!(chooser.ranking, Ranking::Searches);
        settle(&mut chooser);
        assert_eq!(chooser.count(), 1);
        let search = chooser.replay().unwrap();
        assert!(search.exact && search.focus.is_none());
        assert_eq!(
            search.steps, trails[1].steps,
            "lands in the same place, same query"
        );

        chooser.key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
        chooser.key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
        assert_eq!(chooser.ranking, Ranking::Routes);
        chooser.key(KeyEvent::new(KeyCode::Char('l'), KeyModifiers::CONTROL));
        settle(&mut chooser);
        assert_eq!(chooser.count(), 1);
        assert_eq!(chooser.current().unwrap().count, 2);
        let route = chooser.replay().unwrap();
        assert!(!route.exact);
        assert!(route.steps.iter().all(|step| step.query.is_empty()));

        let mut terminal = Terminal::new(TestBackend::new(90, 12)).unwrap();
        terminal
            .draw(|frame| chooser.draw(frame, Palette::current()))
            .unwrap();
        let buffer = terminal.backend().buffer();
        let text: String = (0..12)
            .flat_map(|y| (0..90).map(move |x| (x, y)))
            .map(|position| buffer[position].symbol().to_owned())
            .collect();
        assert!(text.contains("×2  PDFs › in uni/ml › contents"));
        assert!(text.contains("1 / 1 routes"));

        chooser.key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::CONTROL));
        settle(&mut chooser);
        assert_eq!(chooser.count(), 0);
        assert_eq!(history::load(&path), [trails[2].clone()]);
        assert!(matches!(
            chooser.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)),
            Response::Cancelled
        ));
    }

    #[test]
    fn jump_labels_select_a_trail_and_render_beside_it() {
        let now = 1_000_000;
        let trails = vec![
            lecture_trail(now - 300, "loss"),
            lecture_trail(now - 200, "kernel"),
        ];
        let mut chooser = Chooser::new(PathBuf::new(), trails.clone(), now);
        settle(&mut chooser);
        let mut terminal = Terminal::new(TestBackend::new(90, 12)).unwrap();
        terminal
            .draw(|frame| chooser.draw(frame, Palette::current()))
            .unwrap();
        chooser.key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::ALT));
        terminal
            .draw(|frame| chooser.draw(frame, Palette::current()))
            .unwrap();
        let buffer = terminal.backend().buffer();
        let text: String = (0..12)
            .flat_map(|y| (0..90).map(move |x| (x, y)))
            .map(|position| buffer[position].symbol().to_owned())
            .collect();
        assert!(text.contains("B "), "labels render beside each trail");
        chooser.key(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::NONE));
        assert!(chooser.query.is_empty());
        assert_eq!(chooser.current().unwrap().trail, trails[0]);
    }

    #[test]
    fn exact_replays_select_the_file_chosen_last_time() {
        let file = home().join("notes/a.pdf");
        let trail = Trail {
            at: 0,
            steps: vec![step(View::Pdfs, home(), "a")],
            outcome: Some(Outcome {
                action: Action::OpenPdf,
                paths: vec![file.clone()],
                page: None,
            }),
        };
        assert_eq!(Replay::exact(&trail).focus, Some(file));
    }
}
