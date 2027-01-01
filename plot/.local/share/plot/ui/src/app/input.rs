//! What keys, the pointer, the wheel and gestures do.
use super::*;

impl App {
    // ---- Keys ----

    /// A key that is held down. Moving and writing go on, but everything else happens once.
    pub fn repeat(&mut self, key: gdk::Key, state: gdk::ModifierType) -> Taken {
        use gdk::Key;
        let moves = matches!(
            key,
            Key::Up | Key::Down | Key::Left | Key::Right | Key::KP_Add | Key::KP_Subtract
        );
        let steps = held(state).0
            && matches!(
                key.to_lower().to_unicode(),
                Some('z' | 'y' | '+' | '-' | '=')
            );
        let ends = matches!(
            key,
            Key::Return | Key::KP_Enter | Key::Escape | Key::Tab | Key::ISO_Left_Tab | Key::F1
        );
        let writes = (self.editing.is_some() || self.help.is_some()) && !ends;
        if moves || steps || writes {
            self.key(key, state)
        } else {
            Taken::Yes
        }
    }
    pub fn key(&mut self, key: gdk::Key, state: gdk::ModifierType) -> Taken {
        use gdk::Key;
        let (control, shift) = held(state);
        let letter = key.to_lower().to_unicode();
        if control && matches!(letter, Some('q' | 'w')) {
            self.finish();
            self.wishes.push(Wish::Close);
            return Taken::Yes;
        }
        if state.intersects(gdk::ModifierType::SUPER_MASK) {
            return Taken::No;
        }
        if self.ring.is_some() {
            return self.ring_key(key, control);
        }
        if let Some(help) = &mut self.help {
            if key == Key::Escape && !help.clear() || key == Key::F1 {
                self.toggle_help();
            } else if let Some(pick) = help.key(&self.context, key, control) {
                self.pick(&pick);
            }
            self.touch(&[Layer::Over]);
            return Taken::Yes;
        }
        if self.editing.is_some() {
            return self.entry_key(key, control);
        }
        if control {
            match letter {
                _ if matches!(key, Key::Up | Key::Down) => {
                    let row = self.neighbor(key == Key::Down);
                    row.into_iter().for_each(|row| self.extend(row));
                }
                Some('z') if shift => self.travel(false),
                Some('z') => self.travel(true),
                Some('y') => self.travel(false),
                Some('0') => self.run(Command::Fit),
                Some('+' | '=') => self.zoom([NOTCH; 2], self.middle(), true),
                Some('-') => self.zoom([1.0 / NOTCH; 2], self.middle(), true),
                Some('n') => self.run(Command::New),
                Some('o') => self.run(Command::Open),
                Some('s' | 'e') => {
                    self.finish();
                    let (menu, at) = (actions::export(self.state()), self.middle());
                    self.open_ring(menu, at);
                }
                Some('a') => {
                    self.selected.rows = (0..self.document.rows.len()).collect();
                    self.touch(&[Layer::Graph, Layer::List, Layer::Hints]);
                }
                Some('v') => self.wishes.push(Wish::Paste),
                Some('c') if self.selected.last().is_some() => self.run(Command::Copy),
                Some('c') => self.run(Command::CopyPicture),
                Some('d') => self.run(Command::Duplicate),
                Some('h') => self.run(Command::Hide),
                _ => return self.zoom_key(key),
            }
            return Taken::Yes;
        }
        match key {
            Key::Escape if self.play.is_some() => {
                let row = self.play.as_ref().map_or(0, |p| p.row);
                self.toggle_play(row);
            }
            Key::Escape if self.selected.last().is_some() => self.select(None),
            Key::Escape => self.wishes.push(Wish::Close),
            Key::Up | Key::Down | Key::Left | Key::Right if shift => {
                let by = match key {
                    Key::Up => [0.0, 48.0],
                    Key::Down => [0.0, -48.0],
                    Key::Left => [48.0, 0.0],
                    _ => [-48.0, 0.0],
                };
                self.push(by, true);
            }
            Key::Up | Key::Down => self.select(self.neighbor(key == Key::Down)),
            Key::Left | Key::Right => {
                let slider = self
                    .selected
                    .last()
                    .and_then(|row| Some((row, self.document.slider(row, &self.lines)?)));
                if let Some((row, slider)) = slider {
                    self.set_slider(
                        row,
                        slider.moved(if key == Key::Right { 1.0 } else { -1.0 }),
                    );
                    self.document.commit_slider(row);
                }
            }
            Key::Return | Key::KP_Enter => match self.selected.last() {
                Some(row) => self.edit(row, None),
                None => self.write("", None),
            },
            Key::Delete | Key::BackSpace => self.run(Command::Remove),
            Key::space => {
                let at = self
                    .pointer
                    .filter(|p| self.hit == Hit::Nothing && self.room().contains(p[0], p[1]));
                let place = at.and_then(|at| self.place_at(at));
                self.act_at(at.unwrap_or_else(|| self.middle()), place);
            }
            Key::Tab | Key::ISO_Left_Tab => self.run(Command::Deep),
            Key::Home => self.run(Command::Reset),
            Key::F1 | Key::question => self.toggle_help(),
            _ if state.contains(gdk::ModifierType::ALT_MASK) => return Taken::No,
            _ => {
                let writes = key.to_unicode().is_some_and(|c| !c.is_control())
                    || key.name().is_some_and(|n| n.starts_with("dead_"));
                if !writes {
                    return Taken::No;
                }
                self.write("", None);
                return Taken::Written;
            }
        }
        Taken::Yes
    }
    /// The row below or above the last selected one.
    fn neighbor(&self, below: bool) -> Option<usize> {
        let last = self.document.rows.len().checked_sub(1)?;
        Some(match self.selected.last() {
            None if below => 0,
            None => last,
            Some(row) if below => (row + 1).min(last),
            Some(row) => row.saturating_sub(1),
        })
    }
    fn zoom_key(&mut self, key: gdk::Key) -> Taken {
        let factor = match key {
            gdk::Key::KP_Add => NOTCH,
            gdk::Key::KP_Subtract => 1.0 / NOTCH,
            gdk::Key::KP_0 | gdk::Key::KP_Insert => {
                self.run(Command::Fit);
                return Taken::Yes;
            }
            _ => return Taken::No,
        };
        self.zoom([factor; 2], self.middle(), true);
        Taken::Yes
    }

    fn entry_key(&mut self, key: gdk::Key, control: bool) -> Taken {
        use gdk::Key;
        let Some(editing) = &mut self.editing else {
            return Taken::No;
        };
        let row = editing.row;
        match key {
            Key::Return | Key::KP_Enter => match self.accept(false) {
                true => {}
                false => self.finish(),
            },
            Key::Escape => self.finish(),
            Key::Tab => {
                self.accept(true);
            }
            Key::Up | Key::Down if editing.suggestions.turn(key == Key::Down) => {}
            Key::Up | Key::Down => {
                let next = if key == Key::Down {
                    Some(row + 1)
                } else {
                    row.checked_sub(1)
                };
                match next.filter(|next| *next < self.document.rows.len()) {
                    Some(next) => self.edit(next, None),
                    None => self.finish(),
                }
            }
            Key::F1 => self.toggle_help(),
            _ if control && matches!(key.to_lower().to_unicode(), Some('s' | 'n' | 'o' | 'e')) => {
                self.finish();
                return self.key(key, gdk::ModifierType::CONTROL_MASK);
            }
            _ => return Taken::No,
        }
        self.touch(&[Layer::Over]);
        Taken::Yes
    }
    /// Put the chosen suggestion into the text. `first` takes one without choosing.
    fn accept(&mut self, first: bool) -> bool {
        let Some(editing) = &self.editing else {
            return false;
        };
        let text = &self.document.rows[editing.row].text;
        let Some((text, cursor)) = editing.suggestions.accept(text, editing.cursor, first) else {
            return false;
        };
        self.wishes.push(Wish::Edit(text, cursor..cursor));
        true
    }

    fn ring_key(&mut self, key: gdk::Key, control: bool) -> Taken {
        use gdk::Key;
        let Some(ring) = &mut self.ring else {
            return Taken::No;
        };
        match key {
            Key::Escape | Key::BackSpace => {
                if !ring.back(&self.context) {
                    self.close_ring();
                }
            }
            Key::Return | Key::KP_Enter | Key::space => match ring.selected {
                Some(index) => self.choose(index),
                None => ring.select(Some(0)),
            },
            Key::Tab => ring.next(true),
            Key::ISO_Left_Tab => ring.next(false),
            Key::Up | Key::KP_Up => ring.turn(0.0, -1.0),
            Key::Down | Key::KP_Down => ring.turn(0.0, 1.0),
            Key::Left | Key::KP_Left => ring.turn(-1.0, 0.0),
            Key::Right | Key::KP_Right => ring.turn(1.0, 0.0),
            _ => match key.to_lower().to_unicode() {
                Some('k') => ring.turn(0.0, -1.0),
                Some('j') => ring.turn(0.0, 1.0),
                Some('h') => ring.turn(-1.0, 0.0),
                Some('l') => ring.turn(1.0, 0.0),
                Some(digit @ '1'..='8') if !control => self.choose(digit as usize - '1' as usize),
                _ => {}
            },
        }
        self.touch(&[Layer::Over, Layer::Hints]);
        Taken::Yes
    }

    // ---- View ----

    fn zoom(&mut self, factor: Spot, at: Spot, smooth: bool) {
        match self.stage() {
            Stage::Plane(view) => {
                let target = match &self.glide {
                    Some(Glide {
                        to: Stage::Plane(to),
                        ..
                    }) if smooth => *to,
                    _ => view,
                };
                let to = target.zoomed(factor, at);
                if smooth {
                    self.glide_to(Stage::Plane(to), 0.16);
                } else {
                    self.glide = None;
                    self.view = to;
                }
            }
            Stage::Space(space) => {
                let target = match &self.glide {
                    Some(Glide {
                        to: Stage::Space(to),
                        ..
                    }) if smooth => *to,
                    _ => space,
                };
                let to = target.zoomed(
                    factor[0]
                        .max(factor[1])
                        .min(factor[0].min(factor[1]).max(1.0)),
                );
                self.glide = None;
                if smooth {
                    self.glide_to(Stage::Space(to), 0.16)
                } else {
                    self.space = to
                }
            }
        }
        self.shifted();
    }
    /// Move or turn what is visible, in pixels.
    fn push(&mut self, by: Spot, turn: bool) {
        self.glide = None;
        if !self.deep {
            self.view = self.view.moved(by);
        } else if turn {
            self.space = self.space.turned(-0.009 * by[0], 0.009 * by[1]);
        } else {
            let scale = 2.0 / self.size[1].min(self.size[0]);
            let (sin, cos) = self.space.turn.sin_cos();
            let (right, up) = (-by[0] * scale, by[1] * scale);
            let (lift, level) = self.space.tilt.sin_cos();
            // Dragging moves along the screen, seen from the camera.
            let along = [
                cos * right - sin * lift * up,
                sin * right + cos * lift * up,
                level * up,
            ];
            for (k, along) in along.into_iter().enumerate() {
                self.space.center[k] += along * self.space.half[k] * 1.4;
            }
        }
        self.shifted();
    }

    // ---- Pointer ----

    /// Find out what is under the pointer.
    pub(super) fn look(&mut self) {
        self.arrange();
        let strong = self.strong();
        let free = self.ring.is_none() && self.help.is_none() && self.hold.is_none();
        let at = self.pointer.filter(|p| free && !self.is_covered(*p));
        let hit = at.map_or(Hit::Nothing, |p| self.list.hit(p[0], p[1]));
        let button = at
            .filter(|_| hit == Hit::Nothing)
            .and_then(|p| hints::button_at(self.size, p));
        if hit != self.hit {
            self.hit = hit;
            self.touch(&[Layer::List]);
        }
        if button != self.button {
            self.button = button;
            self.touch(&[Layer::Buttons]);
        }
        let over = at.filter(|_| hit == Hit::Nothing && button.is_none());
        let found = over
            .zip(self.drawing.as_ref())
            .and_then(|(p, drawing)| match self.stage() {
                Stage::Plane(view) => hover::on_plane(drawing, &self.document.rows, &view, p),
                // The picture is only right for the camera that it was made with.
                stage if drawing.stage == stage => {
                    hover::in_space(drawing, &self.document.rows, self.density, p)
                }
                _ => None,
            });
        if found != self.found {
            self.found = found;
            self.touch(&[Layer::Found]);
        }
        if self.strong() != strong {
            self.touch(&[Layer::Graph]);
        }
    }

    /// The draggable place under the pointer.
    fn handle_at(&self, at: Spot) -> Option<Handle> {
        if self.deep {
            return None;
        }
        let distance = |h: &Handle| {
            let p = self.view.to_screen(h.at);
            (p[0] - at[0]).hypot(p[1] - at[1])
        };
        let handles = self.document.handles(&self.lines);
        let near = handles.into_iter().filter(|h| distance(h) < 14.0);
        near.min_by(|a, b| distance(a).total_cmp(&distance(b)))
    }

    /// Whether help for the line that is being typed lies over everything else there.
    fn is_covered(&self, at: Spot) -> bool {
        let editing = self.editing.as_ref().zip(
            self.editing
                .as_ref()
                .and_then(|e| self.list.cards.get(e.row)),
        );
        editing.is_some_and(|(editing, card)| editing.suggestions.covers(card.bounds, at))
    }
    /// Choose the suggestion under the pointer. Returns whether there is one.
    fn suggested(&mut self, at: Spot) -> bool {
        let Some(editing) = &mut self.editing else {
            return false;
        };
        let index = self
            .list
            .cards
            .get(editing.row)
            .and_then(|card| editing.suggestions.at(card.bounds, at));
        if let Some(index) = index {
            editing.suggestions.choose(index);
            self.touch(&[Layer::Over]);
        }
        index.is_some()
    }

    pub fn press(&mut self, button: u32, at: Spot, count: i32, state: gdk::ModifierType) {
        let (control, shift) = held(state);
        let more = control || shift;
        // Lines may have come and gone since the last frame.
        self.arrange();
        self.pointer = Some(at);
        if let Some(ring) = &self.ring {
            match (button, ring.part(at)) {
                (1, Part::Sector(index)) => self.choose(index),
                (1 | 3, Part::Center) | (3, Part::Sector(_)) => {
                    self.ring_key(gdk::Key::Escape, false);
                }
                _ => self.close_ring(),
            }
            return;
        }
        if let Some(help) = &mut self.help {
            match help.press(&self.context, at) {
                Some(Some(pick)) => self.pick(&pick),
                Some(None) => self.touch(&[Layer::Over]),
                None => self.toggle_help(),
            }
            return;
        }
        if self.is_covered(at) {
            if self.suggested(at) {
                self.accept(true);
            }
            return;
        }
        self.look();
        let hit = self.hit;
        if let Some(pressed) = self.button.filter(|_| button == 1) {
            self.finish();
            match pressed {
                Button::Deep => self.run(Command::Deep),
                Button::Fit => self.run(Command::Fit),
                Button::Export => {
                    let menu = actions::export(self.state());
                    self.open_ring(menu, at);
                }
                Button::Help => self.toggle_help(),
            }
            return;
        }
        if let Some(row) = hit.row() {
            self.press_row(button, at, hit, row, more);
            return;
        }
        if hit == Hit::Add {
            return self.write("", None);
        }
        if let Hit::Example(index) = hit {
            return self.example(crate::list::EXAMPLES[index]);
        }
        let curve = self
            .found
            .as_ref()
            .filter(|f| f.at.is_some())
            .map(|f| f.row);
        let row = curve.map(|row| self.finish_before(row));
        self.finish();
        if button == 3 {
            // Several lines stay selected, unless this is about another one.
            let about_several = row.is_none_or(|row| self.selected.rows.contains(&row));
            if !(self.selected.is_several() && about_several) {
                self.selected.set(row);
            }
            self.touch(&[Layer::Graph, Layer::List]);
            self.act_at(at, self.place_at(at));
            self.hold = Some(Hold::Flick { at });
            return;
        }
        if button == 1 && count == 2 && !more {
            return match row {
                Some(row) => self.edit(row, None),
                None => self.point_at(at),
            };
        }
        let handle = self.handle_at(at).filter(|_| button == 1);
        self.hold = Some(Hold::Click {
            button,
            at,
            handle,
            row,
            more,
        });
    }
    fn press_row(&mut self, button: u32, at: Spot, hit: Hit, row: usize, more: bool) {
        if button == 3 {
            let row = self.finish_before(row);
            if !(self.selected.is_several() && self.selected.rows.contains(&row)) {
                self.select(Some(row).filter(|row| *row < self.document.rows.len()));
            }
            self.act_at(at, None);
            self.hold = Some(Hold::Flick { at });
            return;
        }
        if button != 1 {
            return;
        }
        if more {
            let typed = self.editing.as_ref().is_some_and(|e| e.row == row);
            let row = self.finish_before(row);
            // Finishing a line selects it already.
            if !typed {
                self.toggle(row);
            }
            return;
        }
        match hit {
            Hit::Remove(row) => self.remove(row),
            Hit::Track(row) => {
                let row = self.finish_before(row);
                self.select(Some(row));
                self.hold = Some(Hold::Slide(row));
                self.slide(row, at);
            }
            Hit::Marker(row) if self.is_slider(row) => {
                let row = self.finish_before(row);
                self.select(Some(row));
                self.toggle_play(row);
            }
            Hit::Marker(row) if !self.lines[row].objects.is_empty() => {
                let row = self.finish_before(row);
                self.hide(&[row]);
            }
            _ if self.editing.as_ref().is_some_and(|e| e.row == row) => {}
            _ => self.edit(row, None),
        }
    }
    fn slide(&mut self, row: usize, at: Spot) {
        let track = self
            .list
            .cards
            .get(row)
            .and_then(|c| c.slider.as_ref())
            .map(|(_, track)| *track);
        if let (Some(track), Some(slider)) = (track, self.document.slider(row, &self.lines)) {
            self.set_slider(row, slider.at((at[0] - track.x) / track.width));
        }
    }
    /// Write down a new point.
    fn point_at(&mut self, at: Spot) {
        if let Some(place) = self.place_at(at) {
            self.put(actions::point(&self.document.rows, place));
        }
    }
    /// The place on the plane that the pointer means. In space, it could be at any depth.
    fn place_at(&self, at: Spot) -> Option<Spot> {
        if self.deep {
            return None;
        }
        let found = self.found.as_ref();
        found.and_then(|found| found.exact).or_else(|| {
            let marked = found.and_then(|found| found.at);
            let place = self.on_grid(self.view.to_plane(marked.unwrap_or(at)));
            // Adding zero leaves no negative one.
            Some([0, 1].map(|k| format::rounded(place[k], 1.0 / self.view.unit[k]) + 0.0))
        })
    }
    /// Grid lines attract, because most points belong on them.
    fn on_grid(&self, place: Spot) -> Spot {
        [0, 1].map(|axis| {
            let (step, parts) = self.view.step(axis, SPACING);
            let line = (place[axis] / step * f64::from(parts)).round() * step / f64::from(parts);
            let close = (line - place[axis]).abs() * self.view.unit[axis] < 7.0;
            // There are other lines while counting in π.
            if close && !(self.pi && axis == 0) {
                line
            } else {
                place[axis]
            }
        })
    }
    pub fn motion(&mut self, at: Option<Spot>) {
        // A resting pointer must not undo what the keys have chosen.
        let resting = at == self.pointer;
        self.pointer = at;
        let Some(at) = at.filter(|_| !resting) else {
            return self.look();
        };
        if let Some(ring) = &mut self.ring {
            let part = ring.part(at);
            let selected = if let Part::Sector(index) = part {
                Some(index)
            } else {
                None
            };
            if selected != ring.selected && (selected.is_some() || part == Part::Center) {
                ring.select(selected);
                self.touch(&[Layer::Over]);
            }
            return;
        }
        if let Some(help) = &mut self.help {
            if help.motion(at) {
                self.touch(&[Layer::Over]);
            }
            return;
        }
        self.follow(at);
    }
    fn follow(&mut self, at: Spot) {
        match &mut self.hold {
            None => {
                self.suggested(at);
                self.look();
            }
            Some(Hold::Click {
                button,
                at: start,
                handle,
                ..
            }) => {
                if (at[0] - start[0]).hypot(at[1] - start[1]) < SLACK {
                    return;
                }
                let start = *start;
                self.hold = Some(match handle.take() {
                    Some(handle) => {
                        let p = self.view.to_screen(handle.at);
                        self.selected.set(Some(handle.row));
                        self.touch(&[Layer::Graph, Layer::List]);
                        Hold::Drag {
                            handle,
                            off: [p[0] - start[0], p[1] - start[1]],
                        }
                    }
                    None if self.deep && *button == 1 => Hold::Turn { last: start },
                    None => Hold::Move { last: start },
                });
                self.found = None;
                self.follow(at);
            }
            Some(Hold::Move { last }) => {
                let by = [at[0] - last[0], at[1] - last[1]];
                *last = at;
                self.push(by, false);
            }
            Some(Hold::Turn { last }) => {
                let by = [at[0] - last[0], at[1] - last[1]];
                *last = at;
                self.push(by, true);
            }
            Some(Hold::Slide(row)) => {
                let row = *row;
                self.slide(row, at);
            }
            Some(Hold::Drag { handle, off }) => {
                let to = [at[0] + off[0], at[1] + off[1]];
                // Editing the text has moved the places of its numbers.
                let now = self
                    .document
                    .handles(&self.lines)
                    .into_iter()
                    .find(|h| h.is(handle));
                let to = self.on_grid(self.view.to_plane(to));
                if let Some(now) = now {
                    self.document
                        .drag(&now, to, self.view.unit.map(|u| 1.0 / u), &self.lines);
                    self.moved = Some(self.now);
                    self.refresh();
                }
            }
            Some(Hold::Flick { .. }) => {}
        }
    }

    pub fn release(&mut self, at: Spot) {
        match self.hold.take() {
            Some(Hold::Click {
                button: 1,
                row,
                more,
                ..
            }) => match row.filter(|row| *row < self.document.rows.len()) {
                Some(row) if more => self.toggle(row),
                // Next to a curve is close enough to keep what is selected.
                None if more => {}
                row => self.select(row),
            },
            Some(Hold::Slide(_) | Hold::Drag { .. }) => {
                self.document.commit();
                self.changed = Some(self.now);
            }
            Some(Hold::Flick { at: start })
                if (at[0] - start[0]).hypot(at[1] - start[1]) > 24.0 =>
            {
                match self.ring.as_ref().map(|r| r.part(at)) {
                    Some(Part::Sector(index)) => self.choose(index),
                    Some(Part::Outside) => self.close_ring(),
                    _ => {}
                }
            }
            _ => {}
        }
        self.look();
    }

    /// Wheels zoom. Touchpads move, and zoom while Control is held.
    pub fn scroll(&mut self, by: Spot, touchpad: bool, state: gdk::ModifierType) {
        self.arrange();
        let (control, shift) = held(state);
        if let Some(ring) = &mut self.ring {
            if !touchpad && by[1] != 0.0 {
                ring.next(by[1] > 0.0);
                self.touch(&[Layer::Over]);
            }
            return;
        }
        let distance = if touchpad { by[1] } else { 60.0 * by[1] };
        if let Some(help) = &mut self.help {
            help.scroll(distance);
            self.touch(&[Layer::Over]);
            return;
        }
        let at = self.pointer.unwrap_or_else(|| self.middle());
        if self.list.excess > 0.0 && at[0] < self.list.bounds.right() {
            self.scroll.target = (self.scroll.target + distance).clamp(0.0, self.list.excess);
            if touchpad {
                self.scroll.value = self.scroll.target;
            }
            self.touch(&[Layer::List]);
            return;
        }
        if touchpad && !control {
            return self.push([-by[0], -by[1]], true);
        }
        let factor = if touchpad {
            (-0.01 * by[1]).exp()
        } else {
            NOTCH.powf(-by[1] - by[0])
        };
        let factor = match (touchpad, shift, control) {
            (false, true, _) => [factor, 1.0],
            (false, _, true) => [1.0, factor],
            _ => [factor; 2],
        };
        self.zoom(factor, at, !touchpad);
        self.look();
    }
    pub fn pinch(&mut self, factor: f64) {
        if self.ring.is_none() && self.help.is_none() {
            self.zoom(
                [factor; 2],
                self.pointer.unwrap_or_else(|| self.middle()),
                false,
            );
        }
    }

    /// The pointer's shape says what pressing would do.
    pub fn cursor(&self) -> &'static str {
        match (&self.hold, self.hit) {
            (Some(Hold::Move { .. } | Hold::Turn { .. } | Hold::Drag { .. }), _) => "grabbing",
            (Some(Hold::Slide(_)), _) | (None, Hit::Track(_)) => "ew-resize",
            _ if self.ring.is_some() || self.help.is_some() => "default",
            (None, Hit::Card(row)) if self.editing.as_ref().is_none_or(|e| e.row != row) => "text",
            (None, hit) if hit != Hit::Nothing => "pointer",
            _ if self.button.is_some() => "pointer",
            _ if self.pointer.is_some_and(|p| self.handle_at(p).is_some()) => "grab",
            _ if self.found.as_ref().is_some_and(|f| f.at.is_some()) => "pointer",
            _ => "default",
        }
    }
}
