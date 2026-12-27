//! Paints the window, layer by layer.
use super::*;
use plot_core::sheet::Object;

impl App {
    /// The lines that stand out: the one under the pointer, or else the selected one. Several
    /// selected lines always do.
    pub(super) fn strong(&self) -> Vec<usize> {
        let found = self.found.as_ref().filter(|f| f.at.is_some());
        // Flow lines are everywhere, so a place among them is no reason to stand out.
        let flows = |row: &usize| {
            let objects = self.lines.get(*row).map(|line| &line.objects[..]);
            matches!(objects, Some([Object::Flow(_)]))
        };
        let found = found.map(|f| f.row).filter(|row| !flows(row));
        let pointed = found.or(self.hit.row());
        let selected = &self.selected.rows;
        match pointed {
            Some(row) if !self.selected.is_several() => vec![row],
            Some(row) if !selected.contains(&row) => [&selected[..], &[row]].concat(),
            _ => selected.clone(),
        }
    }

    /// The lines that stand out in space, where that takes another drawing. Surfaces stay as
    /// they are.
    pub(super) fn raising(&self) -> Vec<usize> {
        let is_thin = |row: &usize| {
            let objects = self.lines.get(*row).map_or(&[][..], |line| &line.objects);
            objects.iter().any(|object| !object.is_surface())
        };
        let strong = if self.deep { self.strong() } else { vec![] };
        strong.into_iter().filter(is_thin).collect()
    }

    /// Whether a layer has to be painted again, which is told only once.
    pub fn take_dirty(&mut self, layer: Layer) -> bool {
        std::mem::take(&mut self.dirty[layer as usize])
    }
    pub fn is_dirty(&self) -> bool {
        self.dirty.contains(&true)
    }

    /// The part of the window that a layer covers.
    pub fn bounds(&self, layer: Layer) -> Option<Rect> {
        let whole = Rect::new(0.0, 0.0, self.size[0], self.size[1]);
        match layer {
            Layer::Graph => Some(whole),
            Layer::Found => {
                let tag = self.tag()?;
                Some(
                    tag.bounds
                        .grown(2.0)
                        .around(tag.dot.map(|d| Rect::centered(d[0], d[1], 24.0, 24.0))),
                )
            }
            Layer::List => Some(self.list.bounds),
            Layer::Buttons => Some(hints::buttons_bounds(self.size)),
            Layer::Hints => (self.help.is_none()).then(|| hints::hints_bounds(self.room())),
            Layer::Over => {
                let popup = self.editing.as_ref().and_then(|e| {
                    let card = self.list.cards.get(e.row)?;
                    Some(e.suggestions.bounds(card.bounds)?.grown(36.0))
                });
                let ring = self.ring.as_ref().map(Ring::bounds);
                ring.or(self.help.as_ref().map(Help::bounds)).or(popup)
            }
        }
    }

    pub fn paint(&self, layer: Layer, brush: Brush) {
        if layer != Layer::Graph {
            if let Some(area) = self.bounds(layer) {
                brush.within(area, |cr| self.paint_panel(layer, cr));
            }
        } else if let Some(drawing) = &self.drawing {
            let graph = Graph {
                brush,
                context: &self.context,
                palette: &self.palette,
                density: self.density,
                room: self.room(),
                pi: self.pi,
                strong: &self.strong(),
            };
            graph.draw(drawing, &self.stage());
        }
    }
    fn paint_panel(&self, layer: Layer, cr: &cairo::Context) {
        let (context, palette) = (&self.context, &self.palette);
        match layer {
            Layer::Graph => {}
            Layer::Found => self.paint_tag(cr),
            Layer::List => {
                let look = Look {
                    selected: &self.selected.rows,
                    editing: self.editing.as_ref().map(|e| e.row),
                    hover: self.hovered(),
                    playing: self.play.as_ref().map(|p| p.row),
                    height: self.size[1],
                };
                self.list.draw(
                    cr,
                    context,
                    palette,
                    &self.document.rows,
                    &self.lines,
                    &look,
                );
            }
            Layer::Buttons => {
                hints::draw_buttons(cr, context, palette, self.size, self.button, self.deep)
            }
            Layer::Hints => {
                let room = self.room();
                let middle = hints::hints_middle(room);
                match &self.message {
                    Some(message) => hints::draw_message(
                        cr,
                        context,
                        palette,
                        middle,
                        room.width - 24.0,
                        message,
                    ),
                    None => hints::draw_hints(
                        cr,
                        context,
                        palette,
                        middle,
                        room.width - 24.0,
                        &self.hints(),
                    ),
                }
            }
            Layer::Over => {
                if let Some(ring) = &self.ring {
                    ring.draw(cr, context, palette);
                } else if let Some(help) = &self.help {
                    help.draw(cr, context, palette);
                } else if let Some(editing) = &self.editing
                    && let Some(card) = self.list.cards.get(editing.row)
                {
                    editing.suggestions.draw(cr, palette, card.bounds);
                }
            }
        }
    }
    /// The card of a curve lights up together with the curve.
    fn hovered(&self) -> Hit {
        match &self.found {
            Some(found) if found.at.is_some() && self.hit == Hit::Nothing => Hit::Curve(found.row),
            _ => self.hit,
        }
    }

    /// The keys that do something now.
    fn hints(&self) -> Vec<Hint> {
        let hint = |cap, meaning| Hint { cap, meaning };
        if let Some(ring) = &self.ring {
            return vec![
                hint("Esc", if ring.is_root() { "Close" } else { "Back" }),
                hint("Enter", "Choose"),
            ];
        }
        if let Some(editing) = &self.editing {
            let mut hints = vec![hint("Enter", "Done")];
            if editing.suggestions.is_open() {
                hints.extend([hint("Tab", "Complete"), hint("↓", "Choose")]);
            }
            return hints;
        }
        match self.selected.last() {
            Some(_) if self.selected.is_several() => vec![
                hint("Space", "Actions"),
                hint("Del", "Remove"),
                hint("Esc", "Deselect"),
            ],
            Some(row) => {
                let mut hints = vec![
                    hint("Space", "Actions"),
                    hint("Enter", "Edit"),
                    hint("Del", "Remove"),
                ];
                if self.is_slider(row) {
                    hints.insert(0, hint("← →", "Move"));
                }
                if self.document.rows.len() > 1 {
                    hints.push(hint("Shift click", "Select more"));
                }
                hints
            }
            None => vec![
                hint("", "Type a formula"),
                hint("Space", "Actions"),
                hint("?", "Help"),
            ],
        }
    }

    /// What to show about the place under the pointer.
    fn tag(&self) -> Option<Tag> {
        const HEIGHT: f64 = 26.0;
        let found = self.found.as_ref()?;
        let text = Text::within(&self.context, &found.text, Style::medium(12.0), 420.0);
        let at = found.at.or(self.pointer)?;
        let width = text.width + 34.0;
        let room = self.room();
        // Above and to the right, unless that is outside.
        let x = if at[0] + 14.0 + width > room.right() - 8.0 {
            at[0] - 14.0 - width
        } else {
            at[0] + 14.0
        };
        let y = if at[1] - 14.0 - HEIGHT < 8.0 {
            at[1] + 14.0
        } else {
            at[1] - 14.0 - HEIGHT
        };
        Some(Tag {
            bounds: Rect::new(x, y, width, HEIGHT),
            dot: found.at.filter(|_| found.dot),
            text,
        })
    }
    fn paint_tag(&self, cr: &cairo::Context) {
        let (Some(tag), Some(found)) = (self.tag(), &self.found) else {
            return;
        };
        let palette = &self.palette;
        let color = self
            .document
            .rows
            .get(found.row)
            .and_then(|r| r.color)
            .map_or(palette.accent, |c| palette.series(c));
        let circle = |x: f64, y: f64, radius: f64| {
            cr.new_path();
            cr.arc(x, y, radius, 0.0, std::f64::consts::TAU);
        };
        if let Some([x, y]) = tag.dot {
            circle(x, y, 7.5);
            ink(cr, palette.background, 1.0);
            let _ = cr.fill();
            circle(x, y, 5.5);
            ink(cr, color, 1.0);
            let _ = cr.fill();
        }
        rounded(cr, tag.bounds, tag.bounds.height / 2.0);
        ink(cr, palette.background, 0.92);
        let _ = cr.fill_preserve();
        ink(cr, palette.ink, 0.12);
        cr.set_line_width(1.0);
        let _ = cr.stroke();
        circle(tag.bounds.x + 14.0, tag.bounds.middle(), 3.6);
        ink(cr, color, 1.0);
        let _ = cr.fill();
        ink(cr, palette.ink, 0.95);
        tag.text.left(cr, tag.bounds.x + 24.0, tag.bounds.middle());
    }
}

/// A line of text next to the pointer.
struct Tag {
    bounds: Rect,
    dot: Option<Spot>,
    text: Text,
}
