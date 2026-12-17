mod view;
use crate::shell::Entry;
use clipboard_history::{Item, Payload};
use smithay_client_toolkit::seat::keyboard::Keysym;
use std::time::Duration;
pub use view::{Layout, draw, output_size};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Category {
    #[default]
    All,
    Images,
    Text,
}
#[derive(Clone, Debug)]
pub struct State {
    pub category: Category,
    pub searching: bool,
    pub preview: bool,
    pub size: (u32, u32),
    pub first: usize,
    pub scroll: usize,
    pub selected: Vec<String>,
    pub target: String,
    wrapped: std::cell::RefCell<view::WrappedPreview>,
}
impl Default for State {
    fn default() -> Self {
        Self {
            category: Category::All,
            searching: false,
            preview: false,
            size: (960, 540),
            first: 0,
            scroll: 0,
            selected: vec![],
            target: String::new(),
            wrapped: Default::default(),
        }
    }
}
impl State {
    pub fn layout(&self) -> Layout {
        Layout::new(self.size, self.preview)
    }
    pub fn reveal(&mut self, position: usize, total: usize) {
        let rows = self.layout().rows;
        self.first = self
            .first
            .min(position)
            .min(total.saturating_sub(rows))
            .max((position + 1).saturating_sub(rows));
    }
    pub fn toggle_preview(&mut self) {
        self.preview = !self.preview;
        self.searching = false;
        self.scroll = 0;
    }
    pub fn cycle(&mut self, backwards: bool) {
        self.category = match (self.category, backwards) {
            (Category::All, false) | (Category::Text, true) => Category::Images,
            (Category::Images, false) | (Category::All, true) => Category::Text,
            _ => Category::All,
        };
    }
    pub fn accepts(&self, entry: &Entry) -> bool {
        match self.category {
            Category::All => true,
            Category::Images => !entry.image.is_empty(),
            Category::Text => entry.image.is_empty(),
        }
    }
    pub fn toggle(&mut self, id: &str) {
        if let Some(index) = self.selected.iter().position(|selected| selected == id) {
            self.selected.remove(index);
        } else {
            self.selected.push(id.into());
        }
    }
    pub fn chosen(&self, entries: &[Entry], focused: Option<&Entry>) -> Vec<Item> {
        if self.selected.is_empty() {
            return focused
                .and_then(|entry| entry.clipboard.clone())
                .into_iter()
                .collect();
        }
        self.selected
            .iter()
            .filter_map(|id| {
                entries
                    .iter()
                    .find(|entry| &entry.id == id)?
                    .clipboard
                    .clone()
            })
            .collect()
    }
}

/// Preview characters that clipboard search matches; ranking reads them from
/// the item instead of storing a copy in the entry.
pub const SEARCH_CHARACTERS: usize = 20000;

pub fn bounded_preview(value: &str) -> &str {
    if value.len() <= SEARCH_CHARACTERS {
        return value;
    }
    let end = value
        .char_indices()
        .nth(SEARCH_CHARACTERS)
        .map_or(value.len(), |(offset, _)| offset);
    &value[..end]
}

pub fn entries(cancelled: impl Fn() -> bool) -> Result<Vec<Entry>, String> {
    clipboard_history::history_cancellable(&cancelled)
        .or_else(|error| {
            // A connected but slow service does not need starting again.
            let offline = error.downcast_ref::<std::io::Error>().is_some_and(|error| {
                matches!(
                    error.kind(),
                    std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused
                )
            });
            if !offline || cancelled() {
                return Err(error);
            }
            let _ = crate::process::output(
                std::process::Command::new("systemctl").args([
                    "--user",
                    "start",
                    "desktop-search.service",
                ]),
                Duration::from_secs(3),
                4096,
                &cancelled,
            );
            if cancelled() {
                return Err(error);
            }
            clipboard_history::history_cancellable(&cancelled)
        })
        .map(|items| {
            items
                .into_iter()
                .map(|item| {
                    let image = if item.image() {
                        item.preview.clone()
                    } else {
                        String::new()
                    };
                    let name = if image.is_empty() {
                        item.preview
                            .lines()
                            .next()
                            .filter(|line| !line.is_empty())
                            .unwrap_or(&item.text)
                            .chars()
                            .take(90)
                            .collect()
                    } else {
                        item.text.chars().take(90).collect()
                    };
                    Entry {
                        id: item.identifier.clone(),
                        name,
                        detail: item.subtext.clone(),
                        image,
                        clipboard: Some(item),
                        ..Default::default()
                    }
                })
                .collect()
        })
        .map_err(|_| "Clipboard history unavailable".into())
}

pub enum Action {
    Paste { items: Vec<Item>, target: String },
    Copy(Vec<Item>),
    Files(Vec<Item>),
    Pin(Item),
    Remove(Item),
}

pub enum Input {
    Unhandled,
    Changed,
    Close,
    Reload,
    Action(Action),
}

pub fn key(model: &mut crate::shell::Model, symbol: Keysym, ctrl: bool, shift: bool) -> Input {
    let focused = model
        .filtered
        .get(model.selected)
        .and_then(|&index| model.entries.get(index));
    let item = focused.and_then(|entry| entry.clipboard.as_ref());
    match symbol {
        Keysym::Escape if model.clipboard.preview => model.clipboard.toggle_preview(),
        Keysym::Escape if model.clipboard.searching => model.clipboard.searching = false,
        Keysym::Escape => return Input::Close,
        Keysym::Return | Keysym::KP_Enter => {
            let items = model.clipboard.chosen(&model.entries, focused);
            if !items.is_empty() {
                return Input::Action(if ctrl && shift {
                    Action::Files(items)
                } else if ctrl {
                    Action::Copy(items)
                } else {
                    Action::Paste {
                        items,
                        target: model.clipboard.target.clone(),
                    }
                });
            }
        }
        Keysym::Tab | Keysym::ISO_Left_Tab if ctrl => {
            model
                .clipboard
                .cycle(shift || symbol == Keysym::ISO_Left_Tab);
            model.filter();
        }
        Keysym::Tab | Keysym::ISO_Left_Tab => return Input::Unhandled,
        Keysym::Down | Keysym::Right => model.navigate(1),
        Keysym::Up | Keysym::Left => model.navigate(-1),
        Keysym::j | Keysym::l if ctrl || !model.clipboard.searching => {
            model.clipboard.searching = false;
            model.navigate(1);
        }
        Keysym::k | Keysym::h if ctrl || !model.clipboard.searching => {
            model.clipboard.searching = false;
            model.navigate(-1);
        }
        Keysym::d | Keysym::D if ctrl => model.navigate(model.half_page()),
        Keysym::u | Keysym::U if ctrl => model.navigate(-model.half_page()),
        Keysym::space if ctrl => model.clipboard.toggle_preview(),
        Keysym::space if !model.clipboard.searching => {
            if let Some(item) = item {
                model.clipboard.toggle(&item.identifier);
            }
        }
        Keysym::a | Keysym::A if ctrl => {
            model.clipboard.searching = false;
            if shift {
                model.clipboard.selected.clear();
            } else {
                model.clipboard.selected = model
                    .filtered
                    .iter()
                    .map(|&index| model.entries[index].id.clone())
                    .collect();
            }
        }
        Keysym::p if ctrl => {
            if let Some(item) = item {
                return Input::Action(Action::Pin(item.clone()));
            }
        }
        Keysym::p if !model.clipboard.searching => model.clipboard.toggle_preview(),
        Keysym::Delete if !model.clipboard.searching => {
            if let Some(item) = item {
                return Input::Action(Action::Remove(item.clone()));
            }
        }
        Keysym::i if ctrl => {
            model.clipboard.category = Category::Images;
            model.filter();
        }
        Keysym::t if ctrl => {
            model.clipboard.category = Category::Text;
            model.filter();
        }
        Keysym::r if ctrl => return Input::Reload,
        Keysym::slash | Keysym::i if !model.clipboard.searching => model.clipboard.searching = true,
        _ if !model.clipboard.searching && !matches!(symbol, Keysym::Home | Keysym::End) => {
            return Input::Changed;
        }
        _ => return Input::Unhandled,
    }
    Input::Changed
}
pub fn execute(action: Action) -> Result<Option<Vec<Entry>>, String> {
    let run = || -> anyhow::Result<Option<Vec<Entry>>> {
        match action {
            Action::Paste { items, target } => {
                let payloads = clipboard_history::prepare_batch(&items)?;
                clipboard_history::paste_batch(
                    &mut clipboard_history::Hyprland,
                    &target,
                    &payloads,
                    Duration::from_millis(800),
                )?;
            }
            Action::Copy(items) => {
                let payload = if items.len() == 1 {
                    items[0].payload()?
                } else if items.iter().all(Item::image) {
                    clipboard_history::export_files(&items)?
                } else {
                    let payloads = clipboard_history::prepare_batch(&items)?;
                    anyhow::ensure!(
                        payloads
                            .iter()
                            .all(|payload| payload.mime.starts_with("text/plain")),
                        "Copy images separately or use Paste for a mixed selection"
                    );
                    Payload {
                        mime: "text/plain;charset=utf-8".into(),
                        bytes: payloads
                            .iter()
                            .map(|p| String::from_utf8_lossy(&p.bytes))
                            .collect::<Vec<_>>()
                            .join("\n")
                            .into_bytes(),
                    }
                };
                clipboard_history::copy(&payload)?;
            }
            Action::Files(items) => {
                clipboard_history::copy(&clipboard_history::export_files(&items)?)?
            }
            Action::Pin(item) => {
                clipboard_history::activate(&item, if item.pinned() { "unpin" } else { "pin" })?;
                std::thread::sleep(Duration::from_millis(40));
                return entries(|| false).map(Some).map_err(anyhow::Error::msg);
            }
            Action::Remove(item) => {
                anyhow::ensure!(!item.pinned(), "Unpin this item before removing it");
                clipboard_history::activate(&item, "remove")?;
                std::thread::sleep(Duration::from_millis(40));
                return entries(|| false).map(Some).map_err(anyhow::Error::msg);
            }
        }
        Ok(None)
    };
    run().map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        shell::{Model, Page},
        theme::Theme,
    };

    fn model() -> Model {
        let mut model = Model::new(Page::Clipboard, 1, &Theme::default());
        model.entries = std::sync::Arc::new(
            (0..12)
                .map(|index| Entry {
                    id: index.to_string(),
                    name: format!("Text {index}"),
                    clipboard: Some(Item {
                        identifier: index.to_string(),
                        preview: format!("Text {index}"),
                        ..Default::default()
                    }),
                    ..Default::default()
                })
                .collect(),
        );
        model.clipboard.target = "0x123".into();
        model.filter();
        model
    }

    #[test]
    fn list_navigation_preserves_ordered_selection_and_original_paste_target() {
        let mut model = model();
        key(&mut model, Keysym::Escape, false, false);
        model.navigate(3);
        key(&mut model, Keysym::Down, false, false);
        key(&mut model, Keysym::space, false, false);
        key(&mut model, Keysym::Left, false, false);
        key(&mut model, Keysym::space, false, false);
        assert_eq!(model.clipboard.selected, ["4", "3"]);
        let Input::Action(Action::Paste { items, target }) =
            key(&mut model, Keysym::Return, false, false)
        else {
            panic!("Expected batch paste")
        };
        assert_eq!(
            items
                .iter()
                .map(|item| item.identifier.as_str())
                .collect::<Vec<_>>(),
            ["4", "3"]
        );
        assert_eq!(target, "0x123");
        assert!(matches!(
            key(&mut model, Keysym::Return, true, false),
            Input::Action(Action::Copy(_))
        ));
        assert!(matches!(
            key(&mut model, Keysym::Return, true, true),
            Input::Action(Action::Files(_))
        ));
    }

    #[test]
    fn control_navigation_leaves_search_and_moves_one_entry() {
        let mut model = model();
        model.selected = 5;
        for (symbol, selected) in [
            (Keysym::j, 6),
            (Keysym::k, 5),
            (Keysym::h, 4),
            (Keysym::l, 5),
        ] {
            model.clipboard.searching = true;
            assert!(matches!(
                key(&mut model, symbol, false, false),
                Input::Unhandled
            ));
            assert!(model.clipboard.searching);
            key(&mut model, symbol, true, false);
            assert_eq!(model.selected, selected);
            assert!(!model.clipboard.searching);
        }
        assert_eq!(model.clipboard.target, "0x123");
    }

    #[test]
    fn image_requests_follow_the_viewport_and_the_focused_item() {
        use crate::shell::ImageKind;
        let mut model = model();
        for entry in model.entries_mut() {
            entry.image = entry.id.clone();
        }
        let rows = model.clipboard.layout().rows;
        model.navigate(8);
        let requests = model.visible_images();
        assert_eq!(requests.len(), rows);
        assert_eq!(requests[0], ("8".into(), ImageKind::Clipboard));
        assert_eq!(requests.iter().filter(|(path, _)| path == "8").count(), 1);
        model.clipboard.toggle_preview();
        assert_eq!(model.visible_images(), [("8".into(), ImageKind::Clipboard)]);
        model.navigate(1);
        assert_eq!(model.visible_images(), [("9".into(), ImageKind::Clipboard)]);
        model.clipboard.category = Category::Text;
        model.filter();
        assert!(model.visible_images().is_empty());
        assert_eq!(model.clipboard.first, 0);
    }

    #[test]
    fn categories_and_preview_stay_inside_the_clipboard_panel() {
        let mut model = model();
        for searching in [true, false] {
            model.clipboard.searching = searching;
            for (symbol, shift) in [(Keysym::Tab, false), (Keysym::ISO_Left_Tab, true)] {
                assert!(matches!(
                    key(&mut model, symbol, false, shift),
                    Input::Unhandled
                ));
                assert_eq!(model.clipboard.category, Category::All);
            }
            key(&mut model, Keysym::Tab, true, false);
            assert_eq!(model.clipboard.category, Category::Images);
            key(&mut model, Keysym::Tab, true, true);
            assert_eq!(model.clipboard.category, Category::All);
            key(&mut model, Keysym::ISO_Left_Tab, true, true);
            assert_eq!(model.clipboard.category, Category::Text);
            key(&mut model, Keysym::Tab, true, false);
            assert_eq!(model.clipboard.category, Category::All);
            assert_eq!(model.clipboard.searching, searching);
        }
        key(&mut model, Keysym::i, true, false);
        assert_eq!(model.clipboard.category, Category::Images);
        assert!(model.filtered.is_empty());
        key(&mut model, Keysym::Tab, true, false);
        assert_eq!(model.filtered.len(), 12);
        key(&mut model, Keysym::space, true, false);
        assert!(model.clipboard.preview && !model.clipboard.searching);
        assert!(matches!(
            key(&mut model, Keysym::Escape, false, false),
            Input::Changed
        ));
        assert!(!model.clipboard.preview);
        assert!(matches!(
            key(&mut model, Keysym::Escape, false, false),
            Input::Close
        ));
        model.navigate(8);
        let layout = model.clipboard.layout();
        assert_eq!(model.clipboard.first, 9 - layout.rows);
        assert_eq!(model.hit(25.0, 100.0, 960.0), Some(model.clipboard.first));
        assert_eq!(model.hit(660.0, 100.0, 960.0), None);
        let first = model.clipboard.first;
        model.navigate(-2);
        assert_eq!(model.clipboard.first, first);
        model.clipboard.toggle_preview();
        assert_eq!(model.hit(25.0, 100.0, 960.0), None);
    }
}
