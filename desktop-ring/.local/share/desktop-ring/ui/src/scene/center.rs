//! The middle of the ring: the logo or a few words, inside of a dial.
use super::*;
use desktop_ring::core::menu::Scope;

impl Scene {
    pub(super) fn center(&self, cr: &cairo::Context, ring: &Ring) {
        let (unit, palette) = (self.unit, &self.palette);
        let radius = self.outer() * HUB - 6.0 * unit;
        cr.new_path();
        cr.arc(0.0, 0.0, radius, 0.0, TAU);
        let glow = 0.03 + 0.07 * self.hub.value;
        rgb(cr, blend(palette.background, palette.ink, glow), 0.95);
        let _ = cr.fill_preserve();
        rgb(cr, palette.ink, 0.1 + 0.12 * self.hub.value);
        cr.set_line_width(unit);
        let _ = cr.stroke();
        self.mark(cr, radius);
        self.gauge(cr, radius - 9.5 * unit);

        // One leaves before the other comes, so that they never overlap.
        let shown = (2.0 * self.snowflake.shown.value - 1.0).max(0.0);
        let words = (1.0 - 2.0 * self.snowflake.shown.value).max(0.0);
        self.snowflake
            .paint(cr, 43.0 * unit, self.tones(0.0), shown);
        if shown > 0.0
            && let Some(dial) = &self.measured
        {
            // The dial is open at the bottom, which leaves room for its value.
            let text = if dial.muted {
                "Muted".into()
            } else {
                format!("{}%", (100.0 * dial.value).round())
            };
            let bounds = Rect::centered(0.0, 55.0 * unit, 70.0 * unit, 16.0 * unit);
            rgb(cr, palette.ink, 0.62 * shown * self.snowflake.settled());
            let style = self.style(11.5, pango::Weight::Medium);
            Text::new(&self.context, &text, style, bounds).draw(cr);
        }
        if words > 0.0 {
            match ring.query() {
                Some((scope, query)) => self.prompt(cr, ring, (scope, query), words),
                None => self.words(cr, ring, words),
            }
        }
        if !ring.at_root() {
            let color = blend(palette.ink, palette.accent, self.hub.value);
            rgb(cr, color, lerp(0.5, 1.0, self.hub.value));
            icons::stroke(cr, icons::BACK, (0.0, 54.0 * unit), 17.0 * unit);
        }
    }

    /// Point at the selected sector from the center's edge.
    fn mark(&self, cr: &cairo::Context, radius: f64) {
        let shown = self.marker_shown.value;
        if shown < 0.01 {
            return;
        }
        let unit = self.unit;
        let half = (self.marker_width.value / 2.0 - 13.0 * unit / radius).clamp(0.05, PI) * shown;
        let middle = self.marker.value;
        cr.new_path();
        cr.arc(0.0, 0.0, radius, middle - half, middle + half);
        cr.set_line_cap(cairo::LineCap::Round);
        cr.set_line_width(2.6 * unit);
        rgb(cr, self.strong(), shown);
        let _ = cr.stroke();
    }

    fn gauge(&self, cr: &cairo::Context, radius: f64) {
        let shown = self.dial_shown.value;
        if shown == 0.0 {
            return;
        }
        let palette = &self.palette;
        let (start, sweep) = (0.75 * PI, 1.5 * PI);
        cr.set_line_cap(cairo::LineCap::Round);
        cr.set_line_width(5.0 * self.unit);
        cr.new_path();
        cr.arc(0.0, 0.0, radius, start, start + sweep);
        rgb(cr, palette.ink, 0.12 * shown);
        let _ = cr.stroke();
        if self.dial.value > 0.001 {
            cr.arc(0.0, 0.0, radius, start, start + sweep * self.dial.value);
            if self.measured.is_some_and(|dial| dial.muted) {
                rgb(cr, palette.ink, 0.35 * shown);
            } else {
                let color = blend(palette.accent, palette.danger, self.alarm.value);
                rgb(cr, color, shown);
            }
            let _ = cr.stroke();
        }
    }

    fn words(&self, cr: &cairo::Context, ring: &Ring, alpha: f64) {
        let (unit, palette) = (self.unit, &self.palette);
        let selected = ring.selected();
        let level = ring.channel().and_then(|c| ring.volume(c));
        let detail = selected.map(|e| e.detail.as_str()).unwrap_or_default();
        let menu = ring.current();
        // Large titles are values, small ones are names.
        let (title, large, detail) = match (level, selected, &menu.summary) {
            (_, Some(entry), _) if ring.armed() => (
                format!("{}?", entry.name()),
                false,
                "Press again to confirm",
            ),
            (Some(device), ..) => {
                let name = if device.short_label.is_empty() {
                    &device.label
                } else {
                    &device.short_label
                };
                let detail = if detail.is_empty() { name } else { detail };
                if device.muted {
                    ("Muted".into(), false, detail)
                } else {
                    (format!("{}%", device.volume), true, detail)
                }
            }
            (None, Some(entry), _) => (entry.name().into(), false, detail),
            (None, None, Some(summary)) => (summary.title.clone(), true, &*summary.detail),
            (None, None, None) => (menu.label.clone(), false, ""),
        };
        let mut style = self.style(if large { 31.0 } else { 17.0 }, pango::Weight::Bold);
        style.lines = if large { 1 } else { 2 };
        let y = if detail.is_empty() { 0.0 } else { -13.0 };
        let bounds = Rect::centered(0.0, y * unit, 112.0 * unit, 42.0 * unit);
        let ink = blend(palette.ink, palette.danger, self.danger.value);
        rgb(cr, ink, alpha);
        Text::new(&self.context, &title, style, bounds).draw(cr);
        let mut style = self.style(12.0, pango::Weight::Normal);
        style.lines = 2;
        let bounds = Rect::centered(0.0, 19.0 * unit, 100.0 * unit, 32.0 * unit);
        rgb(cr, palette.ink, 0.7 * alpha);
        Text::new(&self.context, detail, style, bounds).draw(cr);
    }

    /// What is being typed, with a cursor behind it.
    fn prompt(&self, cr: &cairo::Context, ring: &Ring, search: (Scope, &str), alpha: f64) {
        let (scope, query) = search;
        let (unit, palette) = (self.unit, &self.palette);
        let (sign, hint, stock) = match scope {
            Scope::Everything => ("/", "Search", "Anything in the ring".into()),
            Scope::Packages => {
                let stock = format!("{} packages", grouped(ring.stock()));
                (",", "Package", stock)
            }
        };
        let style = self.style(18.0, pango::Weight::Bold);
        let bounds = Rect::centered(0.0, -37.0 * unit, 30.0 * unit, 22.0 * unit);
        rgb(cr, palette.accent, alpha);
        Text::new(&self.context, sign, style, bounds).draw(cr);

        let style = self.style(17.0, pango::Weight::Semibold);
        // The end is what is being typed, so a long query loses its beginning.
        let room = 104.0 * unit;
        let mut shown = query.to_string();
        let mut cut = 0;
        while style.width(&self.context, &shown) > room {
            cut += 1;
            shown = format!("…{}", query.chars().skip(cut).collect::<String>());
        }
        let empty = query.is_empty();
        let text = if empty { hint } else { &shown };
        // Spaces at the end do not count towards the text's own width.
        let trailing = shown.len() - shown.trim_end().len();
        let width = style.width(&self.context, text).min(room);
        let y = -9.0 * unit;
        let bounds = Rect::centered(0.0, y, width + 4.0 * unit, 24.0 * unit);
        rgb(cr, palette.ink, alpha * if empty { 0.4 } else { 1.0 });
        Text::new(&self.context, text, style, bounds).draw(cr);
        let side = if empty { -1.0 } else { 1.0 };
        let x = side * (width / 2.0 + 2.0 * unit) + trailing as f64 * 4.0 * unit;
        paint::rounded(cr, Rect::centered(x, y, 2.0 * unit, 19.0 * unit), unit);
        rgb(cr, palette.accent, alpha);
        let _ = cr.fill();

        let below = match ring.matches() {
            _ if empty => stock,
            0 => "Nothing found".into(),
            1 => "1 match".into(),
            count => format!("{} matches", grouped(count)),
        };
        let mut style = self.style(12.0, pango::Weight::Normal);
        style.lines = 2;
        let bounds = Rect::centered(0.0, 21.0 * unit, 104.0 * unit, 32.0 * unit);
        rgb(cr, palette.ink, 0.7 * alpha);
        Text::new(&self.context, &below, style, bounds).draw(cr);
    }
}

/// 24310 as "24,310".
fn grouped(number: usize) -> String {
    let digits = number.to_string();
    let groups: Vec<_> = digits.as_bytes().rchunks(3).rev().collect();
    let text = |group: &&[u8]| String::from_utf8_lossy(group).into_owned();
    groups.iter().map(text).collect::<Vec<_>>().join(",")
}

#[cfg(test)]
mod tests {
    #[test]
    fn large_numbers_are_grouped() {
        let grouped = [0, 999, 1000, 24310, 1234567].map(super::grouped);
        assert_eq!(grouped, ["0", "999", "1,000", "24,310", "1,234,567"]);
    }
}
