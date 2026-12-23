//! Disposable Ratatui picker. Scanning and fuzzy matching never run on the UI thread.
mod confirm;
mod folder;
mod help;
mod input;
mod leader;
mod pdf;
mod trails;

use crate::{
    Options, Result, SortOrder, appearance_colors, executable_path, history, home, scan_args,
    terminate_with_parent,
};
use crossterm::{
    event::{
        self, DisableBracketedPaste, EnableBracketedPaste, Event, KeyCode, KeyEvent, KeyEventKind,
        KeyModifiers,
    },
    execute,
};
use input::Mode;
use nucleo::{
    Config, Matcher, Nucleo,
    pattern::{CaseMatching, Normalization},
};
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{
        Block, BorderType, Clear, HighlightSpacing, List, ListItem, ListState, Paragraph, Wrap,
    },
};
use std::{
    ffi::OsString,
    io::{self, BufRead, BufReader},
    os::unix::{ffi::OsStringExt, process::CommandExt},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{Arc, mpsc},
    thread,
    time::Duration,
};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SelectionAction {
    Copy,
    Path,
    Drag,
    Open,
    OpenDirectory,
    Trash,
    OpenPdf(Option<u32>),
}

#[derive(Debug)]
pub(super) struct Selection {
    pub paths: Vec<PathBuf>,
    pub action: SelectionAction,
}

enum PickerExit {
    Closed,
    SearchPdfContents(String),
    ChooseFolder,
    History(trails::Request),
}

#[derive(Clone, Copy)]
enum Choice {
    Default,
    Action(SelectionAction),
}

#[derive(Clone)]
struct File {
    path: PathBuf,
    display: String,
}

fn display_path(path: &Path) -> String {
    let text = path
        .strip_prefix(home())
        .map(|relative| format!("~/{}", relative.display()))
        .unwrap_or_else(|_| path.display().to_string());
    text.chars()
        .map(|c| if c.is_control() { '�' } else { c })
        .collect()
}

enum Update {
    Snapshot(Box<Nucleo<File>>, bool),
    Working(bool),
    Warning(String),
}

enum ScanEvent {
    Update(Update),
    Finished(io::Result<()>),
}

fn matcher() -> Nucleo<File> {
    Nucleo::new(Config::DEFAULT.match_paths(), Arc::new(|| {}), Some(2), 1)
}

fn record(reader: &mut impl BufRead) -> io::Result<Option<Vec<u8>>> {
    let mut bytes = Vec::new();
    if reader.read_until(0, &mut bytes)? == 0 {
        return Ok(None);
    }
    if bytes.pop() != Some(0) {
        return Err(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "Incomplete file index snapshot",
        ));
    }
    Ok(Some(bytes))
}

fn read_updates(stdout: impl io::Read, sender: &mpsc::Sender<ScanEvent>) -> io::Result<()> {
    let mut reader = BufReader::new(stdout);
    let send = |update| {
        sender
            .send(ScanEvent::Update(update))
            .map_err(|_| io::Error::new(io::ErrorKind::BrokenPipe, "Picker closed"))
    };
    while let Some(header) = record(&mut reader)? {
        match header.as_slice() {
            b"cached" | b"fresh" => {
                // Build replacement candidates off the UI thread. Keep the old
                // matcher visible until the new snapshot matches the current query.
                let next = matcher();
                let injector = next.injector();
                let preview_matcher = matcher();
                let preview_injector = preview_matcher.injector();
                let mut preview = Some((preview_matcher, preview_injector));
                let mut count = 0;
                loop {
                    let bytes = record(&mut reader)?.ok_or_else(|| {
                        io::Error::new(
                            io::ErrorKind::UnexpectedEof,
                            "Incomplete file index snapshot",
                        )
                    })?;
                    if bytes.is_empty() {
                        break;
                    }
                    if bytes.first() != Some(&b'/') {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidData,
                            "Invalid indexed file path",
                        ));
                    }
                    let path = PathBuf::from(OsString::from_vec(bytes));
                    let file = File {
                        display: display_path(&path),
                        path,
                    };
                    if let Some((_, preview)) = &preview {
                        preview.push(file.clone(), |file, columns| {
                            columns[0] = file.display.as_str().into();
                        });
                    }
                    injector.push(file, |file, columns| {
                        columns[0] = file.display.as_str().into();
                    });
                    count += 1;
                    if count == 128
                        && let Some((preview, _injector)) = preview.take()
                    {
                        // Display the first page without waiting for every path
                        // to be decoded and inserted into the complete matcher.
                        send(Update::Snapshot(Box::new(preview), false))?;
                    }
                }
                send(Update::Snapshot(Box::new(next), true))?;
            }
            b"updating" => send(Update::Working(true))?,
            b"ready" => send(Update::Working(false))?,
            b"warning" => {
                let error = record(&mut reader)?.ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::UnexpectedEof,
                        "Incomplete file index warning",
                    )
                })?;
                send(Update::Warning(
                    String::from_utf8_lossy(&error)
                        .chars()
                        .map(|c| if c.is_control() { ' ' } else { c })
                        .collect(),
                ))?;
            }
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "Invalid file index response",
                ));
            }
        }
    }
    Ok(())
}

/// The feed ends with its terminal. A separate, deduplicated index refresh can
/// finish after a quick selection, without retaining any window or UI process.
struct Scan {
    child: Child,
    reader: mpsc::Receiver<ScanEvent>,
    read_done: bool,
}

impl Scan {
    fn start(options: &Options) -> Result<Self> {
        Self::spawn(options, None)
    }

    fn spawn(options: &Options, launch: Option<i64>) -> Result<Self> {
        let mut command = Command::new(executable_path()?);
        scan_args(&mut command, options, "--index-stream", launch);
        terminate_with_parent(&mut command);
        let mut child = command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .process_group(0)
            .spawn()?;
        let stdout = child.stdout.take().unwrap();
        let (sender, reader) = mpsc::channel();
        thread::spawn(move || {
            let result = read_updates(stdout, &sender);
            let _ = sender.send(ScanEvent::Finished(result));
        });
        Ok(Self {
            child,
            reader,
            read_done: false,
        })
    }

    fn poll(&mut self) -> Result<(Vec<Update>, bool)> {
        let mut updates = Vec::new();
        while !self.read_done {
            match self.reader.try_recv() {
                Ok(ScanEvent::Update(update)) => updates.push(update),
                Ok(ScanEvent::Finished(result)) => {
                    result?;
                    self.read_done = true;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    return Err("File index reader stopped".into());
                }
                Err(mpsc::TryRecvError::Empty) => break,
            }
        }
        if self.read_done
            && let Some(status) = self.child.try_wait()?
        {
            if !status.success() {
                return Err(format!("File index feed failed ({status})").into());
            }
            return Ok((updates, true));
        }
        Ok((updates, false))
    }
}

impl Drop for Scan {
    fn drop(&mut self) {
        if self.child.try_wait().ok().flatten().is_none() {
            unsafe {
                libc::kill(-(self.child.id() as i32), libc::SIGTERM);
            }
        }
        let _ = self.child.wait();
    }
}

struct Jump {
    labels: Vec<String>,
    prefix: String,
}

fn labels(count: usize) -> Vec<String> {
    let alphabet: Vec<_> = "ABCDEFGHIJKLMNOPQRSTUVWXYZÆØÅ".chars().collect();
    let mut width = 1;
    let mut capacity = alphabet.len();
    while capacity < count {
        width += 1;
        capacity = capacity.saturating_mul(alphabet.len());
    }
    (0..count)
        .map(|mut index| {
            let mut code = vec![alphabet[0]; width];
            for letter in code.iter_mut().rev() {
                *letter = alphabet[index % alphabet.len()];
                index /= alphabet.len();
            }
            code.into_iter().collect()
        })
        .collect()
}

struct Picker {
    pdf_parent: Option<Box<Picker>>,
    /// The wider list to restore when Esc leaves a folder scope.
    folder_parent: Option<Box<Picker>>,
    initial: Options,
    options: Options,
    matcher: Nucleo<File>,
    highlighter: Matcher,
    replacement: Option<Box<Nucleo<File>>>,
    replacement_complete: bool,
    complete: bool,
    scope: (PathBuf, bool, bool, bool),
    loaded: bool,
    updating: bool,
    scan: Option<Scan>,
    query: String,
    matching: bool,
    cursor: usize,
    selected: usize,
    offset: usize,
    rows: usize,
    marked: Vec<PathBuf>,
    /// A replayed trail's file, selected once a snapshot contains it.
    focus: Option<PathBuf>,
    jump: Option<Jump>,
    menu: Option<(PathBuf, usize)>,
    pending: Option<Choice>,
    error: Option<String>,
    palette: Palette,
    mode: Mode,
    reveal: leader::Reveal,
    help: help::Help,
}

#[derive(Clone, Copy)]
struct Palette {
    bg: Color,
    fg: Color,
    selected: Color,
    accent: Color,
    muted: Color,
    border: Color,
}

impl Palette {
    fn current() -> Self {
        let colors = appearance_colors();
        let rgb = |hex: &str| {
            let n = u32::from_str_radix(&hex[1..], 16).unwrap();
            Color::Rgb((n >> 16) as u8, (n >> 8) as u8, n as u8)
        };
        Self {
            bg: rgb(colors.bg),
            fg: rgb(colors.fg),
            selected: rgb(colors.selected),
            accent: rgb(colors.accent),
            muted: rgb(colors.muted),
            border: rgb(colors.border),
        }
    }
}

impl Picker {
    fn new(options: &Options) -> Self {
        Self {
            pdf_parent: None,
            folder_parent: None,
            initial: options.clone(),
            options: options.clone(),
            matcher: matcher(),
            highlighter: Matcher::new(Config::DEFAULT.match_paths()),
            replacement: None,
            replacement_complete: true,
            complete: false,
            scope: (
                options.root.clone(),
                options.all,
                options.pdf,
                options.recent,
            ),
            loaded: false,
            updating: false,
            scan: None,
            query: String::new(),
            matching: false,
            cursor: 0,
            selected: 0,
            offset: 0,
            rows: 1,
            marked: Vec::new(),
            focus: None,
            jump: None,
            menu: None,
            pending: None,
            error: None,
            palette: Palette::current(),
            mode: if options.pdf {
                Mode::Normal
            } else {
                Mode::Insert
            },
            reveal: leader::Reveal::default(),
            help: help::Help::default(),
        }
    }

    fn filename_view(&self) -> Option<leader::View> {
        if self.options.pdf {
            Some(leader::View::PdfFiles)
        } else {
            self.browsing_all_files().then_some(leader::View::AllFiles)
        }
    }

    /// The all-files view opened from the PDF list, possibly inside a folder scope.
    fn browsing_all_files(&self) -> bool {
        self.pdf_parent.is_some()
            || self
                .folder_parent
                .as_ref()
                .is_some_and(|parent| parent.browsing_all_files())
    }

    fn unit(&self) -> &'static str {
        if self.options.pdf { "PDFs" } else { "files" }
    }

    /// Content search can open before the filename loop has run. Drain its
    /// existing feed here and never freeze the chooser on a partial first page.
    fn poll_folders(&mut self, first: bool) -> Option<Vec<folder::Folder>> {
        if !self.poll_scan() && !first {
            return None;
        }
        if self.replacement.is_some() || (self.updating && !self.complete) {
            return None;
        }
        let snapshot = self.matcher.snapshot();
        let current = self.current_path();
        let choices = folder::folders(
            &self.options.root,
            (0..snapshot.item_count())
                .filter_map(|i| snapshot.get_item(i).map(|item| item.data.path.as_path())),
            current.as_deref().and_then(Path::parent),
        );
        // A stale cache may have no files below the root. Wait for the refresh
        // in that case, without re-enumerating the same paths on every tick.
        (!choices.is_empty() || !self.updating).then_some(choices)
    }

    /// Narrow this view to `folder`; Esc restores the current list exactly.
    fn enter_folder(&mut self, folder: PathBuf) -> Result<()> {
        if folder == self.options.root {
            return Ok(());
        }
        let options = Options {
            root: folder,
            action: crate::Action::Pick,
            ..self.options.clone()
        };
        let scan = Scan::start(&options)?;
        // PDFs open in normal mode for Space actions; file search starts typing.
        let mut scoped = Self::new(&options);
        scoped.follow(scan);
        self.scan = None;
        let parent = std::mem::replace(self, scoped);
        self.folder_parent = Some(Box::new(parent));
        Ok(())
    }

    fn enter_selected_folder(&mut self) -> Result<()> {
        match self.current_path().as_deref().and_then(Path::parent) {
            Some(folder) => self.enter_folder(folder.to_owned()),
            None => {
                self.error = Some("Select a file to search its folder".into());
                Ok(())
            }
        }
    }

    fn browse_all_files(&mut self) -> Result<()> {
        let options = Options {
            pdf: false,
            action: crate::Action::Pick,
            ..self.options.clone()
        };
        let scan = Scan::start(&options)?;
        let mut files = Self::new(&options);
        files.follow(scan);
        // Resume this exact PDF list (query, cursor, selection) when the user goes back.
        self.scan = None;
        let pdf = std::mem::replace(self, files);
        self.pdf_parent = Some(Box::new(pdf));
        Ok(())
    }

    /// The views and folders from the first list to this one, as Esc would retrace them.
    fn steps(&self) -> Vec<history::Step> {
        let mut chain = vec![self];
        while let Some(parent) = chain
            .last()
            .and_then(|p| p.folder_parent.as_deref().or(p.pdf_parent.as_deref()))
        {
            chain.push(parent);
        }
        chain
            .iter()
            .rev()
            .map(|picker| history::Step {
                view: if picker.options.pdf {
                    history::View::Pdfs
                } else {
                    history::View::Files
                },
                root: picker.options.root.clone(),
                all: picker.options.all,
                query: picker.query.clone(),
            })
            .collect()
    }

    /// Rebuild a trail's lists so Esc retraces it. Returns the content query
    /// to search when the trail ended in PDF content search.
    fn replay(&mut self, replay: trails::Replay) -> Result<Option<String>> {
        let mut steps = replay.steps;
        let contents = match steps.last() {
            Some(step) if step.view == history::View::Contents => steps.pop().map(|s| s.query),
            _ => None,
        };
        let mut top: Option<Picker> = None;
        for step in steps {
            let options = Options {
                root: step.root,
                all: step.all,
                pdf: step.view == history::View::Pdfs,
                recent: false,
                action: crate::Action::Pick,
                ..self.options.clone()
            };
            let mut next = Self::new(&options);
            if replay.exact {
                next.insert(&step.query);
            }
            if let Some(parent) = top.take() {
                if parent.options.pdf && !options.pdf {
                    next.pdf_parent = Some(Box::new(parent));
                } else {
                    next.folder_parent = Some(Box::new(parent));
                }
            }
            top = Some(next);
        }
        let Some(mut top) = top else {
            return Ok(contents);
        };
        if !replay.exact {
            top.mode = Mode::Insert;
        }
        top.focus = replay.focus.filter(|_| contents.is_none());
        top.follow(Scan::start(&top.options)?);
        *self = top;
        Ok(contents)
    }

    fn refresh_scope(&mut self, root: PathBuf, all: bool) -> Result<()> {
        self.options.root = root;
        self.options.all = all;
        self.refresh()
    }

    fn refresh(&mut self) -> Result<()> {
        self.scan = None;
        self.replacement = None;
        let scope = (
            self.options.root.clone(),
            self.options.all,
            self.options.pdf,
            self.options.recent,
        );
        if self.scope != scope {
            self.matcher.restart(true);
            self.marked.clear();
            self.selected = 0;
            self.offset = 0;
            self.loaded = false;
            self.complete = false;
            self.scope = scope;
        }
        self.follow(Scan::start(&self.options)?);
        Ok(())
    }

    fn toggle_sort(&mut self) -> Result<()> {
        self.options.sort = if self.options.sort == SortOrder::Name {
            SortOrder::Recent
        } else {
            SortOrder::Name
        };
        self.refresh()
    }

    fn follow(&mut self, scan: Scan) {
        self.jump = None;
        self.pending = None;
        self.error = None;
        self.updating = true;
        self.scan = Some(scan);
    }

    fn poll_scan(&mut self) -> bool {
        let mut redraw = false;
        if let Some(scan) = &mut self.scan {
            match scan.poll() {
                Ok((updates, finished)) => {
                    redraw = finished || !updates.is_empty();
                    for update in updates {
                        self.receive(update);
                    }
                    if finished {
                        self.scan = None;
                        self.updating = false;
                    }
                }
                Err(error) => {
                    self.error = Some(error.to_string());
                    self.scan = None;
                    self.updating = false;
                    self.pending = None;
                    redraw = true;
                }
            }
        }
        self.replace_if_ready() || redraw
    }

    fn receive(&mut self, update: Update) {
        match update {
            Update::Snapshot(mut next, complete) => {
                // A partial page cannot establish whether a selected file disappeared.
                if !complete && (self.complete || (self.loaded && self.pending.is_some())) {
                    return;
                }
                next.pattern.reparse(
                    0,
                    &self.query,
                    CaseMatching::Smart,
                    Normalization::Smart,
                    false,
                );
                self.replacement = Some(next);
                self.replacement_complete = complete;
            }
            Update::Working(working) => self.updating = working,
            Update::Warning(error) => self.error = Some(error),
        }
    }

    fn replace_if_ready(&mut self) -> bool {
        if self.jump.is_some() || self.menu.is_some() {
            return false;
        }
        let Some(next) = &mut self.replacement else {
            return false;
        };
        if next.tick(1).running {
            return false;
        }
        let next = self.replacement.take().unwrap();
        // The top row follows the newest match, so files changed since the
        // cached snapshot appear under the cursor. A moved cursor, or a queued
        // action, keeps the file the user actually saw. While a new query is
        // matching, Enter requests its first result.
        let selected = if self.focus.is_some() {
            self.focus.clone()
        } else if self.selected == 0 && (self.pending.is_none() || self.matching) {
            None
        } else {
            self.current_path()
        };
        let snapshot = next.snapshot();
        let position = selected.as_ref().and_then(|path| {
            snapshot
                .matched_items(..)
                .position(|item| &item.data.path == path)
        });
        self.selected = position.unwrap_or(0);
        if position.is_some() || self.replacement_complete {
            self.focus = None;
        }
        let lost_selection = if self.marked.is_empty() {
            self.replacement_complete && selected.is_some() && position.is_none()
        } else {
            let marked = self.marked.len();
            let present: std::collections::HashSet<_> = (0..snapshot.item_count())
                .filter_map(|i| snapshot.get_item(i).map(|item| &item.data.path))
                .collect();
            self.marked.retain(|path| present.contains(path));
            self.marked.len() != marked
        };
        if lost_selection && self.pending.take().is_some() {
            self.error = Some("Selection changed during refresh. Please select again.".into());
        }
        self.matcher = *next;
        self.matching = false;
        self.loaded = true;
        self.complete = self.replacement_complete;
        true
    }

    fn update_query(&mut self) {
        self.matching = true;
        self.matcher.pattern.reparse(
            0,
            &self.query,
            CaseMatching::Smart,
            Normalization::Smart,
            false,
        );
        if let Some(next) = &mut self.replacement {
            next.pattern.reparse(
                0,
                &self.query,
                CaseMatching::Smart,
                Normalization::Smart,
                false,
            );
        }
        self.selected = 0;
        self.offset = 0;
        self.focus = None;
        self.pending = None;
        self.error = None;
    }

    fn insert(&mut self, text: &str) {
        input::insert_text(&mut self.query, &mut self.cursor, text);
        self.update_query();
    }

    fn count(&self) -> usize {
        self.matcher.snapshot().matched_item_count() as usize
    }

    fn selection_ready(&self) -> bool {
        self.loaded
            && self.focus.is_none()
            && self.replacement.is_none()
            && (self.complete || self.query.is_empty())
    }

    fn tick_matcher(&mut self, timeout: u64) -> nucleo::Status {
        let status = self.matcher.tick(timeout);
        self.matching = status.running;
        status
    }

    fn move_by(&mut self, delta: isize) {
        self.focus = None;
        self.selected = self
            .selected
            .saturating_add_signed(delta)
            .min(self.count().saturating_sub(1));
    }

    fn current_path(&self) -> Option<PathBuf> {
        self.matcher
            .snapshot()
            .get_matched_item(self.selected as u32)
            .map(|item| item.data.path.clone())
    }

    fn toggle(&mut self, backwards: bool) {
        if self.options.pdf || self.options.recent {
            return;
        }
        if let Some(path) = self.current_path() {
            if let Some(index) = self.marked.iter().position(|marked| marked == &path) {
                self.marked.remove(index);
            } else {
                self.marked.push(path);
            }
            self.move_by(if backwards { -1 } else { 1 });
        }
    }

    fn choose(&mut self, choice: Choice) -> Option<Selection> {
        let paths = if self.marked.is_empty() {
            vec![self.current_path()?]
        } else {
            self.marked.clone()
        };
        let action = match choice {
            Choice::Default if self.options.recent => {
                self.menu = Some((paths[0].clone(), 0));
                return None;
            }
            Choice::Default if self.options.pdf => SelectionAction::OpenPdf(None),
            Choice::Default => SelectionAction::Copy,
            Choice::Action(action) => action,
        };
        if action == SelectionAction::Path && paths.len() != 1 {
            self.error = Some("Select one file to copy its path".into());
            return None;
        }
        Some(Selection { paths, action })
    }

    /// Queue file actions until matching completes so typing followed by Enter selects a current row.
    fn key(&mut self, key: KeyEvent) -> Result<Option<PickerExit>> {
        if key.kind == KeyEventKind::Release {
            return Ok(None);
        }
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        if ctrl && key.code == KeyCode::Char('c') {
            return Ok(Some(PickerExit::Closed));
        }
        let view = self.filename_view();
        if self.help.key(
            key,
            view.is_some() && self.mode == Mode::Normal && self.jump.is_none(),
        ) {
            return Ok(None);
        }
        if let Some(view) = view
            && self.mode == Mode::Leader
        {
            self.mode = Mode::Normal;
            match leader::action(view, key.code) {
                Some(leader::Action::Contents) => {
                    return Ok(Some(PickerExit::SearchPdfContents(self.query.clone())));
                }
                Some(leader::Action::BrowseAll) => self.browse_all_files()?,
                Some(leader::Action::ChooseFolder) => return Ok(Some(PickerExit::ChooseFolder)),
                Some(leader::Action::SelectedFolder) => self.enter_selected_folder()?,
                Some(leader::Action::Select(action)) => self.pending = Some(Choice::Action(action)),
                Some(leader::Action::Refresh) => {
                    self.refresh_scope(self.initial.root.clone(), self.initial.all)?
                }
                Some(leader::Action::IncludeHidden) => {
                    self.refresh_scope(self.initial.root.clone(), true)?
                }
                Some(leader::Action::WholeComputer) => {
                    self.refresh_scope(PathBuf::from("/"), true)?
                }
                Some(leader::Action::Sort) => self.toggle_sort()?,
                Some(leader::Action::History) => {
                    return Ok(Some(PickerExit::History(trails::Request::Browse)));
                }
                Some(leader::Action::RepeatLast) => {
                    return Ok(Some(PickerExit::History(trails::Request::RepeatLast)));
                }
                None => {}
            }
            return Ok(None);
        }
        if view.is_some() && key.code == KeyCode::Esc && self.jump.take().is_some() {
            return Ok(None);
        }
        let key = if view.is_some() && self.jump.is_none() {
            let Some(key) = self.mode.translate(key) else {
                return Ok(None);
            };
            key
        } else {
            key
        };
        if key.code == KeyCode::Esc {
            if let Some(previous) = self.folder_parent.take().or_else(|| self.pdf_parent.take()) {
                *self = *previous;
                if let Err(error) = self.refresh() {
                    self.error = Some(error.to_string());
                }
                return Ok(None);
            }
            return Ok(Some(PickerExit::Closed));
        }
        if let Some((_, selected)) = &mut self.menu {
            match key.code {
                KeyCode::Up => *selected = selected.saturating_sub(1),
                KeyCode::Down => *selected = (*selected + 1).min(2),
                KeyCode::Char('o') => *selected = 0,
                KeyCode::Char('c') => *selected = 1,
                KeyCode::Char('a') => *selected = 2,
                KeyCode::Enter => self.pending = Some(Choice::Default),
                _ => {}
            }
            return Ok(None);
        }
        if key.modifiers.contains(KeyModifiers::ALT) && matches!(key.code, KeyCode::Char('s' | 'S'))
        {
            self.jump = if self.jump.is_some() {
                None
            } else {
                Some(Jump {
                    labels: labels(self.count().saturating_sub(self.offset).min(self.rows)),
                    prefix: String::new(),
                })
            };
            return Ok(None);
        }
        if let Some(jump) = &mut self.jump {
            match key.code {
                KeyCode::Backspace => {
                    jump.prefix.pop();
                }
                KeyCode::Char(c) => {
                    jump.prefix.extend(c.to_uppercase());
                    if let Some(index) = jump.labels.iter().position(|label| label == &jump.prefix)
                    {
                        self.selected = self.offset + index;
                        self.jump = None;
                        self.mode = Mode::Normal;
                    } else if !jump
                        .labels
                        .iter()
                        .any(|label| label.starts_with(&jump.prefix))
                    {
                        self.jump = None;
                    }
                }
                _ => {}
            }
            return Ok(None);
        }
        match key.code {
            KeyCode::Enter => self.pending = Some(Choice::Default),
            KeyCode::Down => self.move_by(1),
            KeyCode::Up => self.move_by(-1),
            KeyCode::PageDown => self.move_by(self.rows as isize),
            KeyCode::PageUp => self.move_by(-(self.rows as isize)),
            KeyCode::Tab => self.toggle(false),
            KeyCode::BackTab => self.toggle(true),
            KeyCode::Char('f') if ctrl && view.is_some() => self.move_by(self.rows as isize),
            KeyCode::Char('b') if ctrl && view.is_some() => self.move_by(-(self.rows as isize)),
            KeyCode::Char('d') if ctrl => self.move_by((self.rows / 2).max(1) as isize),
            KeyCode::Char('u') if ctrl => self.move_by(-((self.rows / 2).max(1) as isize)),
            KeyCode::Char('n') if ctrl => self.move_by(1),
            KeyCode::Char('p') if ctrl => self.move_by(-1),
            KeyCode::Char('o') if ctrl => {
                self.pending = Some(Choice::Action(SelectionAction::Open))
            }
            KeyCode::Char('g') if ctrl => {
                self.pending = Some(Choice::Action(SelectionAction::Drag))
            }
            KeyCode::Char('y') if ctrl => {
                self.pending = Some(Choice::Action(SelectionAction::Path))
            }
            KeyCode::Char('t') if ctrl => self.toggle_sort()?,
            KeyCode::Char('r') if ctrl => {
                self.refresh_scope(self.initial.root.clone(), self.initial.all)?
            }
            KeyCode::Char('a') if ctrl && !self.options.pdf => {
                self.refresh_scope(self.initial.root.clone(), true)?
            }
            KeyCode::Char('s') if ctrl && !self.options.pdf => {
                self.refresh_scope(PathBuf::from("/"), true)?
            }
            KeyCode::Home if view.is_some() && self.mode != Mode::Insert => self.selected = 0,
            KeyCode::End if view.is_some() && self.mode != Mode::Insert => {
                self.selected = self.count().saturating_sub(1)
            }
            _ if (view.is_none() || self.mode == Mode::Insert)
                && input::edit(&mut self.query, &mut self.cursor, key) =>
            {
                self.update_query()
            }
            _ => {}
        }
        Ok(None)
    }

    fn finish_menu(&mut self) -> Option<Selection> {
        let (path, index) = self.menu.take()?;
        let action = match index {
            0 if path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf")) =>
            {
                SelectionAction::OpenPdf(None)
            }
            0 => SelectionAction::Open,
            1 => SelectionAction::Path,
            _ => SelectionAction::Copy,
        };
        Some(Selection {
            paths: vec![path],
            action,
        })
    }

    fn draw(&mut self, frame: &mut Frame) {
        let p = self.palette;
        let base = Style::default().fg(p.fg).bg(p.bg);
        let area = frame.area();
        frame.render_widget(Block::default().style(base), area);
        let inner = area.inner(ratatui::layout::Margin::new(2, 1));
        let view = self.filename_view();
        let menu_view = view.filter(|_| self.mode == Mode::Leader);
        let footer_height = if view.is_some() || self.options.recent {
            2
        } else {
            3
        };
        let footer = leader::footer_layout(inner, footer_height + 1, menu_view);
        let reveal = self.reveal.progress(menu_view.is_some());
        let (main, status) = (footer.main, footer.status);
        leader::draw_separator(frame, footer.separator, p);
        let [heading, search, files] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Length(3),
            Constraint::Min(1),
        ])
        .areas(main);
        let title = if self.options.pdf {
            "Find a PDF"
        } else if self.browsing_all_files() {
            "Browse all files"
        } else if self.options.recent {
            "Recent files"
        } else {
            "Find a file"
        };
        let mut heading_line = vec![Span::styled(
            title,
            Style::default().fg(p.accent).add_modifier(Modifier::BOLD),
        )];
        if self.folder_parent.is_some() {
            heading_line.push(Span::styled(
                format!(" in {}", display_path(&self.options.root)),
                Style::default().fg(p.accent),
            ));
        }
        frame.render_widget(Paragraph::new(Line::from(heading_line)), heading);
        if view.is_some() && self.mode == Mode::Normal {
            help::badge(frame, heading, p);
        }
        let snapshot = self.matcher.snapshot();
        let count = snapshot.matched_item_count() as usize;
        let unit = self.unit();
        input::QueryBar {
            text: &self.query,
            cursor: self.cursor,
            mode: view.map(|_| self.mode),
            count: format!("{count} / {} {unit}", snapshot.item_count()),
            focused: !self.help.open && self.jump.is_none() && self.menu.is_none(),
        }
        .draw(frame, search, p);
        let rows = files.height.max(1) as usize;
        if self.rows != rows {
            self.jump = None;
            self.rows = rows;
        }
        self.selected = self.selected.min(count.saturating_sub(1));
        if self.selected < self.offset {
            self.offset = self.selected;
        }
        if self.selected >= self.offset + self.rows {
            self.offset = self.selected + 1 - self.rows;
        }
        let end = (self.offset + self.rows).min(count);
        let items: Vec<_> = snapshot
            .matched_items(self.offset as u32..end as u32)
            .enumerate()
            .map(|(row, item)| {
                let mut spans = vec![Span::styled(
                    if self.marked.contains(&item.data.path) {
                        "* "
                    } else {
                        "  "
                    },
                    Style::default().fg(p.accent),
                )];
                let mut reserved = 4;
                if let Some(jump) = &self.jump {
                    let label = &jump.labels[row];
                    reserved += label.width() + 1;
                    spans.push(Span::styled(
                        if label.starts_with(&jump.prefix) {
                            format!("{label} ")
                        } else {
                            " ".repeat(label.width() + 1)
                        },
                        Style::default().fg(p.accent).add_modifier(Modifier::BOLD),
                    ));
                }
                let mut indices = Vec::new();
                snapshot.pattern().column_pattern(0).indices(
                    item.matcher_columns[0].slice(..),
                    &mut self.highlighter,
                    &mut indices,
                );
                indices.sort_unstable();
                indices.dedup();
                let graphemes: Vec<_> = item.data.display.graphemes(true).collect();
                let available = (files.width as usize).saturating_sub(reserved);
                let mut width = item.data.display.width();
                let mut start = 0;
                if width > available {
                    while start < graphemes.len() && width > available.saturating_sub(1) {
                        width = width.saturating_sub(graphemes[start].width());
                        start += 1;
                    }
                    if available > 0 {
                        spans.push(Span::styled("…", Style::default().fg(p.muted)));
                    }
                }
                for (i, grapheme) in graphemes.iter().enumerate().skip(start) {
                    let style = if indices.binary_search(&(i as u32)).is_ok() {
                        Style::default().fg(p.accent).add_modifier(Modifier::BOLD)
                    } else {
                        Style::default().fg(p.fg)
                    };
                    spans.push(Span::styled(grapheme.to_string(), style));
                }
                ListItem::new(Line::from(spans))
            })
            .collect();
        let mut state = ListState::default().with_selected(if count == 0 {
            None
        } else {
            Some(self.selected - self.offset)
        });
        frame.render_stateful_widget(
            List::new(items)
                .highlight_symbol("> ")
                .highlight_spacing(HighlightSpacing::Always)
                .highlight_style(Style::default().bg(p.selected)),
            files,
            &mut state,
        );
        if count == 0 {
            frame.render_widget(
                Paragraph::new(if self.updating {
                    "Loading files…"
                } else {
                    "No matching files"
                })
                .style(Style::default().fg(p.muted)),
                files,
            );
        }
        let scope = if self.options.root == Path::new("/") {
            "whole PC".to_owned()
        } else if self.options.all {
            "all files".to_owned()
        } else {
            display_path(&self.options.root)
        };
        let detail = self.error.clone().unwrap_or_else(|| {
            if !self.complete && count > 0 {
                return "Loading remaining files…".into();
            }
            format!(
                "{} · {}{}{}",
                scope,
                self.options.sort.label(),
                if self.updating { " · updating…" } else { "" },
                if self.marked.is_empty() {
                    String::new()
                } else {
                    format!(" · {} selected", self.marked.len())
                }
            )
        });
        frame.render_widget(
            Paragraph::new(detail).style(Style::default().fg(p.muted)),
            status,
        );
        let hints = if self.options.recent {
            "Enter choose action   Alt+S jump   Ctrl+D/U half page\nCtrl+T sort   Ctrl+R refresh   Esc close"
        } else if self.options.pdf {
            match self.mode {
                Mode::Insert => "Type to filter   Enter open PDF   Esc normal mode",
                Mode::Leader => "",
                _ => {
                    "Space actions   / filter filenames   j/k move   Enter open PDF   Esc close\ngg/G first/last   Ctrl+D/U half page"
                }
            }
        } else if self.browsing_all_files() {
            match self.mode {
                Mode::Insert => {
                    "Type to find files   Tab mark   Enter copy files   Esc normal mode"
                }
                Mode::Leader => "",
                _ => {
                    "Space actions   / filter   j/k move   Tab mark   Enter copy files   Esc back to PDFs"
                }
            }
        } else {
            "Enter copy   Ctrl+O open   Ctrl+G drag   Ctrl+Y path   Tab select\nAlt+S jump   Ctrl+D/U half page   Ctrl+T sort   Ctrl+R refresh\nCtrl+A all files   Ctrl+S whole PC   Esc close"
        };
        let hints = if self.folder_parent.is_some() {
            hints
                .replace("Esc close", "Esc leave folder")
                .replace("Esc back to PDFs", "Esc leave folder")
        } else {
            hints.to_owned()
        };
        frame.render_widget(
            Paragraph::new(hints).style(Style::default().fg(p.muted)),
            footer.hints,
        );
        if let Some(view) = menu_view {
            leader::draw_hint(frame, footer.hints, p, reveal);
            leader::draw(frame, &footer, view, p, reveal);
        }
        if let Some((path, selected)) = &self.menu {
            let popup = Rect::new(
                area.x + area.width.saturating_sub(64) / 2,
                area.y + area.height.saturating_sub(9) / 2,
                area.width.min(64),
                area.height.min(9),
            );
            frame.render_widget(Clear, popup);
            let block = Block::bordered()
                .border_type(BorderType::Rounded)
                .title(" Choose an action ")
                .style(base)
                .border_style(Style::default().fg(p.accent));
            let content = block.inner(popup);
            frame.render_widget(block, popup);
            let [name, actions] =
                Layout::vertical([Constraint::Length(2), Constraint::Min(1)]).areas(content);
            frame.render_widget(
                Paragraph::new(display_path(path)).wrap(Wrap { trim: false }),
                name,
            );
            let mut state = ListState::default().with_selected(Some(*selected));
            frame.render_stateful_widget(
                List::new(["o  Open", "c  Copy path", "a  Copy attachment"])
                    .highlight_symbol("> ")
                    .highlight_style(Style::default().bg(p.selected)),
                actions,
                &mut state,
            );
        }
        if let Some(view) = view {
            self.help.draw(frame, view, p);
        }
    }
}

fn outcome(selection: &Selection) -> history::Outcome {
    let (action, page) = match selection.action {
        SelectionAction::Copy => (history::Action::Copy, None),
        SelectionAction::Path => (history::Action::Path, None),
        SelectionAction::Drag => (history::Action::Drag, None),
        SelectionAction::Open => (history::Action::Open, None),
        SelectionAction::OpenDirectory => (history::Action::OpenDirectory, None),
        SelectionAction::Trash => (history::Action::Trash, None),
        SelectionAction::OpenPdf(page) => (history::Action::OpenPdf, page),
    };
    history::Outcome {
        action,
        paths: selection.paths.clone(),
        page,
    }
}

/// The trail this session took, when it started from the PDF list and either
/// chose something or went somewhere beyond the first list.
fn session_trail(
    picker: &Picker,
    contents: Option<&str>,
    selection: Option<&Selection>,
) -> Option<history::Trail> {
    let mut steps = picker.steps();
    if steps.first()?.view != history::View::Pdfs {
        return None;
    }
    if let Some(query) = contents {
        steps.push(history::Step {
            view: history::View::Contents,
            root: picker.options.root.clone(),
            all: picker.options.all,
            query: query.to_owned(),
        });
    }
    if selection.is_none() && steps.len() < 2 && steps.iter().all(|s| s.query.is_empty()) {
        return None;
    }
    Some(history::Trail {
        at: history::now(),
        steps,
        outcome: selection.map(outcome),
    })
}

/// How long a query must stay unchanged before it counts as a search.
const SEARCH_SETTLE: Duration = Duration::from_millis(900);

/// Saves this session's trail as soon as it reaches a new place, each query
/// once typing pauses, and the final choice, so a window closed from outside
/// still leaves its route and searches behind. History is a convenience:
/// failing to save never blocks the chosen action.
struct Recorder {
    path: Option<PathBuf>,
    session: String,
    saved: Option<history::Trail>,
    typing: Option<(history::Trail, std::time::Instant)>,
    save_error: Option<io::Error>,
}

fn same_place(a: &history::Step, b: &history::Step) -> bool {
    a.view == b.view && a.root == b.root
}

/// Whether `next` clears a query that `saved` searched for.
fn dropped_search(saved: &history::Trail, next: &history::Trail) -> bool {
    saved
        .steps
        .iter()
        .zip(&next.steps)
        .any(|(a, b)| same_place(a, b) && !a.query.is_empty() && b.query.is_empty())
}

/// Whether `next` replaces a query `saved` searched for instead of refining
/// it. The earlier search then stays in history as its own trail.
fn starts_new_search(saved: &history::Trail, next: &history::Trail) -> bool {
    dropped_search(saved, next)
        || saved.steps.iter().zip(&next.steps).any(|(a, b)| {
            same_place(a, b)
                && !a.query.is_empty()
                && !a.query.starts_with(&b.query)
                && !b.query.starts_with(&a.query)
        })
}

impl Recorder {
    fn new() -> Self {
        Self {
            path: history::default_path(),
            session: history::new_session(),
            saved: None,
            typing: None,
            save_error: None,
        }
    }

    /// Whether `trail` only backs out of the route already saved.
    fn retreats(&self, trail: &history::Trail) -> bool {
        self.saved.as_ref().is_some_and(|saved| {
            let (saved, route) = (saved.route(), trail.route());
            route.len() < saved.len() && saved.starts_with(&route)
        })
    }

    /// Called continuously: new places save at once, queries once they settle.
    fn observe(&mut self, picker: &Picker, contents: Option<&str>) {
        let Some(trail) = session_trail(picker, contents, None) else {
            self.typing = None;
            return;
        };
        let saved = self.saved.as_ref();
        let unchanged = saved.is_some_and(|s| s.steps == trail.steps);
        let new_place = trail.route().len() > 1 && saved.is_none_or(|s| s.route() != trail.route());
        // A cleared query is not a search; wait for the next one.
        let cleared = saved.is_some_and(|s| dropped_search(s, &trail));
        if unchanged || cleared || self.retreats(&trail) {
            self.typing = None;
        } else if new_place {
            self.write(trail);
        } else {
            match &self.typing {
                Some((typed, since)) if typed.steps == trail.steps => {
                    if since.elapsed() >= SEARCH_SETTLE {
                        self.write(trail);
                    }
                }
                _ => self.typing = Some((trail, std::time::Instant::now())),
            }
        }
    }

    /// Saves the final queries and choice. Closing after Esc or clearing a
    /// query keeps what was already saved.
    fn finish(&mut self, picker: &Picker, contents: Option<&str>, selection: Option<&Selection>) {
        let Some(trail) = session_trail(picker, contents, selection) else {
            return;
        };
        let cleared = self
            .saved
            .as_ref()
            .is_some_and(|s| dropped_search(s, &trail));
        if selection.is_some() || !(cleared || self.retreats(&trail)) {
            self.write(trail);
        }
    }

    fn write(&mut self, trail: history::Trail) {
        if self
            .saved
            .as_ref()
            .is_some_and(|saved| starts_new_search(saved, &trail))
        {
            self.session = history::new_session();
        }
        if let Some(path) = &self.path
            && let Err(error) = history::save(path, &self.session, &trail)
        {
            self.save_error = Some(error);
        }
        self.saved = Some(trail);
        self.typing = None;
    }
}

/// Opens the history view or picks the latest trail, then replays the choice.
/// Returns whether a trail was replayed and the content query it ended in.
fn open_history(
    terminal: &mut ratatui::DefaultTerminal,
    picker: &mut Picker,
    recorder: &Recorder,
    request: trails::Request,
) -> Result<Option<Option<String>>> {
    let Some(path) = &recorder.path else {
        picker.error = Some("History is turned off (FILE_PICKER_HISTORY is empty)".into());
        return Ok(None);
    };
    let replay = match request {
        trails::Request::Browse => {
            trails::choose(terminal, path, &recorder.session, picker.palette)?
        }
        trails::Request::RepeatLast => match history::load_except(path, &recorder.session).last() {
            Some(trail) => Some(trails::Replay::exact(trail)),
            None => {
                picker.error = Some("No history yet".into());
                None
            }
        },
    };
    let Some(replay) = replay else {
        return Ok(None);
    };
    match picker.replay(replay) {
        Ok(contents) => Ok(Some(contents)),
        Err(error) => {
            picker.error = Some(error.to_string());
            Ok(None)
        }
    }
}

struct PasteMode;
impl Drop for PasteMode {
    fn drop(&mut self) {
        let _ = execute!(io::stdout(), DisableBracketedPaste);
    }
}

pub(super) fn pick(options: &Options, initial_content: Option<&str>) -> Result<Option<Selection>> {
    // The cached snapshot loads while the desktop palette is detected.
    let scan = Scan::spawn(options, crate::window_start())?;
    let mut picker = Picker::new(options);
    picker.follow(scan);
    let mut recorder = Recorder::new();
    let result = ratatui::run(|terminal| {
        execute!(io::stdout(), EnableBracketedPaste)?;
        let _paste = PasteMode;
        let mut redraw = true;
        let mut content_query = initial_content.map(str::to_owned);
        loop {
            if let Some(query) = content_query.take() {
                let mut observe = |query: &str| recorder.observe(&picker, Some(query));
                let result = pdf::pick(
                    terminal,
                    &picker.options,
                    query,
                    picker.palette,
                    &mut observe,
                );
                match result {
                    Ok((pdf::Exit::Back, _)) => picker.mode = Mode::Normal,
                    Ok((pdf::Exit::History(request), query)) => {
                        content_query =
                            match open_history(terminal, &mut picker, &recorder, request)? {
                                Some(replayed) => replayed,
                                // Nothing replayed: resume the same content search.
                                None => Some(query),
                            };
                        redraw = true;
                        continue;
                    }
                    Ok((pdf::Exit::Scope(target, query), _)) => {
                        let folder = match target {
                            pdf::ScopeTarget::Folder(folder) => Some(folder),
                            pdf::ScopeTarget::Choose => folder::choose(terminal, &mut picker)?,
                        };
                        if let Some(folder) = folder
                            && let Err(error) = picker.enter_folder(folder)
                        {
                            picker.error = Some(error.to_string());
                        }
                        // Resume the same content query in the chosen scope.
                        content_query = Some(query);
                        redraw = true;
                        continue;
                    }
                    Ok((pdf::Exit::Closed, query)) => {
                        recorder.finish(&picker, Some(&query), None);
                        return Ok(None);
                    }
                    Ok((pdf::Exit::Selected(selection), query)) => {
                        recorder.finish(&picker, Some(&query), Some(&selection));
                        return Ok(Some(selection));
                    }
                    Err(error) => picker.error = Some(error.to_string()),
                }
                redraw = true;
            }
            recorder.observe(&picker, None);
            redraw |= picker.poll_scan();
            // Freeze the snapshot while jump labels refer to the visible rows.
            let running = if picker.jump.is_none() {
                let status = picker.tick_matcher(1);
                redraw |= status.changed;
                status.running
            } else {
                true
            };
            if !picker.help.open
                && !running
                && picker.selection_ready()
                && let Some(choice) = picker.pending.take()
            {
                let selection = if picker.menu.is_some() {
                    picker.finish_menu()
                } else {
                    picker.choose(choice)
                };
                if let Some(selection) = selection {
                    if let Err(error) = crate::checked_files(selection.paths.clone()) {
                        picker.marked.retain(|path| path.is_file());
                        picker.refresh()?;
                        picker.error = Some(format!("{error}; refreshing files…"));
                        redraw = true;
                        continue;
                    }
                    if selection.action == SelectionAction::Trash
                        && !confirm::run(terminal, &selection.paths, picker.palette)?
                    {
                        redraw = true;
                        continue;
                    }
                    recorder.finish(&picker, None, Some(&selection));
                    return Ok(Some(selection));
                }
            }
            if redraw {
                terminal.draw(|frame| picker.draw(frame))?;
                redraw = picker.reveal.animating();
            }
            let delay = if redraw {
                16
            } else if running || picker.updating || picker.replacement.is_some() {
                8
            } else {
                250
            };
            if !event::poll(Duration::from_millis(delay))? {
                continue;
            }
            redraw = true;
            match event::read()? {
                Event::Key(key) => match picker.key(key)? {
                    Some(PickerExit::SearchPdfContents(query)) => content_query = Some(query),
                    Some(PickerExit::ChooseFolder) => {
                        if let Some(folder) = folder::choose(terminal, &mut picker)? {
                            picker.enter_folder(folder)?;
                        }
                    }
                    Some(PickerExit::History(request)) => {
                        if let Some(contents) =
                            open_history(terminal, &mut picker, &recorder, request)?
                        {
                            content_query = contents;
                        }
                    }
                    Some(PickerExit::Closed) => {
                        recorder.finish(&picker, None, None);
                        return Ok(None);
                    }
                    None => {}
                },
                Event::Paste(text)
                    if !picker.help.open
                        && picker.jump.is_none()
                        && picker.menu.is_none()
                        && (picker.filename_view().is_none() || picker.mode == Mode::Insert) =>
                {
                    picker.insert(&text)
                }
                Event::Resize(_, _) => picker.jump = None,
                _ => {}
            }
        }
    });
    // Report once after restoring the terminal, without disrupting the chosen action.
    if let Some(error) = recorder.save_error {
        use std::io::Write;
        let _ = writeln!(io::stderr(), "file-picker: could not save history: {error}");
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::{Terminal, backend::TestBackend};
    use std::time::Instant;

    fn fixture(names: &[PathBuf]) -> Picker {
        let mut picker = Picker::new(&Options::parse([]).unwrap());
        let injector = picker.matcher.injector();
        for path in names {
            injector.push(
                File {
                    path: path.clone(),
                    display: display_path(path),
                },
                |file, columns| {
                    columns[0] = file.display.as_str().into();
                },
            );
        }
        settle(&mut picker);
        picker.loaded = true;
        picker.complete = true;
        picker
    }

    fn settle(picker: &mut Picker) {
        let start = Instant::now();
        while picker.tick_matcher(10).running {
            assert!(start.elapsed() < Duration::from_secs(3));
            thread::sleep(Duration::from_millis(1));
        }
    }

    fn refresh_files(picker: &mut Picker, paths: &[PathBuf], complete: bool) {
        picker.receive(Update::Snapshot(Box::new(fixture(paths).matcher), complete));
        let start = Instant::now();
        while !picker.replace_if_ready() {
            assert!(start.elapsed() < Duration::from_secs(3));
            thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn fuzzy_unicode_search_and_multiselect_preserve_exact_paths() {
        let names = [
            PathBuf::from("/tmp/ø paper\nfinal.pdf"),
            PathBuf::from("/tmp/another.pdf"),
        ];
        let mut picker = fixture(&names);
        picker.insert("øpp");
        settle(&mut picker);
        assert_eq!(picker.count(), 1);
        assert_eq!(picker.current_path(), Some(names[0].clone()));
        picker.toggle(false);
        picker.query.clear();
        picker.cursor = 0;
        picker.update_query();
        settle(&mut picker);
        picker.selected = 1;
        picker.toggle(false);
        assert_eq!(picker.choose(Choice::Default).unwrap().paths, names);
        assert!(
            picker
                .choose(Choice::Action(SelectionAction::Path))
                .is_none()
        );
        picker.selected = 1;
        picker.toggle(true);
        assert_eq!(picker.marked, [names[0].clone()]);
        picker.toggle(true);
        assert!(picker.marked.is_empty());
        picker.selected = 1;
        picker.toggle(true);
        assert_eq!(picker.marked, [names[1].clone()]);
    }

    #[test]
    fn folder_chooser_uses_the_waiting_filename_feed_in_pdf_contents() {
        let options = Options::parse(["--pdf-contents".into(), "/n".into()]).unwrap();
        for replay in [false, true] {
            let mut picker = Picker::new(&options);
            if replay {
                let trail = session_trail(&picker, Some("loss"), None).unwrap();
                let query = picker.replay(trails::Replay::exact(&trail)).unwrap();
                assert_eq!(query.as_deref(), Some("loss"));
            } else {
                picker.follow(Scan::start(&options).unwrap());
            }
            let (sender, receiver) = mpsc::channel();
            picker.scan.as_mut().unwrap().reader = receiver;
            assert!(picker.poll_folders(true).is_none());
            if replay {
                refresh_files(&mut picker, &["/n/root.pdf".into()], true);
            } else {
                refresh_files(&mut picker, &["/n/ml/week.pdf".into()], false);
            }
            assert!(picker.poll_folders(true).is_none());
            read_updates(
                b"fresh\0/n/ml/week.pdf\0/n/os/slides.pdf\0\0ready\0".as_slice(),
                &sender,
            )
            .unwrap();
            let start = Instant::now();
            let folders = loop {
                if let Some(folders) = picker.poll_folders(false) {
                    break folders;
                }
                assert!(start.elapsed() < Duration::from_secs(3));
                thread::sleep(Duration::from_millis(1));
            };
            assert_eq!(folders.len(), 2);
            assert_eq!(folders[0].path, Path::new("/n/ml"));
            assert_eq!(folders[1].path, Path::new("/n/os"));
        }
    }

    #[test]
    fn folder_chooser_stops_waiting_on_a_failed_feed() {
        let options = Options::parse(["--pdf-contents".into()]).unwrap();
        let mut picker = Picker::new(&options);
        picker.follow(Scan::start(&options).unwrap());
        let (sender, receiver) = mpsc::channel();
        picker.scan.as_mut().unwrap().reader = receiver;
        sender
            .send(ScanEvent::Finished(Err(io::Error::other("scan failed"))))
            .unwrap();
        assert!(picker.poll_folders(true).unwrap().is_empty());
        assert_eq!(picker.error.as_deref(), Some("scan failed"));
    }

    #[test]
    fn folder_scope_narrows_to_the_selected_pdf_folder_and_escape_restores_the_list() {
        let names = [
            PathBuf::from("/n/ml/lectures/week2.pdf"),
            PathBuf::from("/n/os/slides.pdf"),
            PathBuf::from("/n/ml/lectures/week1.pdf"),
        ];
        let mut picker = fixture(&names);
        picker.options.pdf = true;
        picker.options.root = PathBuf::from("/n");
        picker.scope = (picker.options.root.clone(), false, true, false);
        picker.mode = Mode::Normal;
        picker.selected = 1;
        let folders: Vec<_> = picker
            .poll_folders(true)
            .unwrap()
            .into_iter()
            .map(|folder| (folder.path, folder.files))
            .collect();
        assert_eq!(
            folders,
            [
                (PathBuf::from("/n/os"), 1),
                (PathBuf::from("/n/ml/lectures"), 2),
                (PathBuf::from("/n/ml"), 2),
            ]
        );

        let press = |picker: &mut Picker, code| {
            picker.key(KeyEvent::new(code, KeyModifiers::NONE)).unwrap()
        };
        press(&mut picker, KeyCode::Char(' '));
        assert!(matches!(
            press(&mut picker, KeyCode::Char('f')),
            Some(PickerExit::ChooseFolder)
        ));
        press(&mut picker, KeyCode::Char(' '));
        assert!(press(&mut picker, KeyCode::Char('p')).is_none());
        assert_eq!(picker.options.root, Path::new("/n/os"));
        assert_eq!(picker.initial.root, Path::new("/n/os"));
        assert!(picker.options.pdf && picker.mode == Mode::Normal);
        assert_eq!(
            picker.filename_view().map(|view| view.bindings()[0].0),
            Some('s')
        );

        assert!(press(&mut picker, KeyCode::Esc).is_none());
        assert_eq!(picker.options.root, Path::new("/n"));
        assert_eq!(picker.current_path(), Some(names[1].clone()));
        assert!(picker.folder_parent.is_none());
        assert!(matches!(
            press(&mut picker, KeyCode::Esc),
            Some(PickerExit::Closed)
        ));
    }

    #[test]
    fn folder_scope_inside_all_files_keeps_the_all_files_view() {
        let mut picker = fixture(&["/n/docs/notes.txt".into()]);
        picker.options.root = PathBuf::from("/n");
        picker.pdf_parent = Some(Box::new(fixture(&[])));
        picker.enter_selected_folder().unwrap();
        assert_eq!(picker.options.root, Path::new("/n/docs"));
        assert!(picker.browsing_all_files());
        assert!(picker.mode == Mode::Insert);
        assert!(matches!(
            picker.filename_view(),
            Some(leader::View::AllFiles)
        ));
    }

    #[test]
    fn session_trails_replay_into_the_same_folders_queries_and_file() {
        let week = PathBuf::from("/n/ml/week3.pdf");
        let mut picker = fixture(&["/n/os/slides.pdf".into(), week.clone()]);
        picker.options.pdf = true;
        picker.options.root = PathBuf::from("/n");
        picker.insert("week");
        picker.enter_folder(PathBuf::from("/n/ml")).unwrap();
        picker.insert("wk3");
        let selection = Selection {
            paths: vec![week.clone()],
            action: SelectionAction::OpenPdf(None),
        };
        assert!(
            session_trail(&fixture(&[]), None, None).is_none(),
            "only PDF-picker sessions are recorded"
        );
        let trail = session_trail(&picker, None, Some(&selection)).unwrap();
        assert_eq!(
            trail
                .steps
                .iter()
                .map(|s| (s.root.to_str().unwrap(), s.query.as_str()))
                .collect::<Vec<_>>(),
            [("/n", "week"), ("/n/ml", "wk3")]
        );
        let with_contents = session_trail(&picker, Some("loss"), None).unwrap();
        assert_eq!(with_contents.steps[2].view, history::View::Contents);

        let mut replayed = Picker::new(&Options::parse([]).unwrap());
        assert_eq!(
            replayed.replay(trails::Replay::exact(&trail)).unwrap(),
            None
        );
        assert_eq!(replayed.options.root, Path::new("/n/ml"));
        assert!(replayed.options.pdf && replayed.mode == Mode::Normal);
        assert_eq!((replayed.query.as_str(), replayed.cursor), ("wk3", 3));
        assert_eq!(replayed.focus, Some(week.clone()));
        let found = matcher();
        found.injector().push(
            File {
                path: week.clone(),
                display: display_path(&week),
            },
            |file, columns| columns[0] = file.display.as_str().into(),
        );
        replayed.receive(Update::Snapshot(Box::new(found), true));
        let start = Instant::now();
        while !replayed.replace_if_ready() {
            assert!(start.elapsed() < Duration::from_secs(3));
            thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(replayed.current_path(), Some(week));
        assert!(replayed.focus.is_none());
        replayed
            .key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE))
            .unwrap();
        assert_eq!(replayed.options.root, Path::new("/n"));
        assert_eq!(replayed.query, "week");

        let route = trails::Replay::route(with_contents.route());
        let mut routed = Picker::new(&Options::parse([]).unwrap());
        assert_eq!(routed.replay(route).unwrap(), Some(String::new()));
        assert!(routed.query.is_empty() && routed.mode == Mode::Insert);
        assert!(routed.focus.is_none());
    }

    #[test]
    fn recorder_keeps_the_selection_when_history_cannot_be_saved() {
        let directory = tempfile::tempdir().unwrap();
        let mut recorder = Recorder {
            path: Some(directory.path().to_owned()),
            ..Recorder::new()
        };
        let mut picker = fixture(&["/n/a.pdf".into()]);
        picker.options.pdf = true;
        let selection = Selection {
            paths: vec!["/n/a.pdf".into()],
            action: SelectionAction::OpenPdf(None),
        };
        recorder.finish(&picker, None, Some(&selection));
        assert!(recorder.save_error.is_some());
        assert_eq!(recorder.saved.unwrap().outcome, Some(outcome(&selection)));
    }

    #[test]
    fn recorder_saves_each_new_place_and_keeps_the_deeper_trail_after_esc() {
        let directory = tempfile::tempdir().unwrap();
        let mut recorder = Recorder {
            path: Some(directory.path().join("history.jsonl")),
            session: "test".into(),
            ..Recorder::new()
        };
        let saved = |recorder: &Recorder| {
            history::load_except(recorder.path.as_ref().unwrap(), "other")
                .into_iter()
                .map(|t| t.steps.len())
                .collect::<Vec<_>>()
        };
        let mut picker = fixture(&["/n/ml/a.pdf".into()]);
        picker.options.pdf = true;
        picker.options.root = PathBuf::from("/n");
        recorder.observe(&picker, None);
        assert_eq!(
            saved(&recorder),
            [] as [usize; 0],
            "the first list alone is no trail"
        );
        picker.enter_folder(PathBuf::from("/n/ml")).unwrap();
        recorder.observe(&picker, None);
        assert_eq!(saved(&recorder), [2]);
        recorder.observe(&picker, Some("loss"));
        assert_eq!(saved(&recorder), [3], "one session, one trail");
        picker
            .key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE))
            .unwrap();
        recorder.observe(&picker, None);
        recorder.finish(&picker, None, None);
        assert_eq!(saved(&recorder), [3]);
        assert!(
            history::load_except(recorder.path.as_ref().unwrap(), "test").is_empty(),
            "the history view hides the session that opened it"
        );
    }

    #[test]
    fn recorder_saves_settled_searches_and_keeps_each_distinct_one() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("history.jsonl");
        let mut recorder = Recorder {
            path: Some(path.clone()),
            session: "test".into(),
            ..Recorder::new()
        };
        let settle = |recorder: &mut Recorder, picker: &Picker| {
            recorder.observe(picker, Some(&picker.query));
            if let Some((_, since)) = &mut recorder.typing {
                *since -= SEARCH_SETTLE;
            }
            recorder.observe(picker, Some(&picker.query));
        };
        let queries = || -> Vec<String> {
            history::load_except(&path, "other")
                .into_iter()
                .map(|t| t.steps.last().unwrap().query.clone())
                .collect()
        };
        let mut picker = fixture(&[]);
        picker.options.pdf = true;
        picker.options.root = PathBuf::from("/n");
        recorder.observe(&picker, Some(""));
        assert_eq!(queries(), [""], "entering content search is a new place");
        picker.query = "lamb".into();
        recorder.observe(&picker, Some(&picker.query));
        assert_eq!(queries(), [""], "typing waits for a pause");
        settle(&mut recorder, &picker);
        picker.query = "lambert law".into();
        settle(&mut recorder, &picker);
        assert_eq!(queries(), ["lambert law"], "refining replaces the search");
        picker.query = "specular".into();
        settle(&mut recorder, &picker);
        assert_eq!(queries(), ["lambert law", "specular"]);
        picker.query.clear();
        settle(&mut recorder, &picker);
        recorder.finish(&picker, Some(""), None);
        assert_eq!(queries(), ["lambert law", "specular"]);
    }

    #[test]
    fn content_search_carries_query_without_waiting_for_filename_results() {
        let mut picker = Picker::new(&Options::parse([]).unwrap());
        picker.options.pdf = true;
        picker.insert("non-maximum supression");
        picker.mode = Mode::Normal;
        assert!(
            picker
                .key(KeyEvent::new(KeyCode::Char(' '), KeyModifiers::NONE))
                .unwrap()
                .is_none()
        );
        assert!(matches!(
            picker.key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::NONE)).unwrap(),
            Some(PickerExit::SearchPdfContents(query)) if query == "non-maximum supression"
        ));
    }

    #[test]
    fn pdf_normal_mode_navigates_without_editing_the_filename_query() {
        let mut picker = fixture(&["/a.pdf".into(), "/b.pdf".into(), "/c.pdf".into()]);
        picker.options.pdf = true;
        let mut press = |key| picker.key(KeyEvent::new(key, KeyModifiers::NONE)).unwrap();
        assert!(press(KeyCode::Esc).is_none());
        assert!(press(KeyCode::Char('j')).is_none());
        assert!(press(KeyCode::Char('G')).is_none());
        assert_eq!(picker.selected, 2);
        for code in ['g', 'g'] {
            picker
                .key(KeyEvent::new(KeyCode::Char(code), KeyModifiers::NONE))
                .unwrap();
        }
        assert_eq!(picker.selected, 0);
        assert!(picker.query.is_empty());
        picker
            .key(KeyEvent::new(KeyCode::Char('/'), KeyModifiers::NONE))
            .unwrap();
        picker
            .key(KeyEvent::new(KeyCode::Char('j'), KeyModifiers::NONE))
            .unwrap();
        assert_eq!(picker.query, "j");
    }

    #[test]
    fn pdf_ctrl_j_and_k_move_the_selection_while_filtering() {
        let mut picker = fixture(&["/a.pdf".into(), "/b.pdf".into()]);
        picker.options.pdf = true;
        picker.query = "pdf".into();
        picker.cursor = 1;
        for (key, selected) in [('j', 1), ('k', 0)] {
            picker
                .key(KeyEvent::new(KeyCode::Char(key), KeyModifiers::CONTROL))
                .unwrap();
            assert_eq!(picker.selected, selected);
            assert_eq!(picker.query, "pdf");
            assert_eq!(picker.cursor, 1);
            assert!(picker.mode == Mode::Insert);
        }
    }

    #[test]
    fn help_preserves_insert_queries_and_blocks_actions_until_dismissed() {
        let mut picker = fixture(&["/tmp/a?.pdf".into()]);
        picker.options.pdf = true;
        let press = |picker: &mut Picker, code| {
            picker.key(KeyEvent::new(code, KeyModifiers::NONE)).unwrap()
        };
        press(&mut picker, KeyCode::Char('?'));
        assert_eq!(picker.query, "?");
        assert!(!picker.help.open);
        press(&mut picker, KeyCode::Esc);
        press(&mut picker, KeyCode::Char('?'));
        assert!(picker.help.open);
        press(&mut picker, KeyCode::Enter);
        assert!(picker.pending.is_none());
        assert_eq!(picker.query, "?");
        press(&mut picker, KeyCode::Esc);
        assert!(!picker.help.open);
        assert!(picker.mode == Mode::Normal);
    }

    #[test]
    fn completed_jump_from_insert_mode_accepts_a_leader_action_immediately() {
        let mut picker = fixture(&["/tmp/a.pdf".into(), "/tmp/b.pdf".into()]);
        picker.pdf_parent = Some(Box::new(fixture(&[])));
        picker.rows = 2;
        picker
            .key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::ALT))
            .unwrap();
        picker
            .key(KeyEvent::new(KeyCode::Char('B'), KeyModifiers::SHIFT))
            .unwrap();
        assert_eq!(picker.selected, 1);
        assert!(picker.mode == Mode::Normal);
        assert!(picker.query.is_empty());
        for code in [' ', 'd'] {
            picker
                .key(KeyEvent::new(KeyCode::Char(code), KeyModifiers::NONE))
                .unwrap();
        }
        assert!(matches!(
            picker.pending,
            Some(Choice::Action(SelectionAction::OpenDirectory))
        ));
    }

    #[test]
    fn unicode_query_editing_and_paste_cannot_inject_terminal_controls() {
        let mut picker = fixture(&[]);
        picker.insert("aø\x1b\nb");
        assert_eq!(picker.query, "aøb");
        picker
            .key(KeyEvent::new(KeyCode::Left, KeyModifiers::NONE))
            .unwrap();
        picker
            .key(KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE))
            .unwrap();
        assert_eq!(picker.query, "ab");
        picker.insert("æ");
        assert_eq!(picker.query, "aæb");
    }

    #[test]
    fn jump_labels_follow_viewport_and_accept_danish_lowercase() {
        assert_eq!(&labels(29)[26..], ["Æ", "Ø", "Å"]);
        assert_eq!(&labels(31)[..3], ["AA", "AB", "AC"]);
        let names: Vec<_> = (0..40)
            .map(|n| PathBuf::from(format!("/tmp/{n:02}")))
            .collect();
        let mut picker = fixture(&names);
        picker.rows = 29;
        picker
            .key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::ALT))
            .unwrap();
        picker
            .key(KeyEvent::new(KeyCode::Char('ø'), KeyModifiers::NONE))
            .unwrap();
        assert_eq!(picker.selected, 27);
        assert_eq!(picker.query, "");
        assert!(matches!(
            picker
                .key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE))
                .unwrap(),
            Some(PickerExit::Closed)
        ));
    }

    #[test]
    fn recent_pdf_menu_opens_in_zathura_and_escape_always_cancels() {
        let path = PathBuf::from("/tmp/report.PDF");
        let mut picker = fixture(std::slice::from_ref(&path));
        picker.options.recent = true;
        assert!(picker.choose(Choice::Default).is_none());
        let selection = picker.finish_menu().unwrap();
        assert_eq!(selection.action, SelectionAction::OpenPdf(None));
        assert_eq!(selection.paths, [path]);
        assert!(matches!(
            picker
                .key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE))
                .unwrap(),
            Some(PickerExit::Closed)
        ));
    }

    #[test]
    fn query_border_shows_filtered_count_even_when_the_mode_and_count_need_separate_rows() {
        let mut picker = fixture(&["/alpha.pdf".into(), "/beta.pdf".into()]);
        picker.options.pdf = true;
        picker.insert("alpha");
        settle(&mut picker);
        for (width, counter_y) in [(80, 2), (23, 4)] {
            let mut terminal = Terminal::new(TestBackend::new(width, 16)).unwrap();
            terminal.draw(|frame| picker.draw(frame)).unwrap();
            let buffer = terminal.backend().buffer();
            let row = |y| {
                (0..width)
                    .map(|x| buffer[(x, y)].symbol())
                    .collect::<String>()
            };
            assert!(row(2).contains("INSERT"));
            assert!(row(3).contains("alpha"));
            assert!(row(counter_y).contains("1 / 2 PDFs"));
        }
    }

    #[test]
    fn rendering_survives_tiny_terminals_resize_and_hostile_filenames() {
        let names = [PathBuf::from("/tmp/\x1b[31mø\nreport.pdf")];
        let mut picker = fixture(&names);
        for (width, height) in [(100, 30), (8, 5), (1, 1), (160, 50)] {
            let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
            terminal.draw(|frame| picker.draw(frame)).unwrap();
            assert!(!display_path(&names[0]).chars().any(char::is_control));
        }
    }

    #[test]
    fn index_snapshots_replace_atomically_and_preserve_query_focus_and_marks() {
        let alpha = PathBuf::from("/tmp/alpha.pdf");
        let beta = PathBuf::from("/tmp/beta.pdf");
        let mut picker = fixture(&[alpha.clone(), beta.clone()]);
        picker.marked.push(alpha.clone());
        picker.insert("beta");
        settle(&mut picker);
        let (sender, receiver) = mpsc::channel();
        read_updates(
            b"fresh\0/tmp/new.pdf\0/tmp/beta.pdf\0/tmp/alpha.pdf\0\0ready\0".as_slice(),
            &sender,
        )
        .unwrap();
        for event in receiver.try_iter() {
            if let ScanEvent::Update(update) = event {
                picker.receive(update);
            }
        }
        assert_eq!(picker.current_path(), Some(beta.clone()));
        let start = Instant::now();
        while !picker.replace_if_ready() {
            assert!(start.elapsed() < Duration::from_secs(3));
            thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(picker.query, "beta");
        assert_eq!(picker.current_path(), Some(beta));
        assert_eq!(picker.marked, [alpha]);
        assert_eq!(picker.count(), 1);
        assert_eq!(picker.matcher.snapshot().item_count(), 3);
    }

    #[test]
    fn fresh_snapshots_move_an_untouched_cursor_to_the_newest_file() {
        let old = PathBuf::from("/tmp/old.pdf");
        let older = PathBuf::from("/tmp/older.pdf");
        let refresh = |picker: &mut Picker| {
            let (sender, receiver) = mpsc::channel();
            read_updates(
                b"fresh\0/tmp/new.pdf\0/tmp/old.pdf\0/tmp/older.pdf\0\0".as_slice(),
                &sender,
            )
            .unwrap();
            for event in receiver.try_iter() {
                if let ScanEvent::Update(update) = event {
                    picker.receive(update);
                }
            }
            let start = Instant::now();
            while !picker.replace_if_ready() {
                assert!(start.elapsed() < Duration::from_secs(3));
                thread::sleep(Duration::from_millis(1));
            }
        };

        let mut untouched = fixture(&[old.clone(), older.clone()]);
        refresh(&mut untouched);
        assert_eq!(
            untouched.current_path(),
            Some(PathBuf::from("/tmp/new.pdf"))
        );

        let mut moved = fixture(&[old.clone(), older.clone()]);
        moved.move_by(1);
        refresh(&mut moved);
        assert_eq!(moved.current_path(), Some(older.clone()));

        let mut accepted = fixture(&[old.clone(), older]);
        accepted.pending = Some(Choice::Default);
        refresh(&mut accepted);
        assert_eq!(accepted.current_path(), Some(old));
        assert!(accepted.pending.is_some());
    }

    #[test]
    fn refresh_cancels_an_accepted_file_that_disappeared() {
        let files = [PathBuf::from("/a.pdf"), PathBuf::from("/b.pdf")];
        let mut picker = fixture(&files);
        picker.options.pdf = true;
        picker.key(KeyEvent::from(KeyCode::Enter)).unwrap();
        refresh_files(&mut picker, &files[1..], true);
        assert!(picker.pending.is_none());
        assert!(picker.error.is_some());
        assert_eq!(picker.current_path(), Some(files[1].clone()));
        picker.key(KeyEvent::from(KeyCode::Enter)).unwrap();
        let choice = picker.pending.take().unwrap();
        assert_eq!(picker.choose(choice).unwrap().paths, files[1..]);
    }

    #[test]
    fn refresh_cancels_incomplete_batches_but_ignores_an_unmarked_cursor() {
        let files = ["/a", "/b", "/c"].map(PathBuf::from);
        for count in 1..=2 {
            let mut picker = fixture(&files);
            for _ in 0..count {
                picker.toggle(false);
            }
            picker
                .key(KeyEvent::new(KeyCode::Char('g'), KeyModifiers::CONTROL))
                .unwrap();
            refresh_files(&mut picker, &files[1..], true);
            assert!(picker.pending.is_none());
            assert_eq!(picker.marked, files[1..count]);
        }

        let mut picker = fixture(&files);
        picker.toggle(false);
        picker.key(KeyEvent::from(KeyCode::Enter)).unwrap();
        refresh_files(&mut picker, &files[..1], true);
        let choice = picker.pending.take().unwrap();
        assert_eq!(picker.choose(choice).unwrap().paths, files[..1]);
    }

    #[test]
    fn replay_waits_for_the_accepted_path_beyond_the_first_page() {
        let files = ["/a.pdf", "/b.pdf"].map(PathBuf::from);
        let mut picker = Picker::new(&Options::parse([]).unwrap());
        picker.focus = Some(files[1].clone());
        picker.key(KeyEvent::from(KeyCode::Enter)).unwrap();
        refresh_files(&mut picker, &files[..1], false);
        assert!(!picker.selection_ready());
        refresh_files(&mut picker, &files, true);
        assert!(picker.selection_ready());
        let choice = picker.pending.take().unwrap();
        assert_eq!(picker.choose(choice).unwrap().paths, files[1..]);
    }

    #[test]
    fn empty_fresh_snapshot_removes_deleted_rows_and_marked_files() {
        let mut picker = fixture(&[PathBuf::from("/tmp/removed.pdf")]);
        picker.toggle(false);
        picker.receive(Update::Snapshot(Box::new(matcher()), true));
        let start = Instant::now();
        while !picker.replace_if_ready() {
            assert!(start.elapsed() < Duration::from_secs(3));
            thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(picker.count(), 0);
        assert!(picker.marked.is_empty());
    }

    #[test]
    fn index_protocol_preserves_raw_paths_and_rejects_partial_or_invalid_frames() {
        let (sender, receiver) = mpsc::channel();
        read_updates(b"cached\0/tmp/raw-\xff\n.pdf\0\0".as_slice(), &sender).unwrap();
        let ScanEvent::Update(Update::Snapshot(mut next, true)) = receiver.try_recv().unwrap()
        else {
            panic!("Expected snapshot");
        };
        while next.tick(10).running {
            thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(
            next.snapshot()
                .get_matched_item(0)
                .unwrap()
                .data
                .path
                .as_os_str()
                .as_encoded_bytes(),
            b"/tmp/raw-\xff\n.pdf"
        );
        assert!(read_updates(b"fresh\0/tmp/incomplete".as_slice(), &sender).is_err());
        assert!(read_updates(b"fresh\0not-an-absolute-path\0\0".as_slice(), &sender).is_err());
    }

    #[test]
    fn first_page_is_available_before_the_full_index_and_search_accept_waits() {
        use std::io::Write;
        use std::os::unix::net::UnixStream;
        let (reader, mut writer) = UnixStream::pair().unwrap();
        let (sender, receiver) = mpsc::channel();
        let worker = thread::spawn(move || read_updates(reader, &sender));
        writer.write_all(b"cached\0").unwrap();
        for number in 0..128 {
            write!(writer, "/tmp/recent-{number}.txt\0").unwrap();
        }
        let ScanEvent::Update(Update::Snapshot(preview, false)) =
            receiver.recv_timeout(Duration::from_secs(2)).unwrap()
        else {
            panic!("Expected early page");
        };
        let mut picker = Picker::new(&Options::parse([]).unwrap());
        picker.receive(Update::Snapshot(preview, false));
        let deadline = Instant::now() + Duration::from_secs(2);
        while !picker.replace_if_ready() {
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(picker.count(), 128);
        assert!(picker.selection_ready());
        picker.insert("needle");
        picker.key(KeyEvent::from(KeyCode::Enter)).unwrap();
        assert!(!picker.selection_ready());
        writer.write_all(b"/tmp/needle.pdf\0\0").unwrap();
        drop(writer);
        let ScanEvent::Update(Update::Snapshot(full, true)) =
            receiver.recv_timeout(Duration::from_secs(2)).unwrap()
        else {
            panic!("Expected complete index");
        };
        picker.receive(Update::Snapshot(full, true));
        while !picker.replace_if_ready() {
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(1));
        }
        assert!(picker.selection_ready());
        assert!(picker.pending.is_some());
        assert_eq!(
            picker.current_path(),
            Some(PathBuf::from("/tmp/needle.pdf"))
        );
        picker.receive(Update::Snapshot(Box::new(matcher()), false));
        assert!(picker.replacement.is_none());
        assert_eq!(picker.count(), 1);
        worker.join().unwrap().unwrap();
    }
}
