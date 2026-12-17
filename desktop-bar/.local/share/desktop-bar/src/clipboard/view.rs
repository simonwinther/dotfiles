use super::{Category, State};
use crate::{
    draw,
    layout::Rect,
    shell::{Entry, ImageKind, Model},
    text::Text,
    theme::{Color, Theme},
};
use clipboard_history::Item;
use tiny_skia::Pixmap;

const PREVIEW_SIZE: f32 = 17.0;
const LINE_HEIGHT: f32 = 25.0;
const CATEGORIES: [(Category, &str); 3] = [
    (Category::All, "All"),
    (Category::Images, "Images"),
    (Category::Text, "Text"),
];

/// The panel is measured in bar units. The compositor already accounts for
/// fractional display scaling in the logical output size.
pub fn output_size(width: u32, height: u32, scale: f32) -> (u32, u32) {
    let dimension = |pixels: u32, min, max, margin: f32| {
        let available = pixels as f32 / scale;
        (available * 0.6)
            .round()
            .clamp(min, max)
            .min((available - margin).floor())
            .max(1.0) as u32
    };
    (
        dimension(width, 760.0, 1440.0, 32.0),
        dimension(height, 448.0, 720.0, 16.0),
    )
}

pub struct Layout {
    pub history: Rect,
    pub preview: Rect,
    pub rows: usize,
}

impl Layout {
    pub fn new((width, height): (u32, u32), expanded: bool) -> Self {
        let content = Rect::new(
            20.0,
            94.0,
            (width as f32 - 40.0).max(1.0),
            (height as f32 - 114.0).max(1.0),
        );
        let list = ((content.w - 16.0) * 0.35).round();
        let offset = if expanded { 0.0 } else { list + 16.0 };
        Self {
            history: Rect::new(
                content.x,
                content.y,
                if expanded { 0.0 } else { list },
                content.h,
            ),
            preview: Rect::new(
                content.x + offset,
                content.y,
                (content.w - offset).max(1.0),
                content.h,
            ),
            rows: ((content.h / 72.0).round() as usize).clamp(1, 8),
        }
    }

    fn row(&self, index: usize) -> Rect {
        let pitch = self.history.h / self.rows as f32;
        Rect::new(
            self.history.x,
            self.history.y + index as f32 * pitch,
            self.history.w,
            pitch - 3.0,
        )
    }

    pub fn hit(&self, x: f32, y: f32) -> Option<usize> {
        (0..self.rows).find(|&index| self.row(index).contains(x, y))
    }

    fn category(index: usize) -> Rect {
        Rect::new(20.0 + index as f32 * 88.0, 53.0, 82.0, 29.0)
    }

    pub fn category_at(x: f32, y: f32) -> Option<Category> {
        CATEGORIES
            .iter()
            .enumerate()
            .find(|(i, _)| Self::category(*i).contains(x, y))
            .map(|(_, (category, _))| *category)
    }

    pub fn expand(&self) -> Rect {
        Rect::new(
            self.preview.x + self.preview.w - 41.0,
            self.preview.y + 7.0,
            32.0,
            30.0,
        )
    }

    fn body(&self) -> Rect {
        let r = self.preview;
        Rect::new(
            r.x + 19.0,
            r.y + 55.0,
            (r.w - 38.0).max(1.0),
            (r.h - 70.0).max(1.0),
        )
    }

    pub fn lines(&self) -> usize {
        ((self.body().h / LINE_HEIGHT).floor() as usize).max(1)
    }
}

/// Wrap measured glyph advances in a single pass. Preserve explicit line
/// breaks and leading indentation, breaking inside a word only if it cannot fit.
fn wrap(
    value: &str,
    width: f32,
    limit: usize,
    mut advance: impl FnMut(char) -> f32,
) -> Vec<String> {
    let mut lines = Vec::new();
    for source in value.split('\n') {
        let source = source
            .strip_suffix('\r')
            .unwrap_or(source)
            .replace('\t', "    ");
        let mut line = String::new();
        let mut used = 0.0;
        for token in source.split_inclusive(char::is_whitespace) {
            let word = token.trim_end();
            let word_width = word.chars().map(&mut advance).sum::<f32>();
            if used + word_width > width && !line.trim().is_empty() {
                lines.push(line.trim_end().to_owned());
                if lines.len() == limit {
                    return lines;
                }
                line.clear();
                used = 0.0;
            }
            for c in token.chars() {
                let w = advance(c);
                if used + w > width && !line.is_empty() {
                    if c.is_whitespace() && !line.trim().is_empty() {
                        continue;
                    }
                    lines.push(std::mem::take(&mut line));
                    if lines.len() == limit {
                        return lines;
                    }
                    used = 0.0;
                }
                line.push(c);
                used += w;
            }
        }
        lines.push(line);
        if lines.len() == limit {
            break;
        }
    }
    lines
}

/// Retain only the current layout. Closing the panel drops the cached text.
#[derive(Clone, Debug, Default)]
pub(super) struct WrappedPreview {
    value: String,
    font: String,
    width: f32,
    scale: f32,
    lines: Vec<String>,
}

impl State {
    fn preview_lines(
        &self,
        entry: &Entry,
        layout: &Layout,
        text: &mut Text,
        scale: f32,
    ) -> std::cell::Ref<'_, [String]> {
        let value = entry
            .clipboard
            .as_ref()
            .filter(|_| entry.image.is_empty())
            .map_or("", |item| item.preview.as_str());
        let value = super::bounded_preview(value);
        let width = layout.body().w * scale;
        let mut cached = self.wrapped.borrow_mut();
        if cached.scale != scale
            || cached.width != width
            || cached.font != text.family()
            || cached.value != value
        {
            *cached = WrappedPreview {
                value: value.into(),
                font: text.family().into(),
                width,
                scale,
                lines: wrap(value, width, usize::MAX, text.measure(PREVIEW_SIZE * scale)),
            };
        }
        drop(cached);
        std::cell::Ref::map(self.wrapped.borrow(), |preview| preview.lines.as_slice())
    }

    pub fn scroll_preview(&mut self, entry: &Entry, steps: i32, text: &mut Text, scale: f32) {
        let layout = self.layout();
        let max = self
            .preview_lines(entry, &layout, text, scale)
            .len()
            .saturating_sub(layout.lines());
        self.scroll = self.scroll.saturating_add_signed(steps as isize).min(max);
    }
}

fn timestamp(label: &str, today: &str, yesterday: &str) -> String {
    // Native labels have the form "Sat, 12 Dec 2026 12:44:04".
    let Some((_, rest)) = label.split_once(", ") else {
        return label.into();
    };
    let Some((date, time)) = rest.rsplit_once(' ') else {
        return label.into();
    };
    if time.len() != 8 || time.as_bytes()[2] != b':' || time.as_bytes()[5] != b':' {
        return label.into();
    }
    let day = if date == today {
        "Today"
    } else if date == yesterday {
        "Yesterday"
    } else {
        date
    };
    format!("{day}, {}", &time[..5])
}

struct View<'a> {
    p: &'a mut Pixmap,
    text: &'a mut Text,
    scale: f32,
    fg: Color,
    secondary: Color,
    accent: Color,
    opacity: f32,
}

impl View<'_> {
    fn line(&mut self, value: &str, area: Rect, baseline: f32, size: f32, color: Color) {
        let s = self.scale;
        self.text.draw_clipped(
            self.p,
            value,
            area.x * s,
            (area.y + baseline) * s,
            size * s,
            color,
            area.scale(s),
        );
    }

    fn centered(&mut self, value: &str, area: Rect, size: f32, color: Color) {
        let w = self.text.width(value, size * self.scale) / self.scale;
        let x = area.x + ((area.w - w) / 2.0).max(0.0);
        self.line(
            value,
            Rect::new(x, area.y, area.w, area.h),
            area.h * 0.5 + size * 0.36,
            size,
            color,
        );
    }

    fn image(&mut self, image: &Pixmap, rect: Rect) {
        let rect = rect.scale(self.scale);
        let ratio = (rect.w / image.width() as f32).min(rect.h / image.height() as f32);
        let transform = tiny_skia::Transform::from_scale(ratio, ratio).post_translate(
            (rect.x + (rect.w - image.width() as f32 * ratio) / 2.0).round(),
            (rect.y + (rect.h - image.height() as f32 * ratio) / 2.0).round(),
        );
        self.p.draw_pixmap(
            0,
            0,
            image.as_ref(),
            &tiny_skia::PixmapPaint {
                opacity: self.opacity,
                quality: tiny_skia::FilterQuality::Bilinear,
                ..Default::default()
            },
            transform,
            None,
        );
    }

    fn history_row(&mut self, model: &Model, position: usize, rect: Rect, date: &str) {
        let entry = &model.entries[model.filtered[position]];
        let s = self.scale;
        let focused = model.selected == position;
        let order = model
            .clipboard
            .selected
            .iter()
            .position(|id| id == &entry.id);
        let pinned = entry.clipboard.as_ref().is_some_and(Item::pinned);
        if focused || order.is_some() {
            draw::rounded(
                self.p,
                rect.scale(s),
                10.0 * s,
                self.accent.alpha(if focused { 0.15 } else { 0.07 }),
            );
        }
        if focused {
            draw::outline(self.p, rect.scale(s), 10.0 * s, 1.6 * s, self.accent);
        }
        let mut right = rect.x + rect.w - 12.0;
        if let Some(order) = order {
            let label = (order + 1).to_string();
            let w = (self.text.width(&label, 12.0 * s) / s + 12.0).max(23.0);
            let badge = Rect::new(right - w, rect.y + 10.0, w, 23.0);
            draw::rounded(self.p, badge.scale(s), 8.0 * s, self.accent.alpha(0.28));
            self.centered(&label, badge, 12.0, self.fg);
            right -= w + 8.0;
        }
        if pinned {
            self.centered(
                "󰐃",
                Rect::new(rect.x + rect.w - 35.0, rect.y + rect.h - 30.0, 23.0, 23.0),
                14.0,
                self.fg,
            );
        }
        let mut x = rect.x + 13.0;
        if !entry.image.is_empty() {
            let width = (rect.w - 200.0).clamp(36.0, 70.0);
            let area = Rect::new(x, rect.y + 10.0, width, rect.h - 20.0);
            if let Some(image) = model
                .images
                .get(&(entry.image.clone(), ImageKind::Clipboard))
            {
                self.image(image, area);
            } else {
                self.centered("", area, 18.0, self.secondary);
            }
            x += width + 12.0;
        }
        let label = Rect::new(x, rect.y, (right - x).max(1.0), rect.h);
        let lines = if entry.image.is_empty() && rect.h >= 62.0 {
            2
        } else {
            1
        };
        let value = entry
            .clipboard
            .as_ref()
            .map(|item| item.text.as_str())
            .filter(|v| !v.is_empty())
            .unwrap_or(&entry.name);
        let title = value.split_whitespace().collect::<Vec<_>>().join(" ");
        let mut snippet = wrap(&title, label.w * s, lines + 1, |c| {
            self.text.advance(c, 14.0 * s)
        });
        if snippet.len() > lines {
            let last = &mut snippet[lines - 1];
            while !last.is_empty()
                && self.text.width(last, 14.0 * s) + self.text.advance('…', 14.0 * s) > label.w * s
            {
                last.pop();
            }
            last.push('…');
        }
        let count = snippet.len().min(lines);
        let top = (rect.h - count as f32 * 18.0 - 20.0) / 2.0;
        for (i, line) in snippet.iter().take(count).enumerate() {
            self.line(line, label, top + 14.0 + i as f32 * 18.0, 14.0, self.fg);
        }
        let date_area = Rect::new(
            x,
            rect.y,
            rect.x + rect.w - x - if pinned { 42.0 } else { 10.0 },
            rect.h,
        );
        self.line(
            date,
            date_area,
            top + count as f32 * 18.0 + 16.0,
            12.0,
            self.secondary,
        );
    }

    fn preview(&mut self, model: &Model, entry: &Entry, layout: &Layout, date: &str) {
        let s = self.scale;
        let panel = layout.preview;
        draw::rounded(self.p, panel.scale(s), 13.0 * s, self.fg.alpha(0.06));
        draw::outline(
            self.p,
            panel.scale(s),
            13.0 * s,
            1.0 * s,
            self.fg.alpha(0.12),
        );
        let header = Rect::new(panel.x + 18.0, panel.y, panel.w - 66.0, 44.0);
        let kind = if entry.image.is_empty() {
            "Text"
        } else {
            &entry.name
        };
        self.line(
            &format!("{kind}  ·  {date}"),
            header,
            27.0,
            13.0,
            self.secondary,
        );
        self.centered(
            if model.clipboard.preview {
                ""
            } else {
                ""
            },
            layout.expand(),
            15.0,
            self.fg,
        );
        draw::rounded(
            self.p,
            Rect::new(panel.x + 16.0, panel.y + 43.0, panel.w - 32.0, 1.0).scale(s),
            0.0,
            self.fg.alpha(0.14),
        );

        let body = layout.body();
        if !entry.image.is_empty() {
            if let Some(image) = model
                .images
                .get(&(entry.image.clone(), ImageKind::Clipboard))
            {
                self.image(image, body);
            } else {
                let message = if model.images_pending {
                    "Loading image…"
                } else {
                    "Image preview unavailable"
                };
                self.centered(message, body, 14.0, self.secondary);
            }
            return;
        }
        let lines = model.clipboard.preview_lines(entry, layout, self.text, s);
        let visible = layout.lines();
        let max = lines.len().saturating_sub(visible);
        let first = model.clipboard.scroll.min(max);
        for (row, value) in lines.iter().skip(first).take(visible).enumerate() {
            self.line(
                value,
                body,
                18.0 + row as f32 * LINE_HEIGHT,
                PREVIEW_SIZE,
                self.fg,
            );
        }
        if max > 0 {
            let height = (body.h * visible as f32 / lines.len() as f32).max(20.0);
            let y = body.y + (body.h - height) * first as f32 / max as f32;
            draw::rounded(
                self.p,
                Rect::new(panel.x + panel.w - 9.0, y, 4.0, height).scale(s),
                2.0 * s,
                self.fg.alpha(0.42),
            );
        }
    }
}

pub fn draw(
    model: &Model,
    p: &mut Pixmap,
    text: &mut Text,
    theme: &Theme,
    scale: f32,
    opacity: f32,
) {
    let state = &model.clipboard;
    let layout = state.layout();
    let fg = theme.text().alpha(opacity);
    let mut view = View {
        p,
        text,
        scale,
        fg,
        secondary: fg.alpha(0.82),
        accent: theme.accent().alpha(opacity),
        opacity,
    };
    for (i, (category, label)) in CATEGORIES.iter().enumerate() {
        let area = Layout::category(i);
        let current = state.category == *category;
        if current {
            draw::rounded(
                view.p,
                area.scale(scale),
                9.0 * scale,
                view.accent.alpha(0.20),
            );
        }
        view.centered(label, area, 13.0, if current { fg } else { view.secondary });
    }
    let total = model.filtered.len();
    let count = if state.selected.is_empty() {
        format!("{} of {total}", (model.selected + 1).min(total))
    } else {
        format!("{} selected", state.selected.len())
    };
    let w = view.text.width(&count, 13.0 * scale) / scale;
    view.line(
        &count,
        Rect::new(state.size.0 as f32 - 24.0 - w, 53.0, w + 2.0, 29.0),
        20.0,
        13.0,
        view.secondary,
    );
    if model.loading || total == 0 {
        let message = if model.loading {
            "Loading…"
        } else if !model.error.is_empty() {
            &model.error
        } else {
            "No matches"
        };
        view.centered(
            message,
            Rect::new(0.0, 94.0, state.size.0 as f32, layout.preview.h),
            15.0,
            view.secondary,
        );
        return;
    }
    let (today, yesterday) = crate::modules::clock::local_dates();
    if !state.preview {
        for (row, &index) in model
            .filtered
            .iter()
            .skip(state.first)
            .take(layout.rows)
            .enumerate()
        {
            let date = timestamp(&model.entries[index].detail, &today, &yesterday);
            view.history_row(model, state.first + row, layout.row(row), &date);
        }
    }
    if let Some(&index) = model.filtered.get(model.selected) {
        let entry = &model.entries[index];
        view.preview(
            model,
            entry,
            &layout,
            &timestamp(&entry.detail, &today, &yesterday),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn size_and_hit_regions_follow_the_logical_display() {
        for (screen, size, rows) in [
            ((1920, 1080), (1152, 648), 7),
            ((1600, 900), (960, 540), 6),
            ((3840, 2160), (1440, 720), 8),
            ((720, 440), (688, 424), 4),
        ] {
            assert_eq!(output_size(screen.0, screen.1, 1.0), size);
            let layout = Layout::new(size, false);
            assert_eq!(layout.rows, rows);
            for row in 0..rows {
                let area = layout.row(row);
                assert_eq!(layout.hit(area.x + 5.0, area.y + 5.0), Some(row));
                assert_eq!(layout.hit(area.x + 5.0, area.y + area.h + 1.0), None);
            }
            assert_eq!(layout.hit(layout.preview.x + 20.0, 120.0), None);
            assert!(layout.expand().x + layout.expand().w < size.0 as f32);
            let expanded = Layout::new(size, true);
            assert_eq!(expanded.hit(24.0, 120.0), None);
            assert_eq!(expanded.preview.w, size.0 as f32 - 40.0);
        }
        assert_eq!(output_size(1920, 1080, 1.2), (960, 540));
        assert_eq!(Layout::category_at(130.0, 65.0), Some(Category::Images));
        assert_eq!(Layout::category_at(105.0, 65.0), None);
    }

    #[test]
    fn wrapping_preserves_paragraphs_indentation_and_unicode() {
        let lines = wrap("one two three\r\n\n\tcode\næøå23456789", 8.0, 20, |_| {
            1.0
        });
        assert_eq!(
            lines,
            ["one two", "three", "", "    code", "æøå23456", "789"]
        );
        assert_eq!(
            wrap("abc WWW", 6.0, 2, |c| if c == 'W' { 2.0 } else { 1.0 }),
            ["abc", "WWW"]
        );
        assert_eq!(wrap("some long text", 4.0, 1, |_| 1.0), ["some"]);
    }

    #[test]
    fn compact_dates_keep_the_complete_minute_and_custom_labels() {
        let format = |label| timestamp(label, "12 Dec 2026", "11 Dec 2026");
        assert_eq!(format("Sat, 12 Dec 2026 12:44:04"), "Today, 12:44");
        assert_eq!(format("Fri, 11 Dec 2026 09:07:18"), "Yesterday, 09:07");
        assert_eq!(format("Thu, 10 Dec 2026 22:58:31"), "10 Dec 2026, 22:58");
        assert_eq!(format("Imported text"), "Imported text");
    }
}
