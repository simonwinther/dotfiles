//! What surrounds the ring: a line of facts above it, and keys or messages below it.
use super::*;

/// The middle of the lines above and below the ring, from its edge.
const DISTANCE: f64 = 36.0;

const NOTICE: Symbol = Symbol::Icon(std::borrow::Cow::Borrowed("notice"));

/// A line of facts, laid out.
pub struct Note {
    content: String,
    /// The menu and the entry that it belongs to.
    place: (String, Option<String>),
    text: Text,
}

impl Scene {
    /// Follow what the ring has to say.
    pub(super) fn annotate(&mut self, ring: &Ring) {
        let content = ring.note();
        if content.is_empty() {
            self.note = None;
            return;
        }
        if self.note.as_ref().is_some_and(|n| n.content == content) {
            return;
        }
        let style = self.style(12.0, pango::Weight::Medium);
        let font = if content.starts_with("$ ") {
            "monospace"
        } else {
            &self.theme.font
        };
        let style = Style { font, ..style };
        // The ring may be close to the screen's edge, so stay within its width.
        let width = style.width(&self.context, content).min(1.9 * self.radius);
        let y = -self.radius - DISTANCE * self.unit;
        let bounds = Rect::centered(0.0, y, width, 30.0 * self.unit);
        let selected = ring.selected().map(|entry| entry.id.clone());
        let note = Note {
            text: Text::new(&self.context, content, style, bounds),
            content: content.into(),
            place: (ring.current().id.clone(), selected),
        };
        self.note_width.target = width / self.radius;
        match &self.note {
            None => {
                self.note_width.value = self.note_width.target;
                self.note_shade = Eased::at(1.0);
            }
            // Numbers that tick should not blink.
            Some(old) if old.place != note.place => {
                self.note_shade = Eased {
                    value: 0.0,
                    target: 1.0,
                };
            }
            Some(_) => {}
        }
        self.note = Some(note);
    }

    pub(super) fn annotation(&self, cr: &cairo::Context) {
        let Some(note) = &self.note else {
            return;
        };
        let width = self.note_width.value * self.radius + 28.0 * self.unit;
        let bounds = note.text.bounds;
        let middle = bounds.y + bounds.height / 2.0;
        let pill = Rect::centered(0.0, middle, width, bounds.height);
        self.pill(cr, pill);
        let _ = cr.save();
        // The pill may still be growing to the text's width.
        paint::rounded(cr, pill, 15.0 * self.unit);
        cr.clip();
        rgb(cr, self.palette.ink, 0.85 * self.note_shade.value);
        note.text.draw(cr);
        let _ = cr.restore();
    }

    pub fn say(&mut self, message: Option<&str>) {
        let style = Style {
            lines: 2,
            ..self.style(12.0, pango::Weight::Medium)
        };
        self.toast = message.map(|message| {
            let width = style.width(&self.context, message);
            let bounds = Rect::centered(
                0.0,
                self.radius + DISTANCE * self.unit,
                width.min(self.radius * 1.75),
                36.0 * self.unit,
            );
            Text::new(&self.context, message, style, bounds)
        });
    }

    /// The keys that do something here.
    pub(super) fn hints(&self, cr: &cairo::Context, ring: &Ring) {
        let volume = ring.channel().and_then(|c| ring.volume(c));
        let mut hints = vec![];
        if ring.armed() {
            hints.extend([("Enter", "Confirm"), ("Esc", "Cancel")]);
        } else if ring.typing() {
            hints.push(("Esc", "Back"));
            if let Some(entry) = ring.selected() {
                let verb = if entry.submenu().is_some() {
                    "Open"
                } else {
                    "Choose"
                };
                hints.extend([("Tab", "Next"), ("Enter", verb)]);
            }
        } else {
            hints.push(("Esc", if ring.at_root() { "Close" } else { "Back" }));
            if ring.at_root() && ring.selected().is_none() {
                hints.push(("/", "Search"));
                if ring.offers_packages() {
                    hints.push((",", "Try a package"));
                }
            }
            if let Some(device) = volume {
                hints.push(("Scroll", "Volume"));
                if ring.selected().is_some() || !ring.at_root() {
                    hints.push(("M", if device.muted { "Unmute" } else { "Mute" }));
                }
            }
        }
        let (unit, palette) = (self.unit, &self.palette);
        let key = self.style(10.5, pango::Weight::Semibold);
        let text = self.style(11.0, pango::Weight::Normal);
        let widths: Vec<_> = hints
            .iter()
            .map(|(cap, meaning)| {
                (
                    key.width(&self.context, cap) + 11.0 * unit,
                    text.width(&self.context, meaning),
                )
            })
            .collect();
        let (between, apart) = (6.0 * unit, 15.0 * unit);
        let total: f64 = widths.iter().map(|(a, b)| a + b + between).sum::<f64>()
            + apart * (hints.len() - 1) as f64;
        let y = self.radius + DISTANCE * unit;
        self.pill(cr, Rect::centered(0.0, y, total + 20.0 * unit, 30.0 * unit));
        let mut x = -total / 2.0;
        for ((cap, meaning), (cap_width, width)) in hints.into_iter().zip(widths) {
            let bounds = Rect::centered(x + cap_width / 2.0, y, cap_width, 18.0 * unit);
            paint::rounded(cr, bounds, 5.0 * unit);
            rgb(cr, palette.ink, 0.13);
            let _ = cr.fill();
            rgb(cr, palette.ink, 0.95);
            Text::new(&self.context, cap, key, bounds).draw(cr);
            x += cap_width + between;
            let bounds = Rect::centered(x + width / 2.0, y, width, 18.0 * unit);
            rgb(cr, palette.ink, 0.72);
            Text::new(&self.context, meaning, text, bounds).draw(cr);
            x += width + apart;
        }
    }

    fn pill(&self, cr: &cairo::Context, bounds: Rect) {
        paint::rounded(cr, bounds, 15.0 * self.unit);
        rgb(cr, self.palette.background, 0.9);
        let _ = cr.fill_preserve();
        rgb(cr, self.palette.ink, 0.1);
        cr.set_line_width(self.unit);
        let _ = cr.stroke();
    }

    pub(super) fn toast(&self, cr: &cairo::Context, toast: &Text) {
        let unit = self.unit;
        let icon = 20.0 * unit;
        let bounds = toast.bounds.moved(icon / 2.0 + 3.0 * unit, 0.0);
        self.pill(
            cr,
            Rect {
                x: toast.bounds.x - icon / 2.0 - 13.0 * unit,
                width: toast.bounds.width + icon + 26.0 * unit,
                ..toast.bounds
            },
        );
        let _ = cr.save();
        cr.translate(bounds.x - toast.bounds.x, 0.0);
        rgb(cr, self.palette.ink, 0.95);
        toast.draw(cr);
        let center = (
            toast.bounds.x - icon / 2.0 - 6.0 * unit,
            toast.bounds.y + toast.bounds.height / 2.0,
        );
        rgb(cr, self.palette.danger, 1.0);
        icons::draw(cr, &NOTICE, None, center, icon, (self.palette.danger, 1.0));
        let _ = cr.restore();
    }
}
