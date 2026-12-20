//! Flash-style jump labels: Alt+S labels the visible rows, typing a label selects one.
use super::*;

pub(super) struct Jump {
    labels: Vec<String>,
    prefix: String,
}

pub(super) enum Outcome {
    /// The key belonged to the jump, which is still open or was cancelled.
    Handled,
    /// The key completed a label for this viewport row.
    Row(usize),
    /// The key is not a jump key; handle it normally.
    Ignored,
}

pub(super) fn toggles(key: &KeyEvent) -> bool {
    key.modifiers.contains(KeyModifiers::ALT) && matches!(key.code, KeyCode::Char('s' | 'S'))
}

/// Route a key through an optional jump. `visible` is the number of labelled rows.
pub(super) fn key(jump: &mut Option<Jump>, key: &KeyEvent, visible: usize) -> Outcome {
    if toggles(key) {
        *jump = match jump {
            Some(_) => None,
            None => Some(Jump {
                labels: labels(visible),
                prefix: String::new(),
            }),
        };
        return Outcome::Handled;
    }
    let Some(open) = jump else {
        return Outcome::Ignored;
    };
    match key.code {
        KeyCode::Esc => *jump = None,
        KeyCode::Backspace => {
            open.prefix.pop();
        }
        KeyCode::Char(c) => {
            open.prefix.extend(c.to_uppercase());
            if let Some(row) = open.labels.iter().position(|label| label == &open.prefix) {
                *jump = None;
                return Outcome::Row(row);
            }
            if !open
                .labels
                .iter()
                .any(|label| label.starts_with(&open.prefix))
            {
                *jump = None;
            }
        }
        _ => {}
    }
    Outcome::Handled
}

impl Jump {
    pub fn covers(&self, visible: usize) -> bool {
        self.labels.len() == visible
    }

    /// The row's label padded with one space, blank once the prefix rules it out.
    pub fn span(&self, row: usize, palette: Palette) -> Span<'static> {
        let label = &self.labels[row];
        Span::styled(
            if label.starts_with(&self.prefix) {
                format!("{label} ")
            } else {
                " ".repeat(label.width() + 1)
            },
            Style::default()
                .fg(palette.accent)
                .add_modifier(Modifier::BOLD),
        )
    }

    pub fn width(&self, row: usize) -> usize {
        self.labels[row].width() + 1
    }
}

pub(super) fn labels(count: usize) -> Vec<String> {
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
