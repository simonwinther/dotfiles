//! The answer to a conversion that is typed in the launcher, such as "29.18 euro to dkk".
use crate::{draw, layout::Rect, shell::Entry, text::Text, theme::Theme};

pub const SIZE: (u32, u32) = (480, 176);
const CARD: Rect = Rect {
    x: 20.0,
    y: 52.0,
    w: 440.0,
    h: 84.0,
};
const CORNER: f32 = 12.0;
const MARGIN: f32 = 18.0;

/// Whether the search service should look for a conversion. It decides whether there is one.
pub fn possible(query: &str) -> bool {
    let words = query.to_lowercase();
    words.contains(|c: char| c.is_ascii_digit())
        && [" to ", " in "].iter().any(|word| words.contains(word))
}

pub fn answer(entries: &[Entry]) -> Option<&Entry> {
    entries
        .first()
        .filter(|entry| entry.action_provider == "convert")
}

pub fn hit(x: f32, y: f32) -> Option<usize> {
    CARD.contains(x, y).then_some(0)
}

pub fn draw(
    entry: &Entry,
    p: &mut tiny_skia::Pixmap,
    text: &mut Text,
    t: &Theme,
    s: f32,
    opacity: f32,
) {
    let (fg, dim) = (t.text().alpha(opacity), t.dim().alpha(opacity));
    let card = CARD.scale(s);
    draw::rounded(p, card, CORNER * s, fg.alpha(0.05));
    draw::outline(p, card, CORNER * s, s, fg.alpha(0.12));
    let (question, answer) = entry.name.split_once(" = ").unwrap_or(("", &entry.name));
    let left = (CARD.x + MARGIN) * s;
    text.draw_clipped(p, question, left, 78.0 * s, 12.0 * s, dim, card);
    let room = (CARD.w - 2.0 * MARGIN) * s;
    let size = 28.0 * s;
    let size = size * (room / text.width(answer, size)).min(1.0);
    text.draw_clipped(p, answer, left, 115.0 * s, size, fg, card);
    let baseline = (SIZE.1 as f32 - 15.0) * s;
    let note: String = entry.detail.chars().take(42).collect();
    text.draw(p, &note, 26.0 * s, baseline, 10.0 * s, dim);
    let keys = "Enter copy · Ctrl+O actions";
    let right = (SIZE.0 as f32 - 26.0) * s - text.width(keys, 10.0 * s);
    text.draw(p, keys, right, baseline, 10.0 * s, dim);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::{Model, Page};
    use std::sync::Arc;

    #[test]
    fn only_amounts_with_a_wanted_unit_reach_the_search_service() {
        for query in ["29.18 euro to dkk", "5 m IN cm", "€5 to kr"] {
            assert!(possible(query), "{query}");
        }
        for query in ["", "firefox", "5 m", "5 m to", "how to draw", "photoshop 5"] {
            assert!(!possible(query), "{query}");
        }
    }

    #[test]
    fn the_last_answer_stays_visible_but_is_never_copied_for_a_newer_text() {
        let mut model = Model::new(Page::Apps, 1, &Theme::default());
        let list = model.size();
        let copy = ["search-activate", "convert", "500 cm", "copy", "5 m to cm"].map(str::to_owned);
        model.entries = Arc::new(vec![Entry {
            name: "5 m = 500 cm".into(),
            action_provider: "convert".into(),
            command: copy.to_vec(),
            ..Default::default()
        }]);
        model.remote = true;
        model.conversion = answer(&model.entries).cloned();
        model.filter();
        assert_eq!(model.size(), SIZE);
        assert_eq!(model.hit(100.0, 90.0, SIZE.0 as f32), Some(0));
        assert_eq!(model.hit(100.0, 20.0, SIZE.0 as f32), None);
        assert_eq!(model.command().unwrap(), copy);

        // The next key brings back the applications until the answer arrives.
        model.entries = Arc::new(vec![Entry {
            name: "5 m to cm application".into(),
            command: vec!["launch".into()],
            ..Default::default()
        }]);
        model.filter();
        assert_eq!(model.size(), SIZE);
        assert_eq!(model.command(), None);
        model.conversion = None;
        assert_eq!(model.size(), list);
        assert_eq!(model.command().unwrap(), ["launch"]);
    }
}
