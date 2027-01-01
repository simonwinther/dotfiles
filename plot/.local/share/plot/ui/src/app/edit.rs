//! Changing the sheet: typing, the ring's actions, and undoing.
use super::*;

impl App {
    // ---- Lines ----

    /// Show a message for a while.
    pub fn say(&mut self, text: &str, problem: bool) {
        let until = self.now + if problem { 5.0 } else { 1.6 };
        self.message = Some(Message {
            text: text.into(),
            problem,
            until,
        });
        self.touch(&[Layer::Hints]);
    }

    pub(super) fn select(&mut self, row: Option<usize>) {
        if self.selected.is_several() || self.selected.last() != row {
            self.selected.set(row);
            self.touch(&[Layer::Graph, Layer::List, Layer::Hints]);
        }
        if let Some(row) = row {
            self.reveal(row);
        }
    }
    /// Select a row together with the others, or take it out again.
    pub(super) fn toggle(&mut self, row: usize) {
        self.selected.toggle(row);
        self.touch(&[Layer::Graph, Layer::List, Layer::Hints]);
        self.reveal(row);
    }
    /// Select the next row as well. The way back takes rows out again.
    pub(super) fn extend(&mut self, row: usize) {
        let rows = &self.selected.rows;
        let is_back = rows.len() > 1 && rows[rows.len() - 2] == row;
        if let (true, Some(last)) = (is_back, self.selected.last()) {
            self.toggle(last);
        } else if !rows.contains(&row) {
            self.toggle(row);
        }
    }
    fn reveal(&mut self, row: usize) {
        self.dirty[Layer::List as usize] = true;
        self.arrange();
        self.scroll.target = self.list.reveal(row, self.scroll.value, self.size[1]);
    }

    /// Type in a line.
    pub fn edit(&mut self, row: usize, select: Option<Range<usize>>) {
        let row = self.finish_before(row);
        let Some(text) = self.document.rows.get(row).map(|r| r.text.clone()) else {
            return;
        };
        self.play = None;
        let select = select.unwrap_or(text.len()..text.len());
        self.editing = Some(Editing {
            row,
            cursor: select.end,
            suggestions: Suggestions::default(),
        });
        self.selected.set(Some(row));
        self.wishes.push(Wish::Edit(text, select));
        self.touch(&[Layer::Graph, Layer::List, Layer::Hints, Layer::Over]);
        self.reveal(row);
    }
    /// Start a line at the end of the list.
    pub fn write(&mut self, text: &str, select: Option<Range<usize>>) {
        self.finish();
        self.document.rows.push(Row::new(text));
        self.refresh();
        self.edit(self.document.rows.len() - 1, select);
    }

    /// Add a finished line. The view stays, because its place can be seen already.
    pub(super) fn put(&mut self, text: String) {
        self.document.rows.push(Row::new(text));
        self.document.commit();
        self.refresh();
        self.select(Some(self.document.rows.len() - 1));
    }

    /// The text in the entry has changed, or the cursor in it.
    pub fn typed(&mut self, text: &str, cursor: usize) {
        let Some(editing) = &mut self.editing else {
            return;
        };
        let row = editing.row;
        editing.cursor = cursor.min(text.len());
        editing
            .suggestions
            .update(&self.context, text, editing.cursor);
        self.touch(&[Layer::Over, Layer::Hints]);
        if self.document.rows[row].text != text {
            self.document.rows[row].text = text.into();
            self.refresh();
            if text.contains('\n') {
                self.finish();
            }
        }
    }

    /// Stop typing and tidy up the line.
    pub fn finish(&mut self) {
        let Some(Editing { row, .. }) = self.editing.take() else {
            return;
        };
        self.wishes.push(Wish::Leave);
        let text = self.document.rows[row].text.clone();
        let mut pieces = syntax::split(&text);
        if pieces.is_empty() {
            self.document.rows.remove(row);
            self.selected.set(None);
        } else {
            let more = pieces.split_off(1);
            let own = pieces.remove(0);
            // Splitting also trims, which is no change.
            if !more.is_empty() || own != text.trim() {
                self.document.rows[row].text = own;
            }
            for (i, text) in more.into_iter().enumerate() {
                self.document.rows.insert(row + 1 + i, Row::new(text));
            }
            self.document.take_range(row);
            self.selected.set(Some(row));
            self.owed = Some(self.document.rows[row].text.clone());
            self.fit.get_or_insert(Fit::Line(row));
        }
        self.document.commit();
        self.refresh();
    }
    /// Stop typing, which can add rows or remove one. Returns where another row is afterwards.
    pub(super) fn finish_before(&mut self, row: usize) -> usize {
        let (before, edited) = (
            self.document.rows.len(),
            self.editing.as_ref().map(|e| e.row),
        );
        self.finish();
        self.arrange();
        if edited.is_some_and(|edited| edited < row) {
            row + self.document.rows.len() - before
        } else {
            row
        }
    }

    pub(super) fn remove(&mut self, row: usize) {
        let row = if self.editing.as_ref().is_some_and(|e| e.row == row) {
            self.editing = None;
            self.wishes.push(Wish::Leave);
            row
        } else {
            self.finish_before(row)
        };
        if row < self.document.rows.len() {
            self.remove_all(&[row]);
        }
    }
    /// Remove rows in one step. Unless others stay selected, the row that follows them is next.
    fn remove_all(&mut self, gone: &[usize]) {
        self.play = None;
        let mut index = 0..;
        self.document
            .rows
            .retain(|_| !index.next().is_some_and(|row| gone.contains(&row)));
        self.document.commit();
        let place = |row: usize| row - gone.iter().filter(|gone| **gone < row).count();
        let last = self.document.rows.len().checked_sub(1);
        let next = self.selected.last().zip(last);
        let next = next.map(|(row, last)| place(row).min(last));
        let rows = &mut self.selected.rows;
        rows.retain(|row| !gone.contains(row));
        rows.iter_mut().for_each(|row| *row = place(*row));
        if rows.is_empty() {
            self.selected.set(next);
        }
        self.refresh();
    }

    /// Add the formulas of some text as new lines.
    pub fn paste(&mut self, text: &str) {
        let formulas = syntax::split(text);
        let Some(count) = formulas.len().checked_sub(1).filter(|c| *c < 200) else {
            return self.say("There is no formula to paste", true);
        };
        self.finish();
        self.document
            .rows
            .extend(formulas.into_iter().map(Row::new));
        let first = self.document.rows.len() - 1 - count;
        for row in first..self.document.rows.len() {
            self.document.take_range(row);
        }
        self.document.commit();
        self.fit = Some(Fit::Line(first));
        self.refresh();
        self.select(Some(self.document.rows.len() - 1));
    }

    /// Use what was chosen in the help.
    pub(super) fn pick(&mut self, pick: &Pick) {
        self.toggle_help();
        match pick {
            Pick::Add(formulas) => self.example(formulas),
            Pick::Write(name) => self.write(&format!("{name}("), None),
        }
    }
    /// Add an example, together with the sliders and lines it needs.
    pub(super) fn example(&mut self, text: &str) {
        self.finish();
        let first = self.document.rows.len();
        let formulas = actions::distinct(&self.document.rows, syntax::split(text));
        self.document
            .rows
            .extend(formulas.into_iter().map(Row::new));
        self.owed = self.document.rows.get(first).map(|r| r.text.clone());
        self.document.commit();
        self.fit = Some(Fit::Line(first));
        self.refresh();
        self.select(Some(first));
    }

    pub(super) fn set_slider(&mut self, row: usize, value: f64) {
        self.play = None;
        self.document.set_number(row, value);
        self.moved = Some(self.now);
        self.refresh();
    }

    // ---- Actions ----

    pub(super) fn state(&self) -> State {
        State {
            range: self.view.range(0),
            deep: self.deep,
            place: None,
            pi: self.pi,
            paper: self.paper,
            playing: self
                .play
                .as_ref()
                .is_some_and(|p| Some(p.row) == self.selected.last()),
        }
    }
    pub(super) fn open_ring(&mut self, menu: Menu, at: Spot) {
        self.help = None;
        self.ring = Some(Ring::new(&self.context, menu, at, self.clearing()));
        self.found = None;
        self.touch(&[Layer::Over, Layer::Hints, Layer::Found]);
    }
    /// The part of the window for the ring, which leaves the key hints in sight.
    pub(super) fn clearing(&self) -> Rect {
        Rect::new(0.0, 0.0, self.size[0], hints::hints_bounds(self.room()).y)
    }
    /// Open the ring for the selected lines, or for the sheet. What it adds goes to a place on
    /// the plane, if there is one.
    pub(super) fn act_at(&mut self, at: Spot, place: Option<Spot>) {
        self.finish();
        let (rows, lines) = (&self.document.rows, &self.lines);
        let state = State {
            place,
            ..self.state()
        };
        let menu = if self.selected.is_several() {
            actions::together(rows, lines, &self.selected.rows, state)
        } else {
            actions::menu(rows, lines, self.selected.last(), state)
        };
        self.open_ring(menu, at);
    }
    pub(super) fn close_ring(&mut self) {
        self.ring = None;
        self.touch(&[Layer::Over, Layer::Hints]);
        self.look();
    }
    /// Show the sheets that were open before.
    pub fn offer(&mut self, recent: Vec<(PathBuf, Saved)>) {
        let menu = actions::open(recent.into_iter().map(|(path, saved)| (path, saved.rows)));
        let at = self.middle();
        self.open_ring(menu, at);
    }
    pub(super) fn middle(&self) -> Spot {
        let room = self.room();
        [room.x + room.width / 2.0, room.middle()]
    }

    pub(super) fn choose(&mut self, index: usize) {
        let Some(entry) = self.ring.as_ref().and_then(|r| r.entries().get(index)) else {
            return;
        };
        match entry.act.clone() {
            Act::Open(menu) => {
                if let Some(ring) = &mut self.ring {
                    ring.open(&self.context, menu);
                }
                self.touch(&[Layer::Over, Layer::Hints]);
            }
            Act::Add { renamed, lines } => {
                self.close_ring();
                let chosen = &self.selected.rows;
                // The equations of one system stay together.
                let systems = chosen.iter().flat_map(|row| &self.lines[*row].system);
                let Some(row) = systems.chain(chosen).copied().max() else {
                    return;
                };
                for (row, text) in renamed {
                    self.document.rows[row].text = text;
                }
                // A new slider or point is what comes next, if there is one.
                let named = lines.iter().position(|text| syntax::head(text).is_some());
                for (i, text) in lines.into_iter().enumerate() {
                    self.document.rows.insert(row + 1 + i, Row::new(text));
                }
                self.document.commit();
                self.fit = Some(Fit::Line(row + 1));
                self.refresh();
                self.select(Some(row + 1 + named.unwrap_or(0)));
            }
            Act::Write { text, select } => {
                self.close_ring();
                self.write(&text, Some(select));
            }
            Act::Place(text) => {
                self.close_ring();
                self.put(text);
            }
            Act::Do(command) => {
                // Settings stay open to show their new state.
                let menu: Option<fn(State) -> Menu> = match command {
                    Command::Pi => Some(actions::view),
                    Command::Paper => Some(actions::export),
                    _ => None,
                };
                if menu.is_none() {
                    self.close_ring();
                }
                self.run(command);
                let state = self.state();
                if let (Some(menu), Some(ring)) = (menu, &mut self.ring) {
                    ring.refresh(&self.context, menu(state));
                    self.touch(&[Layer::Over]);
                }
            }
        }
    }

    pub fn run(&mut self, command: Command) {
        let count = self.document.rows.len();
        let row = self.selected.last().filter(|row| *row < count);
        let mut chosen = self.selected.rows.clone();
        chosen.retain(|row| *row < count);
        match (command, row) {
            (Command::Play, Some(row)) => self.toggle_play(row),
            (Command::Range, Some(row)) => {
                let (name, slider) = (
                    self.lines[row].name(),
                    self.document.slider(row, &self.lines),
                );
                if let (Some(name), Some(slider)) = (name, slider) {
                    let ends = format!(
                        "{}..{}",
                        plot_core::format::plain(slider.low, 10),
                        plot_core::format::plain(slider.high, 10)
                    );
                    let text = format!("{name} = {ends}");
                    let select = text.len() - ends.len()..text.len();
                    self.edit(row, None);
                    self.wishes.push(Wish::Edit(text, select));
                }
            }
            (Command::Color(color), Some(_)) => {
                for row in chosen {
                    self.document.rows[row].color = Some(color);
                }
                self.document.commit();
                self.refresh();
            }
            (Command::Hide, Some(_)) => self.hide(&chosen),
            (Command::Copy, Some(_)) => {
                let texts = chosen.iter().map(|row| &self.document.rows[*row].text[..]);
                self.copy(texts.collect::<Vec<_>>().join("\n"));
            }
            (Command::CopyResult, Some(row)) => {
                let line = &self.lines[row];
                let text = line.number.map(|n| plot_core::format::plain(n, 12));
                let text = text.or_else(|| line.shown.as_ref().map(write::plain));
                if let Some(text) = text {
                    self.copy(text);
                }
            }
            (Command::CopyLatex, Some(row)) => {
                let line = &self.lines[row];
                if let Some(statement) = &line.statement {
                    self.copy(write::latex_line(statement, line.shown.as_ref()));
                }
            }
            (Command::Duplicate, Some(row)) => {
                let first = chosen.iter().max().unwrap_or(&row) + 1;
                for (i, row) in chosen.iter().enumerate() {
                    let text = actions::renamed(&self.document.rows, *row, &self.lines[*row]);
                    let copy = Row {
                        text,
                        color: None,
                        ..self.document.rows[*row].clone()
                    };
                    self.document.rows.insert(first + i, copy);
                }
                self.document.commit();
                self.refresh();
                if self.selected.is_several() {
                    self.selected.rows = (first..first + chosen.len()).collect();
                    self.reveal(first);
                } else {
                    self.edit(first, None);
                }
            }
            (Command::Remove, Some(_)) => self.remove_all(&chosen),
            (Command::Fit, _) => {
                self.fit = Some(Fit::Everything);
                self.stale = true;
            }
            (Command::Reset, _) => {
                let room = self.room();
                let plane = || {
                    spread(
                        &View::standard([room.width, room.height]),
                        self.middle(),
                        self.size,
                    )
                };
                let to = if self.deep {
                    Stage::Space(Space::default())
                } else {
                    Stage::Plane(plane())
                };
                self.glide_to(to, 0.3);
            }
            (Command::Deep, _) => {
                self.chosen = true;
                self.switch(!self.deep);
            }
            (Command::Pi, _) => {
                self.pi = !self.pi;
                self.changed = Some(self.now);
                self.touch(&[Layer::Graph]);
            }
            (Command::Paper, _) => self.paper = !self.paper,
            (Command::CopyPicture, _) => self.wishes.push(Wish::CopyPicture),
            (Command::Save(kind), _) => self.wishes.push(Wish::Save(kind)),
            (Command::New, _) => self.wishes.push(Wish::New),
            (Command::Open, _) => self.wishes.push(Wish::Recent),
            (Command::Browse, _) => self.wishes.push(Wish::Browse),
            (Command::Sheet(path), _) => self.wishes.push(Wish::Open(path)),
            (Command::Help, _) => self.toggle_help(),
            _ => {}
        }
    }
    fn copy(&mut self, text: String) {
        self.wishes.push(Wish::Copy(text));
        self.say("Copied", false);
    }
    /// Hide rows, or show them if they are all hidden.
    pub(super) fn hide(&mut self, rows: &[usize]) {
        let hidden = rows.iter().all(|row| self.document.rows[*row].hidden);
        for row in rows {
            self.document.rows[*row].hidden = !hidden;
        }
        self.document.commit();
        self.refresh();
    }
    pub(super) fn toggle_help(&mut self) {
        self.finish();
        self.ring = None;
        self.help = if self.help.is_some() {
            None
        } else {
            Some(Help::new(&self.context, self.size))
        };
        self.found = None;
        self.touch(&[Layer::Over, Layer::Hints, Layer::Found]);
    }
    pub(super) fn travel(&mut self, back: bool) {
        let moved = if back {
            self.document.undo()
        } else {
            self.document.redo()
        };
        if !moved {
            return self.say(
                if back {
                    "Nothing to undo"
                } else {
                    "Nothing to redo"
                },
                false,
            );
        }
        self.play = None;
        let count = self.document.rows.len();
        self.selected.rows.retain(|row| *row < count);
        self.refresh();
    }
}
