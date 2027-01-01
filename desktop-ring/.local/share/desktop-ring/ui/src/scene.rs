//! What the ring looks like right now: the laid-out menu, its motion and its painting.
mod center;
mod margin;
use super::{
    geometry::{HUB, Rect, Room, middle, turn},
    icons,
    motion::{Eased, ease, lerp},
    paint::{self, Palette, Rgb, Style, Text, blend, rgb},
    ring::{Dial, Ring},
    snowflake::{self, Snowflake},
};
use desktop_ring::core::{
    config::Theme,
    find,
    menu::{Channel, Entry, Symbol},
};
use gtk::{cairo, pango, prelude::*};
use margin::Note;
use std::f64::consts::{FRAC_PI_2, PI, TAU};

// Lengths in units of a ring whose radius is 214.
const GAP: f64 = 5.0;
const CORNER: f64 = 11.0;
const LIFT: f64 = 6.0;
const ICON: f64 = 30.0;

struct Sector {
    entry: Entry,
    middle: f64,
    /// The key that chooses it.
    number: Text,
    icon: (f64, f64),
    /// A number or a font's glyph instead of a drawn icon.
    glyph: Option<Text>,
    label: Text,
    status: Option<Text>,
    highlight: Eased,
}
struct Level {
    id: String,
    sectors: Vec<Sector>,
}
impl Level {
    fn step(&self) -> f64 {
        TAU / self.sectors.len().max(1) as f64
    }
    /// The sector that leads towards the last of these menus.
    fn towards(&self, chain: &[String]) -> Option<usize> {
        self.sectors.iter().position(|sector| {
            let own = find::steps(&sector.entry.id).next_back();
            chain.iter().any(|menu| Some(menu.as_str()) == own)
        })
    }
}

/// A submenu opening out of, or folding back into, the sector that leads to it.
struct Unfold {
    /// The menu that is being left.
    other: Level,
    /// The connecting sector in the outer menu.
    pivot: usize,
    entering: bool,
    progress: f64,
}

/// Where a sector is drawn, which differs from its resting place while menus unfold.
#[derive(Clone, Copy)]
struct Pose {
    middle: f64,
    width: f64,
    gap: f64,
    tint: f64,
    alpha: f64,
    text: f64,
}

/// How much of a sector's contents shows. Entries that cannot be chosen stay faint.
fn presence(ring: &Ring, entry: &Entry, pose: &Pose) -> f64 {
    let available = entry.enabled || ring.busy(entry);
    pose.text * if available { 1.0 } else { 0.4 }
}

pub struct Scene {
    theme: Theme,
    palette: Palette,
    context: pango::Context,
    radius: f64,
    unit: f64,
    level: Level,
    /// The menus on the way to the visible one.
    chain: Vec<String>,
    unfold: Option<Unfold>,
    opening: f64,
    /// How many sectors share the ring, which glides when entries come and go.
    count: Eased,
    volumes: [Eased; 2],
    measured: Option<Dial>,
    dial: Eased,
    dial_shown: Eased,
    alarm: Eased,
    snowflake: Snowflake,
    /// The logo makes way for a level that has just changed.
    reading: bool,
    /// The mark on the center's edge that follows the selection.
    marker: Eased,
    marker_width: Eased,
    marker_shown: Eased,
    hub: Eased,
    danger: Eased,
    digits: Eased,
    note: Option<Note>,
    note_width: Eased,
    note_shade: Eased,
    toast: Option<Text>,
    working: bool,
    spin: f64,
    clock: Option<i64>,
}

impl Scene {
    pub fn new(theme: Theme, radius: f64, ring: &Ring) -> Self {
        let mut scene = Self {
            palette: Palette::new(&theme),
            context: pangocairo::FontMap::default().create_context(),
            theme,
            radius,
            unit: radius / 214.0,
            level: Level {
                id: String::new(),
                sectors: vec![],
            },
            chain: vec![],
            unfold: None,
            opening: 0.0,
            count: Eased::default(),
            volumes: Default::default(),
            measured: None,
            dial: Eased::default(),
            dial_shown: Eased::default(),
            alarm: Eased::default(),
            snowflake: Snowflake::default(),
            reading: false,
            marker: Eased::default(),
            marker_width: Eased::default(),
            marker_shown: Eased::default(),
            hub: Eased::default(),
            danger: Eased::default(),
            digits: Eased::default(),
            note: None,
            note_width: Eased::default(),
            note_shade: Eased::default(),
            toast: None,
            working: false,
            spin: 0.0,
            clock: None,
        };
        scene.sync(ring, false);
        for value in scene.values() {
            value.value = value.target;
        }
        scene
    }

    fn values(&mut self) -> impl Iterator<Item = &mut Eased> {
        self.volumes
            .iter_mut()
            .chain([
                &mut self.count,
                &mut self.dial,
                &mut self.dial_shown,
                &mut self.alarm,
                &mut self.marker,
                &mut self.marker_width,
                &mut self.marker_shown,
                &mut self.hub,
                &mut self.danger,
                &mut self.digits,
                &mut self.note_width,
                &mut self.note_shade,
            ])
            .chain(self.snowflake.values())
            .chain(self.level.sectors.iter_mut().map(|s| &mut s.highlight))
    }

    fn style(&self, size: f64, weight: pango::Weight) -> Style<'_> {
        Style {
            font: &self.theme.font,
            size: size * self.unit,
            weight,
            lines: 1,
        }
    }

    fn sector_layout(&self, entry: &Entry, index: usize, count: usize) -> Sector {
        let unit = self.unit;
        let room = Room {
            inner: self.radius * HUB,
            outer: self.radius,
            angle: middle(index, count),
            step: TAU / count as f64,
            padding: 11.0 * unit,
        };
        let mut label = self.style(14.0, pango::Weight::Semibold);
        let status = self.style(11.5, pango::Weight::Normal);
        let natural = label.width(&self.context, &entry.label);
        let glyph = match &entry.symbol {
            Symbol::Number(number) => {
                Some((number.to_string(), self.style(24.0, pango::Weight::Bold)))
            }
            Symbol::Icon(icon) if icons::named(icon).is_none() => {
                let font = &self.theme.icon_font;
                let style = self.style(26.0, pango::Weight::Normal);
                Some((icon.to_string(), Style { font, ..style }))
            }
            _ => None,
        };
        let icon = match (&entry.symbol, &glyph) {
            (_, Some((text, style))) => {
                let width = style.width(&self.context, text);
                width.clamp(ICON * unit, 2.0 * ICON * unit)
            }
            (Symbol::Screens { tiles, .. }, _) if tiles.len() > 1 => ICON * icons::DESK * unit,
            _ => ICON * unit,
        };
        let mut rows = vec![(icon, (ICON + 7.0) * unit), (natural, 19.0 * unit)];
        if !entry.status.is_empty() {
            rows.push((status.width(&self.context, &entry.status), 16.0 * unit));
        }
        let mut places = room.stack(&rows);
        if places
            .get(1)
            .is_none_or(|p| p.width < natural * paint::SMALLEST)
        {
            label.lines = 2;
            rows[1] = (natural.min(132.0 * unit), 37.0 * unit);
            places = room.stack(&rows);
        }
        if places.is_empty() {
            // Nothing fits, which real menus never reach. Keep at least the icon visible.
            let radius = self.radius * (1.0 + HUB) / 2.0;
            let (x, y) = (radius * room.angle.cos(), radius * room.angle.sin());
            places = rows
                .iter()
                .map(|r| Rect::centered(x, y, 1.0, r.1))
                .collect();
        }
        let center = (
            places[0].x + places[0].width / 2.0,
            places[0].y + ICON * unit / 2.0,
        );
        Sector {
            middle: room.angle,
            number: Text::new(
                &self.context,
                &(index + 1).to_string(),
                self.style(11.0, pango::Weight::Semibold),
                Rect::centered(0.0, 0.0, 15.0 * unit, 15.0 * unit),
            ),
            icon: center,
            glyph: glyph.map(|(text, style)| {
                let bounds = Rect::centered(center.0, center.1, icon, ICON * unit);
                Text::new(&self.context, &text, style, bounds)
            }),
            label: Text::new(&self.context, &entry.label, label, places[1]),
            status: places
                .get(2)
                .map(|place| Text::new(&self.context, &entry.status, status, *place)),
            highlight: Eased::default(),
            entry: entry.clone(),
        }
    }

    /// Follow the ring's state. `back` tells whether the pointer is on the way back.
    /// Returns whether a level needs reading.
    pub fn sync(&mut self, ring: &Ring, back: bool) -> bool {
        let menu = ring.current();
        let count = menu.entries.len();
        let mut kept: Vec<_> = std::mem::take(&mut self.level.sectors)
            .into_iter()
            .map(Some)
            .collect();
        let lights: Vec<_> = kept
            .iter()
            .flatten()
            .map(|sector: &Sector| (sector.entry.id.clone(), sector.highlight))
            .collect();
        let same_menu = self.level.id == menu.id;
        let reusable = same_menu && kept.len() == count;
        let sectors: Vec<_> = menu
            .entries
            .iter()
            .enumerate()
            .map(|(i, entry)| {
                // The best match stays lit while typing. Elsewhere, entries keep their light
                // when others come or go.
                let highlight = if ring.typing() {
                    lights.get(i).map(|(_, light)| *light)
                } else {
                    let own = lights.iter().find(|(id, _)| *id == entry.id);
                    own.map(|(_, light)| *light)
                };
                let old = reusable.then(|| kept[i].take()).flatten();
                match old {
                    Some(old)
                        if old.entry.label == entry.label
                            && old.entry.status == entry.status
                            && old.entry.symbol == entry.symbol =>
                    {
                        Sector {
                            entry: entry.clone(),
                            ..old
                        }
                    }
                    _ => Sector {
                        highlight: highlight.filter(|_| same_menu).unwrap_or_default(),
                        ..self.sector_layout(entry, i, count)
                    },
                }
            })
            .collect();
        let level = Level {
            id: menu.id.clone(),
            sectors,
        };
        let mut previous = std::mem::replace(&mut self.level, level);
        if same_menu && !reusable {
            // Entries came or went, so the sectors that were unfolding no longer match.
            self.unfold = None;
        }
        self.count.target = count as f64;
        if !same_menu {
            self.count.value = self.count.target;
            previous.sectors = kept.into_iter().flatten().collect();
            let chain = ring.chain();
            let left = std::mem::replace(&mut self.chain, chain);
            self.unfold = match (previous.towards(&self.chain), self.level.towards(&left)) {
                (Some(pivot), _) => Some((pivot, true)),
                (None, Some(pivot)) => Some((pivot, false)),
                _ => None,
            }
            .map(|(pivot, entering)| Unfold {
                other: previous,
                pivot,
                entering,
                progress: 0.0,
            });
            if let Some(Unfold {
                pivot,
                entering: false,
                ..
            }) = self.unfold
            {
                self.level.sectors[pivot].highlight = Eased::at(1.0);
            }
        }
        let selected = ring.index();
        self.marker_shown.target = f64::from(selected.is_some());
        if let Some(selected) = selected {
            // Take the short way around, however often it has gone around already.
            self.marker.target += turn(self.marker.target, middle(selected, count));
            self.marker_width.target = self.level.step();
            if self.marker_shown.value == 0.0 {
                self.marker.value = self.marker.target;
                self.marker_width.value = self.marker_width.target;
            }
        }
        for (i, sector) in self.level.sectors.iter_mut().enumerate() {
            let lit = selected == Some(i) && sector.entry.enabled;
            sector.highlight.target = f64::from(lit);
        }
        for channel in Channel::ALL {
            let level = ring.volume(channel).map_or(0, |d| d.volume);
            self.volumes[channel as usize].target = f64::from(level.min(100)) / 100.0;
        }
        let dial = ring.dial();
        if let Some(dial) = dial {
            self.dial.target = dial.value;
            self.alarm.target = f64::from(dial.alarming);
            if self.dial_shown.value == 0.0 {
                self.dial.value = dial.value;
            }
        }
        self.dial_shown.target = f64::from(dial.is_some());
        let last = std::mem::replace(&mut self.measured, dial);
        let changed = matches!((dial, last), (Some(new), Some(old))
            if new != old && new.channel.is_some() && new.channel == old.channel);
        let entry = selected.map(|i| &self.level.sectors[i].entry);
        let snowflake = ring.snowflake();
        // Hovering something else is a sign that the level has been read.
        self.reading = snowflake && entry.is_none() && (self.reading || changed);
        self.snowflake.shown.target = f64::from(snowflake && !self.reading);
        self.snowflake.spinning = ring.snapshot().nix.running.is_some();
        self.snowflake.point(selected.map(|i| middle(i, count)));
        self.hub.target = f64::from(back);
        self.danger.target = f64::from(ring.armed());
        self.digits.target = f64::from(!ring.typing());
        self.working = menu.entries.iter().any(|e| ring.busy(e));
        self.annotate(ring);
        self.reading && changed
    }
    /// The level has been on show for long enough.
    pub fn read(&mut self) {
        if std::mem::take(&mut self.reading) {
            self.snowflake.shown.target = 1.0;
        }
    }

    /// Move everything on to a frame time in microseconds. Returns false at rest.
    pub fn advance(&mut self, now: i64) -> bool {
        let elapsed = self
            .clock
            .replace(now)
            .map_or(0.0, |last| (now - last) as f64 / 1000.0)
            .clamp(0.0, 40.0);
        let duration = f64::from(self.theme.animation_ms);
        let (fraction, linear) = if duration == 0.0 {
            (1.0, 1.0)
        } else {
            (1.0 - (-3.5 * elapsed / duration).exp(), elapsed / duration)
        };
        let mut moving = self.opening < 1.0;
        self.opening = (self.opening + linear / 1.3).min(1.0);
        if let Some(unfold) = &mut self.unfold {
            unfold.progress += linear / 1.6;
            if unfold.progress >= 1.0 {
                self.unfold = None;
            }
            moving = true;
        }
        for value in self.values() {
            moving |= value.step(fraction);
        }
        moving |= self.snowflake.advance(elapsed, 2.4 * duration);
        if self.working {
            self.spin = (self.spin + elapsed / 900.0).fract();
            moving = true;
        }
        if !moving {
            self.clock = None;
        }
        moving
    }

    /// The ring's current radius. It grows into place while its text keeps its size.
    fn outer(&self) -> f64 {
        self.radius * lerp(0.86, 1.0, ease(self.opening))
    }

    /// Paint around the origin.
    pub fn paint(&self, cr: &cairo::Context, ring: &Ring) {
        self.shadow(cr);
        match &self.unfold {
            Some(unfold) => self.unfolding(cr, ring, unfold),
            None if self.level.sectors.is_empty() => self.hollow(cr),
            None => {
                self.vacated(cr);
                for (i, sector) in self.level.sectors.iter().enumerate() {
                    self.sector(cr, ring, sector, &self.pose(i));
                }
            }
        }
        self.center(cr, ring);
        self.annotation(cr);
        match &self.toast {
            Some(toast) => self.toast(cr, toast),
            None => self.hints(cr, ring),
        }
    }

    /// Where a sector is while the ring is divided anew. The last one opens like a fan.
    fn pose(&self, index: usize) -> Pose {
        let count = self.count.value.max(1.0);
        let part = (count - index as f64).clamp(0.0, 1.0);
        Pose {
            middle: (index as f64 + (part - 1.0) / 2.0) * TAU / count - FRAC_PI_2,
            width: part * TAU / count,
            gap: 1.0,
            tint: 0.0,
            alpha: 1.0,
            text: part,
        }
    }

    /// The ring without any sectors.
    fn hollow(&self, cr: &cairo::Context) {
        let edges = (self.outer() * HUB, self.outer());
        paint::segment(cr, edges, (0.0, TAU), 0.0, 0.0);
        rgb(cr, self.surface(), 0.93);
        let _ = cr.fill();
    }

    /// The place of sectors that have gone, which closes behind the remaining ones.
    fn vacated(&self, cr: &cairo::Context) {
        let (count, left) = (self.count.value, self.level.sectors.len() as f64);
        if count - left < 0.01 {
            return;
        }
        let middle = ((count + left - 1.0) / 2.0) * TAU / count - FRAC_PI_2;
        let slice = (middle, (count - left) * TAU / count);
        let edges = (self.outer() * HUB, self.outer());
        let unit = self.unit;
        if paint::segment(cr, edges, slice, GAP * unit, CORNER * unit) {
            rgb(cr, self.surface(), 0.93);
            let _ = cr.fill();
        }
    }

    /// The key that chooses a sector, in the corner where the sector begins.
    fn number(&self, cr: &cairo::Context, ring: &Ring, sector: &Sector, pose: &Pose) {
        let alpha = self.digits.value * presence(ring, &sector.entry, pose);
        if alpha < 0.01 {
            return;
        }
        let unit = self.unit;
        let radius = self.outer() * HUB + 11.5 * unit;
        let angle = if pose.width > PI {
            pose.middle
        } else {
            pose.middle - pose.width / 2.0 + 13.0 * unit / radius
        };
        let lit = sector.highlight.value.max(pose.tint);
        let ink = blend(self.palette.ink, self.palette.on(self.strong()), lit);
        let _ = cr.save();
        cr.translate(radius * angle.cos(), radius * angle.sin());
        rgb(cr, ink, lerp(0.7, 0.9, lit) * alpha);
        sector.number.draw(cr);
        let _ = cr.restore();
    }

    fn shadow(&self, cr: &cairo::Context) {
        let y = 5.0 * self.unit;
        let (from, to) = (self.outer() - 2.0 * y, self.outer() + 6.0 * y);
        let gradient = cairo::RadialGradient::new(0.0, y, from, 0.0, y, to);
        for (stop, alpha) in [(0.0, 0.34), (0.35, 0.18), (0.7, 0.06), (1.0, 0.0)] {
            gradient.add_color_stop_rgba(stop, 0.0, 0.0, 0.0, alpha);
        }
        let _ = cr.set_source(&gradient);
        // Gradients are costly per pixel, so leave out what the sectors cover anyway.
        cr.new_path();
        cr.arc(0.0, y, to, 0.0, TAU);
        cr.new_sub_path();
        cr.arc_negative(0.0, y, from, TAU, 0.0);
        let _ = cr.fill();
    }

    /// The connecting sector grows into its whole submenu while its neighbors give way.
    fn unfolding(&self, cr: &cairo::Context, ring: &Ring, unfold: &Unfold) {
        let progress = ease(unfold.progress);
        let (outer, inner, open) = if unfold.entering {
            (&unfold.other, &self.level, progress)
        } else {
            (&self.level, &unfold.other, 1.0 - progress)
        };
        let pivot = &outer.sectors[unfold.pivot];
        let turns: Vec<_> = inner
            .sectors
            .iter()
            .map(|s| turn(pivot.middle, s.middle))
            .collect();
        // An even number of entries cannot be centered on the pivot, so the fan turns a
        // little while it opens.
        let first = turns.iter().copied().fold(f64::INFINITY, f64::min);
        let last = turns.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        let offset = (first + last) / 2.0;
        let center = pivot.middle + offset * open;
        let folded = outer.step() / TAU;
        let spread = lerp(folded, 1.0, open);
        let rest = if folded < 1.0 {
            (1.0 - spread) / (1.0 - folded)
        } else {
            0.0
        };
        for (i, sector) in outer.sectors.iter().enumerate() {
            if i != unfold.pivot {
                let around = (sector.middle - pivot.middle).rem_euclid(TAU) - PI;
                let pose = Pose {
                    middle: center + PI + around * rest,
                    width: outer.step() * rest,
                    gap: 1.0,
                    tint: 0.0,
                    alpha: 1.0 - open,
                    text: (1.0 - 3.0 * open).max(0.0),
                };
                self.sector(cr, ring, sector, &pose);
            }
        }
        for (sector, turned) in inner.sectors.iter().zip(turns) {
            let pose = Pose {
                middle: center + (turned - offset) * spread,
                width: inner.step() * spread,
                gap: lerp(0.2, 1.0, open),
                tint: (1.0 - 1.6 * open).max(0.0),
                alpha: 1.0,
                text: ((open - 0.45) / 0.55).max(0.0),
            };
            self.sector(cr, ring, sector, &pose);
        }
        let pose = Pose {
            middle: center,
            width: 0.0,
            gap: 1.0,
            tint: 1.0,
            alpha: 0.0,
            text: (1.0 - 3.0 * open).max(0.0),
        };
        self.face(cr, ring, pivot, &pose);
        let corner = Pose {
            width: outer.step(),
            ..pose
        };
        self.number(cr, ring, pivot, &corner);
    }

    fn sector(&self, cr: &cairo::Context, ring: &Ring, sector: &Sector, pose: &Pose) {
        let (unit, palette) = (self.unit, &self.palette);
        let lit = sector.highlight.value.max(pose.tint);
        let edges = (
            self.outer() * HUB,
            self.outer() + LIFT * unit * sector.highlight.value,
        );
        let gap = GAP * unit * pose.gap;
        let slice = (pose.middle, pose.width);
        if !paint::segment(cr, edges, slice, gap, CORNER * unit) {
            return;
        }
        let fill = blend(self.surface(), self.strong(), lit);
        rgb(cr, fill, lerp(0.93, 1.0, lit) * pose.alpha);
        let _ = cr.fill_preserve();
        rgb(cr, palette.ink, 0.1 * (1.0 - lit) * pose.alpha);
        cr.set_line_width(unit);
        let _ = cr.stroke();
        self.face(cr, ring, sector, pose);
        self.number(cr, ring, sector, pose);
    }

    fn surface(&self) -> Rgb {
        blend(self.palette.background, self.palette.ink, 0.065)
    }
    /// The color of a selected sector.
    fn strong(&self) -> Rgb {
        blend(self.palette.accent, self.palette.danger, self.danger.value)
    }
    /// The two colors of the logo, on the ring or on a selected sector.
    fn tones(&self, lit: f64) -> [Rgb; 2] {
        let on = self.palette.on(self.strong());
        let light = blend(self.palette.accent, self.palette.ink, 0.55);
        [
            blend(self.palette.accent, on, lit),
            blend(light, blend(on, self.strong(), 0.35), lit),
        ]
    }

    /// The icon, texts and markers on top of a sector.
    fn face(&self, cr: &cairo::Context, ring: &Ring, sector: &Sector, pose: &Pose) {
        let (unit, palette, entry) = (self.unit, &self.palette, &sector.entry);
        let busy = ring.busy(entry);
        let alpha = presence(ring, entry, pose);
        if alpha <= 0.0 {
            return;
        }
        let lit = sector.highlight.value.max(pose.tint);
        let on = palette.on(self.strong());
        let ink = blend(palette.ink, on, lit);
        let accent = blend(palette.accent, on, lit);
        let _ = cr.save();
        let across = self.outer() * (1.0 + HUB) / 2.0 + LIFT / 2.0 * unit * lit;
        let rest = self.radius * (1.0 + HUB) / 2.0;
        cr.translate(
            across * pose.middle.cos() - rest * sector.middle.cos(),
            across * pose.middle.sin() - rest * sector.middle.sin(),
        );
        rgb(cr, if entry.active { accent } else { ink }, alpha);
        if busy {
            cr.new_path();
            cr.set_line_width(2.4 * unit);
            cr.set_line_cap(cairo::LineCap::Round);
            let from = self.spin * TAU;
            let (x, y) = sector.icon;
            cr.arc(x, y, 0.36 * ICON * unit, from, from + 0.72 * TAU);
            let _ = cr.stroke();
        } else if let Some(glyph) = &sector.glyph {
            glyph.draw(cr);
        } else if let Symbol::Snowflake { turning } = entry.symbol {
            let turned = if turning {
                self.snowflake.spin * TAU
            } else {
                0.0
            };
            let size = 0.54 * ICON * unit;
            snowflake::draw(cr, sector.icon, size, turned, self.tones(lit), alpha);
        } else {
            let level = match entry.symbol {
                Symbol::Volume(channel) => Some((
                    100.0 * self.volumes[channel as usize].value,
                    ring.volume(channel).is_some_and(|d| d.muted),
                )),
                _ => None,
            };
            icons::draw(
                cr,
                &entry.symbol,
                level,
                sector.icon,
                ICON * unit,
                (accent, alpha),
            );
        }
        rgb(cr, ink, alpha);
        sector.label.draw(cr);
        if let Some(status) = &sector.status {
            rgb(cr, ink, lerp(0.66, 0.9, lit) * alpha);
            status.draw(cr);
        }
        let _ = cr.restore();

        let rim = self.outer() - 7.5 * unit + LIFT * unit * sector.highlight.value;
        cr.set_line_cap(cairo::LineCap::Round);
        cr.set_line_width(3.0 * unit);
        let meter = match entry.symbol {
            Symbol::Volume(channel) => {
                let color = if ring.volume(channel).is_none_or(|d| d.muted) {
                    (ink, 0.35)
                } else {
                    (accent, 1.0)
                };
                Some((self.volumes[channel as usize].value, color))
            }
            _ => entry.meter.map(|meter| {
                let color = if meter.alarming {
                    blend(palette.danger, on, lit)
                } else {
                    accent
                };
                (meter.value, (color, 1.0))
            }),
        };
        if let Some((value, (color, strength))) = meter {
            // Levels fill upwards, or from left to right along the top and bottom.
            let half = (pose.width / 2.0 - 17.0 * unit / rim).max(0.0);
            let (start, end) = (pose.middle - half, pose.middle + half);
            let fall = start.sin() - end.sin();
            let from_start = fall > 0.01 || fall.abs() <= 0.01 && start.cos() < end.cos();
            let filled = 2.0 * half * value;
            cr.new_path();
            cr.arc(0.0, 0.0, rim, start, end);
            rgb(cr, ink, 0.16 * alpha);
            let _ = cr.stroke();
            if filled > 0.0 {
                cr.new_path();
                if from_start {
                    cr.arc(0.0, 0.0, rim, start, start + filled);
                } else {
                    cr.arc(0.0, 0.0, rim, end - filled, end);
                }
                rgb(cr, color, alpha * strength);
                let _ = cr.stroke();
            }
        } else if entry.active {
            let half = 11.0 * unit / rim;
            cr.new_path();
            cr.arc(0.0, 0.0, rim, pose.middle - half, pose.middle + half);
            rgb(cr, accent, alpha);
            let _ = cr.stroke();
        }
    }
}
