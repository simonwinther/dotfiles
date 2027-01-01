//! Searchable providers share one surface, focus owner and animated geometry.
mod images;
use crate::{
    anim::Spring,
    draw,
    editor::{Field, LineEdit},
    layout::Rect,
    modules::{Data, Update},
    text::Text,
    theme::{Color, Theme},
};
use serde::Deserialize;
use smithay_client_toolkit::reexports::calloop::channel::Sender;
use std::{
    collections::HashMap,
    process::Command,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

/// Confirms an audio action with a short footer message.
#[derive(Clone, Debug)]
pub struct Notice {
    pub message: String,
    pub warning: bool,
    pub shown: Instant,
}
impl Notice {
    pub const LIFETIME: Duration = Duration::from_millis(2500);
    pub fn expired(&self) -> bool {
        self.shown.elapsed() >= Self::LIFETIME
    }
    /// Delay until the message should disappear.
    pub fn next_frame(&self) -> Option<Duration> {
        Self::LIFETIME.checked_sub(self.shown.elapsed())
    }
}

const MUTED_SPEAKER_ICON: &str = "\u{f026}";
const MUTED_MICROPHONE_ICON: &str = "\u{f131}";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Apps,
    Themes,
    Wallpapers,
    Clipboard,
    Styles,
    Controls,
    Menu,
    Keybindings,
    Notifications,
    Audio,
    Bluetooth,
    Reminder,
    Wifi,
    Projects,
    Search,
    Picker,
}
impl Page {
    pub const ALL: [Self; 6] = [
        Self::Apps,
        Self::Themes,
        Self::Wallpapers,
        Self::Clipboard,
        Self::Controls,
        Self::Styles,
    ];
    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "apps" => Self::Apps,
            "themes" => Self::Themes,
            "wallpapers" => Self::Wallpapers,
            "clipboard" => Self::Clipboard,
            "styles" => Self::Styles,
            "controls" => Self::Controls,
            "keybindings" => Self::Keybindings,
            "notifications" => Self::Notifications,
            "audio" => Self::Audio,
            "bluetooth" => Self::Bluetooth,
            "reminder" => Self::Reminder,
            "wifi" => Self::Wifi,
            "projects" => Self::Projects,
            _ => return None,
        })
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Apps => "Apps",
            Self::Themes => "Themes",
            Self::Wallpapers => "Wallpapers",
            Self::Clipboard => "Clipboard",
            Self::Styles => "Bar style",
            Self::Controls => "Controls",
            Self::Menu => "Menu",
            Self::Keybindings => "Keybindings",
            Self::Notifications => "Notifications",
            Self::Audio => "Audio",
            Self::Bluetooth => "Bluetooth",
            Self::Reminder => "Reminder",
            Self::Wifi => "Wi-Fi",
            Self::Projects => "Projects",
            Self::Search => "Search",
            Self::Picker => "Select",
        }
    }
    fn provider(self) -> &'static str {
        match self {
            Self::Apps => "apps",
            Self::Themes => "themes",
            Self::Wallpapers => "wallpapers",
            Self::Clipboard => "clipboard",
            Self::Controls => "controls",
            Self::Keybindings => "keybindings",
            Self::Notifications => "notifications",
            Self::Audio => "audio",
            Self::Bluetooth => "bluetooth",
            Self::Wifi => "wifi",
            Self::Projects => "projects",
            _ => "",
        }
    }
    pub fn has_list_search(self) -> bool {
        matches!(
            self,
            Self::Menu
                | Self::Controls
                | Self::Themes
                | Self::Wallpapers
                | Self::Styles
                | Self::Keybindings
                | Self::Notifications
                | Self::Audio
                | Self::Bluetooth
                | Self::Wifi
                | Self::Projects
                | Self::Picker
        )
    }
    pub fn gallery(self) -> bool {
        matches!(self, Self::Themes | Self::Wallpapers | Self::Styles)
    }
}

#[derive(Clone, Debug, Default, Deserialize, serde::Serialize, PartialEq)]
#[serde(default)]
pub struct Entry {
    pub id: String,
    pub name: String,
    pub detail: String,
    pub keywords: String,
    pub image: String,
    pub icon: String,
    pub colors: Vec<String>,
    pub selected: bool,
    pub command: Vec<String>,
    #[serde(skip_serializing)]
    pub clipboard: Option<clipboard_history::Item>,
    pub category: String,
    pub level: Option<u32>,
    pub muted: bool,
    pub actions: Vec<String>,
    pub action_provider: String,
}
#[derive(Clone, Debug)]
pub struct Model {
    pub page: Page,
    pub provider: String,
    pub generation: u64,
    pub entries: Arc<Vec<Entry>>,
    pub query: LineEdit,
    pub search_focused: bool,
    pub title: String,
    pub filtered: Vec<usize>,
    pub selected: usize,
    pub loading: bool,
    pub error: String,
    pub images: Images,
    pub requested: Vec<ImageKey>,
    pub images_pending: bool,
    pub cursor: Spring,
    pub clipboard: crate::clipboard::State,
    pub section: usize,
    pub refreshing: bool,
    pub media_visible: bool,
    pub remote: bool,
    pub revision: u64,
    pub picker: Option<Arc<crate::picker::Request>>,
    pub clear_after_action: Option<String>,
    pub notice: Option<Notice>,
    pub graph: crate::plot::State,
    /// The last conversion, which stays until the next answer.
    pub conversion: Option<Entry>,
}
impl Model {
    pub fn new(page: Page, generation: u64, theme: &Theme) -> Self {
        let entries = match page {
            Page::Styles => [
                (
                    "native-clean",
                    "Clean",
                    "Floating pills · full desktop status",
                ),
                (
                    "native-motion",
                    "Motion",
                    "One notch · everything within reach",
                ),
            ]
            .into_iter()
            .map(|(id, name, detail)| Entry {
                id: id.into(),
                name: name.into(),
                detail: detail.into(),
                selected: theme.style == id,
                command: vec!["bar".into(), "set".into(), id.into()],
                ..Default::default()
            })
            .collect(),
            Page::Controls => [
                (
                    "󰍜",
                    "Applications",
                    "Search installed apps",
                    "panel",
                    "apps",
                ),
                ("󰏘", "Themes", "Choose a desktop palette", "panel", "themes"),
                (
                    "󰸉",
                    "Wallpapers",
                    "Browse this theme's backgrounds",
                    "panel",
                    "wallpapers",
                ),
                (
                    "",
                    "Sound",
                    "Output and microphone levels",
                    "panel",
                    "audio",
                ),
                ("󰃭", "Calendar", "Date and month view", "panel", "calendar"),
                (
                    "󰁹",
                    "Battery",
                    "Charge, power draw and time remaining",
                    "panel",
                    "battery",
                ),
                (
                    "󰍛",
                    "System",
                    "CPU, memory, storage and weather",
                    "panel",
                    "system",
                ),
                (
                    "󰕮",
                    "Bar style",
                    "Switch between Clean and Motion",
                    "panel",
                    "styles",
                ),
                (
                    "󰂯",
                    "Bluetooth",
                    "Manage connected devices",
                    "panel",
                    "bluetooth",
                ),
                (
                    "󰖩",
                    "Network",
                    "Connection and signal strength",
                    "panel",
                    "network",
                ),
                (
                    "󰒓",
                    "Desktop settings",
                    "Appearance, input and setup",
                    "menu",
                    "setup",
                ),
                (
                    "󰐥",
                    "Power",
                    "Lock, sleep and session actions",
                    "menu",
                    "system",
                ),
                (
                    "",
                    "Clipboard",
                    "History, images and ordered paste",
                    "panel",
                    "clipboard",
                ),
            ]
            .into_iter()
            .map(|(icon, name, detail, command, arg)| Entry {
                id: name.into(),
                name: name.into(),
                icon: icon.into(),
                detail: detail.into(),
                command: vec![command.into(), arg.into()],
                ..Default::default()
            })
            .collect(),
            Page::Reminder => vec![Entry {
                id: "reminder".into(),
                name: "Set reminder".into(),
                detail: "Type minutes and a message above · e.g. 15 Take a break".into(),
                icon: "󰀠".into(),
                ..Default::default()
            }],
            _ => vec![],
        };
        let loading = !matches!(page, Page::Styles | Page::Controls | Page::Reminder);
        let mut model = Self {
            page,
            provider: page.provider().into(),
            generation,
            entries: Arc::new(entries),
            query: LineEdit::default(),
            search_focused: !page.has_list_search(),
            title: page.name().into(),
            filtered: vec![],
            selected: 0,
            loading,
            error: String::new(),
            images: HashMap::new(),
            requested: vec![],
            images_pending: false,
            cursor: Spring::new(0.0, 23.0, 0.86),
            clipboard: crate::clipboard::State::default(),
            section: 0,
            refreshing: false,
            media_visible: false,
            remote: false,
            revision: 0,
            picker: None,
            clear_after_action: None,
            notice: None,
            graph: Default::default(),
            conversion: None,
        };
        model.filter();
        model.select_current();
        model
    }
    /// What the search service is asked for.
    fn request(&self) -> crate::search::Request {
        crate::search::Request::launcher(
            self.provider.strip_prefix("search/").unwrap_or("apps"),
            &self.query,
        )
    }
    /// Whether formulas are typed, which the launcher answers with a graph.
    pub fn plots(&self) -> bool {
        matches!(self.page, Page::Apps | Page::Search) && self.request().providers == ["plot"]
    }
    pub fn size(&self) -> (u32, u32) {
        if self.plots() {
            return crate::plot::SIZE;
        }
        if self.conversion.is_some() {
            return crate::convert::SIZE;
        }
        match self.page {
            Page::Apps => (480, 336),
            Page::Search => (560, 336),
            Page::Picker if self.input_only() => (480, 140),
            Page::Picker => (560, 336),
            Page::Menu => (480, 336),
            Page::Keybindings | Page::Notifications => (560, 336),
            Page::Audio => (600, 366),
            Page::Bluetooth | Page::Wifi | Page::Projects => (560, 336),
            Page::Reminder => (480, 150),
            Page::Controls => (560, if self.media_visible { 360 } else { 296 }),
            Page::Themes => (680, 184),
            Page::Wallpapers => (760, 210),
            Page::Clipboard => self.clipboard.size,
            Page::Styles => (600, 210),
        }
    }
    pub fn entries_mut(&mut self) -> &mut Vec<Entry> {
        Arc::make_mut(&mut self.entries)
    }
    pub fn sync_media(&mut self, data: &Data) {
        self.media_visible =
            self.page == Page::Controls && crate::now_playing::visible(&data.media);
    }
    pub fn media_rect(&self) -> Option<Rect> {
        self.media_visible
            .then_some(Rect::new(20.0, 268.0, 512.0, 56.0))
    }
    pub fn select_current(&mut self) {
        self.selected = self
            .filtered
            .iter()
            .position(|&index| self.entries[index].selected)
            .unwrap_or(0);
        self.cursor.snap(self.selected as f32);
    }
    pub fn large_clipboard_query(&self) -> bool {
        self.page == Page::Clipboard
            && !self.query.is_empty()
            && (self.entries.len() > 100
                || self
                    .entries
                    .iter()
                    .filter_map(|entry| entry.clipboard.as_ref())
                    .map(|item| item.preview.len())
                    .sum::<usize>()
                    > 256 * 1024)
    }
    pub fn filter(&mut self) {
        if !self.remote
            && !self.query.is_empty()
            && self.entries.len() > 100
            && !matches!(self.page, Page::Audio | Page::Clipboard)
        {
            self.filtered.clear();
            self.selected = 0;
            self.cursor.snap(0.0);
            return;
        }
        let accepts = |entry: &Entry| {
            if self.provider == "menu/main" && self.query.is_empty() && entry.category == "launcher"
            {
                return false;
            }
            if self.page == Page::Clipboard && !self.clipboard.accepts(entry) {
                return false;
            }
            if self.page == Page::Audio
                && entry.category
                    != [
                        "playback",
                        "recording",
                        "outputs",
                        "inputs",
                        "configuration",
                    ][self.section]
            {
                return false;
            }
            true
        };
        self.filtered = if !self.remote && !self.query.is_empty() && self.page != Page::Reminder {
            crate::search::rank_matching(&self.entries, &self.query, accepts, || false)
        } else {
            self.entries
                .iter()
                .enumerate()
                .filter_map(|(i, entry)| accepts(entry).then_some(i))
                .collect()
        };
        self.selected = 0;
        self.cursor.snap(0.0);
        if self.page == Page::Clipboard {
            self.clipboard.first = 0;
            self.clipboard.scroll = 0;
        }
    }
    pub fn navigate(&mut self, amount: i32) {
        let before = self.selected;
        self.selected = (self.selected as i32 + amount)
            .clamp(0, self.filtered.len().saturating_sub(1) as i32)
            as usize;
        if self.page == Page::Clipboard && before != self.selected {
            self.clipboard.scroll = 0;
            self.clipboard.reveal(self.selected, self.filtered.len());
        }
        if self.page.gallery() {
            self.cursor.target = self.selected as f32;
        } else {
            self.cursor.snap(self.selected as f32);
        }
    }
    pub fn half_page(&self) -> i32 {
        match self.page {
            Page::Controls => 8,
            Page::Clipboard => (self.clipboard.layout().rows / 2).max(1) as i32,
            page if page.gallery() => 2,
            _ => 3,
        }
    }
    pub fn command(&self) -> Option<Vec<String>> {
        if let Some(request) = &self.picker {
            return if request.options.input_only {
                Some(vec!["picker-choose".into(), self.query.to_string()])
            } else {
                self.filtered
                    .get(self.selected)
                    .map(|&index| vec!["picker-choose".into(), self.entries[index].name.clone()])
            };
        }
        if self.page == Page::Reminder {
            let (minutes, message) = self.query.trim().split_once(char::is_whitespace)?;
            let minutes = minutes
                .parse::<u32>()
                .ok()
                .filter(|value| *value > 0 && *value <= 525600)?;
            if message.trim().is_empty() {
                return None;
            }
            return Some(vec![
                "reminder".into(),
                minutes.to_string(),
                message.trim().into(),
            ]);
        }
        if self.plots() {
            // The answer to the last key may still be on its way.
            let query = self.request().query;
            return Some(
                ["search-activate", "plot", &query, "open", &query]
                    .map(str::to_owned)
                    .into(),
            );
        }
        if self.conversion.is_some() && crate::convert::answer(&self.entries).is_none() {
            // The answer on screen belongs to an earlier text.
            return None;
        }
        self.filtered
            .get(self.selected)
            .map(|&i| self.entries[i].command.clone())
    }
    /// Applies an audio row action locally so the row changes before the
    /// sound server round trip, and announces what happened.
    pub fn show_audio_feedback(&mut self, index: usize, switches_default: bool) {
        let Some(entry) = self.entries.get(index) else {
            return;
        };
        let category = entry.category.clone();
        let name = entry.name.clone();
        let (message, warning) =
            if switches_default {
                for item in self
                    .entries_mut()
                    .iter_mut()
                    .filter(|item| item.category == category)
                {
                    item.selected = false;
                }
                self.entries_mut()[index].selected = true;
                let kind = if category == "outputs" {
                    "Output"
                } else {
                    "Input"
                };
                (format!("{kind} switched to {name}"), false)
            } else if category == "configuration" {
                let card = entry.command.get(3).cloned();
                for item in self.entries_mut().iter_mut().filter(|item| {
                    item.category == category && item.command.get(3) == card.as_ref()
                }) {
                    item.selected = false;
                }
                self.entries_mut()[index].selected = true;
                (format!("Profile set to {name}"), false)
            } else if entry.level.is_some() {
                let entry = &mut self.entries_mut()[index];
                entry.muted = !entry.muted;
                if let Some(target) = entry.command.get_mut(4) {
                    *target = (!entry.muted).to_string();
                }
                if entry.muted {
                    (format!("Muted {name}"), true)
                } else {
                    (format!("Unmuted {name}"), false)
                }
            } else {
                return;
            };
        self.notice = Some(Notice {
            message,
            warning,
            shown: Instant::now(),
        });
    }
    pub fn finish_query_action(&mut self, success: bool) {
        if let Some(submitted) = self.clear_after_action.take()
            && success
            && *self.query == submitted
        {
            self.query.clear();
        }
    }
    /// Graphs stay until the next one is ready, unlike other images.
    pub fn keep_graph(&mut self) {
        let mut images = self.images.iter();
        if let Some((_, graph)) = images.find(|((_, kind), _)| *kind == ImageKind::Graph) {
            self.graph.picture = Some(graph.clone());
        }
    }
    pub fn visible_images(&self) -> Vec<ImageKey> {
        if self.plots() {
            let entry = self.entries.first();
            return entry
                .filter(|entry| entry.action_provider == "plot" && !entry.image.is_empty())
                .map(|entry| (entry.image.clone(), ImageKind::Graph))
                .into_iter()
                .collect();
        }
        if self.page == Page::Clipboard {
            // The focused row and its preview share one unpadded image.
            let mut images = Vec::new();
            let mut add = |index: usize| {
                let image = &self.entries[index].image;
                if !image.is_empty() {
                    images.push((image.clone(), ImageKind::Clipboard));
                }
            };
            let focused = self.filtered.get(self.selected);
            if let Some(&index) = focused {
                add(index);
            }
            if !self.clipboard.preview {
                for index in self
                    .filtered
                    .iter()
                    .skip(self.clipboard.first)
                    .take(self.clipboard.layout().rows)
                {
                    if Some(index) != focused {
                        add(*index);
                    }
                }
            }
            return images;
        }
        let start = self
            .selected
            .saturating_sub(if self.page.gallery() { 3 } else { 5 });
        let mut images: Vec<_> = self
            .filtered
            .iter()
            .enumerate()
            .skip(start)
            .take(9)
            .filter_map(|(position, &index)| {
                let path = &self.entries[index].image;
                (!path.is_empty()).then(|| {
                    (
                        position.abs_diff(self.selected),
                        path.clone(),
                        match self.page {
                            Page::Wallpapers => ImageKind::Wallpaper,
                            _ => ImageKind::Icon,
                        },
                    )
                })
            })
            .collect();
        images.sort_by_key(|(distance, _, _)| *distance);
        images
            .into_iter()
            .map(|(_, path, wallpaper)| (path, wallpaper))
            .collect()
    }
    pub fn hit(&self, x: f32, y: f32, width: f32) -> Option<usize> {
        if self.plots() {
            crate::plot::hit(x, y)
        } else if self.conversion.is_some() {
            crate::convert::hit(x, y)
        } else if self.page == Page::Clipboard {
            self.clipboard
                .layout()
                .hit(x, y)
                .map(|row| row + self.clipboard.first)
                .filter(|&index| index < self.filtered.len())
        } else if self.page.gallery() {
            if !(60.0..self.size().1 as f32 - 38.0).contains(&y) {
                return None;
            }
            let step = if self.page == Page::Styles {
                250.0
            } else {
                180.0
            };
            let index = if self.page == Page::Styles {
                ((x - (width - 484.0) / 2.0) / 250.0).floor() as i32
            } else {
                ((x - width / 2.0) / step + self.cursor.value + 0.5).floor() as i32
            };
            (index >= 0 && (index as usize) < self.filtered.len()).then_some(index as usize)
        } else if self.page == Page::Controls {
            if !(20.0..width - 20.0).contains(&x) || !(62.0..266.0).contains(&y) {
                return None;
            }
            let start = (self.selected / 4).saturating_sub(2) * 4;
            let index = start
                + ((y - 62.0) / 68.0) as usize * 4
                + ((x - 20.0) / ((width - 40.0) / 4.0)) as usize;
            (index < self.filtered.len()).then_some(index)
        } else {
            let top = if self.page == Page::Audio { 90.0 } else { 60.0 };
            if !(top..top + 252.0).contains(&y) {
                return None;
            }
            let index = ((y - top) / 42.0) as usize + self.selected.saturating_sub(5);
            (index < self.filtered.len()).then_some(index)
        }
    }
    pub fn input_only(&self) -> bool {
        self.picker
            .as_ref()
            .is_some_and(|request| request.options.input_only)
    }
    pub fn editing(&self) -> bool {
        if self.page == Page::Clipboard {
            self.clipboard.searching
        } else {
            self.search_focused
        }
    }
    pub fn search_field(&self, width: f32) -> Field {
        let right = if self.input_only() {
            width - 24.0
        } else {
            Self::tabs_left(width) - 20.0
        };
        Field {
            clip: Rect::new(50.0, 10.0, right - 50.0, 36.0),
            baseline: 34.0,
            size: if self.page == Page::Clipboard {
                15.0
            } else {
                13.0
            },
            secret: false,
        }
    }
    fn tabs_left(width: f32) -> f32 {
        width - 16.0 - Page::ALL.len() as f32 * 28.0
    }
    pub fn tab(x: f32, y: f32, width: f32) -> Option<Page> {
        let left = Self::tabs_left(width);
        if !(14.0..44.0).contains(&y) || !(left..width - 16.0).contains(&x) {
            return None;
        }
        Page::ALL.get(((x - left) / 28.0).floor() as usize).copied()
    }
    pub fn draw(
        &self,
        p: &mut tiny_skia::Pixmap,
        text: &mut Text,
        data: &Data,
        t: &Theme,
        s: f32,
        opacity: f32,
    ) {
        let (width, height) = self.size();
        let (w, h) = (width as f32, height as f32);
        let fg = t.text().alpha(opacity);
        let dim = if self.page == Page::Clipboard {
            fg.alpha(0.84)
        } else {
            t.dim().alpha(opacity)
        };
        let tile_widths: Vec<_> = if self.page == Page::Controls {
            self.entries
                .iter()
                .map(|entry| {
                    let icon = if entry.icon.is_empty() {
                        "󰒓"
                    } else {
                        &entry.icon
                    };
                    let name: String = entry.name.chars().take(16).collect();
                    (
                        text.width(icon, 21.0 * s) / s,
                        text.width(&name, 10.0 * s) / s,
                    )
                })
                .collect()
        } else {
            vec![]
        };
        let audio_name_widths: HashMap<usize, f32> = if self.page == Page::Audio {
            self.filtered
                .iter()
                .map(|&index| {
                    let entry = &self.entries[index];
                    let limit = if entry.level.is_some() { 30 } else { 48 };
                    let name: String = entry.name.chars().take(limit).collect();
                    (index, text.width(&name, 12.0 * s) / s)
                })
                .collect()
        } else {
            HashMap::new()
        };
        let notice = self
            .notice
            .as_ref()
            .filter(|notice| self.page == Page::Audio && !notice.expired());
        if self.page == Page::Clipboard && self.clipboard.searching {
            draw::rounded(
                p,
                Rect::new(16.0, 11.0, w - 212.0, 34.0).scale(s),
                9.0 * s,
                t.accent().alpha(0.12),
            );
        }
        let plots = self.plots();
        let clip = Rect::new(20.0, 8.0, w - 40.0, h - 16.0).scale(s);
        text.draw_clipped(p, "", 26.0 * s, 34.0 * s, 13.0 * s, dim, clip);
        let field = self.search_field(w);
        let caret = self.editing().then(|| t.blue().alpha(opacity));
        if self.query.is_empty() {
            let placeholder = match self.page {
                Page::Reminder => "Minutes and message…".into(),
                Page::Picker => format!("{}…", self.title),
                Page::Controls if !self.search_focused => {
                    crate::modules::clock::format("%a, %d %b")
                }
                _ if plots => "Functions, vectors or matrices…".into(),
                _ => format!("Search {}…", self.title.to_lowercase()),
            };
            let padding = if caret.is_some() { 4.0 } else { 0.0 };
            text.draw_clipped(
                p,
                &placeholder,
                (field.clip.x + padding) * s,
                field.baseline * s,
                field.size * s,
                dim,
                field.clip.scale(s),
            );
        }
        field.draw(&self.query, p, text, s, fg, caret);
        let mut line =
            |p: &mut tiny_skia::Pixmap, value: &str, x: f32, y: f32, size: f32, color: Color| {
                text.draw_clipped(p, value, x * s, y * s, size * s, color, clip)
            };
        if self.input_only() {
            return;
        }
        if self.page == Page::Audio {
            for (i, label) in ["Playback", "Recording", "Outputs", "Inputs", "Profiles"]
                .iter()
                .enumerate()
            {
                let x = 24.0 + i as f32 * 110.0;
                if self.section == i {
                    draw::rounded(
                        p,
                        Rect::new(x - 4.0, 53.0, 102.0, 26.0).scale(s),
                        7.0 * s,
                        fg.alpha(0.1),
                    );
                }
                line(
                    p,
                    label,
                    x,
                    70.0,
                    10.0,
                    if self.section == i { fg } else { dim },
                );
            }
        }
        for (i, page) in Page::ALL.iter().enumerate() {
            let x = Self::tabs_left(w) + i as f32 * 28.0;
            if *page == self.page {
                draw::rounded(
                    p,
                    Rect::new(x, 14.0, 26.0, 28.0).scale(s),
                    9.0 * s,
                    t.accent().alpha(0.16 * opacity),
                );
            }
            let icon = match page {
                Page::Apps => "󰀻",
                Page::Themes => "󰏘",
                Page::Wallpapers => "󰸉",
                Page::Clipboard => "",
                Page::Controls => "󰒓",
                _ => "󰕮",
            };
            line(
                p,
                icon,
                x + 6.0,
                33.0,
                13.0,
                if *page == self.page { fg } else { dim },
            );
        }
        if self.page == Page::Clipboard {
            crate::clipboard::draw(self, p, text, t, s, opacity);
            return;
        }
        if plots {
            crate::plot::draw(self, p, text, t, s, opacity);
            return;
        }
        if let Some(entry) = &self.conversion {
            crate::convert::draw(entry, p, text, t, s, opacity);
            return;
        }
        if self.loading {
            line(p, "Loading…", 26.0, 98.0, 13.0, dim);
        } else if self.filtered.is_empty() {
            line(
                p,
                if self.error.is_empty() {
                    "No matches"
                } else {
                    &self.error
                },
                26.0,
                98.0,
                13.0,
                dim,
            );
        }
        if self.page.gallery() {
            let card_width = if self.page == Page::Styles {
                234.0
            } else {
                164.0
            };
            let step = card_width + 16.0;
            let card_height = if self.page == Page::Themes {
                86.0
            } else {
                110.0
            };
            for (position, &index) in self.filtered.iter().enumerate() {
                let x = if self.page == Page::Styles {
                    (w - 484.0) / 2.0 + position as f32 * step
                } else {
                    w / 2.0 + (position as f32 - self.cursor.value) * step - card_width / 2.0
                };
                if x + card_width < 18.0 || x > w - 18.0 {
                    continue;
                }
                let entry = &self.entries[index];
                let selected = position == self.selected;
                let card = Rect::new(x, 60.0, card_width, card_height).scale(s);
                draw::rounded(
                    p,
                    card,
                    13.0 * s,
                    fg.alpha(if selected { 0.14 } else { 0.06 }),
                );
                if selected {
                    draw::outline(p, card, 13.0 * s, 1.5 * s, t.accent().alpha(opacity));
                }
                if self.page == Page::Wallpapers {
                    if let Some(image) = self
                        .images
                        .get(&(entry.image.clone(), ImageKind::Wallpaper))
                    {
                        let transform = tiny_skia::Transform::from_scale(
                            (card_width - 4.0) * s / image.width() as f32,
                            82.0 * s / image.height() as f32,
                        )
                        .post_translate((x + 2.0) * s, 62.0 * s);
                        p.draw_pixmap(
                            0,
                            0,
                            image.as_ref().as_ref(),
                            &tiny_skia::PixmapPaint {
                                opacity,
                                ..Default::default()
                            },
                            transform,
                            None,
                        );
                    } else {
                        line(p, "󰸉", x + card_width / 2.0 - 12.0, 115.0, 24.0, dim);
                    }
                } else if self.page == Page::Themes {
                    for (i, color) in entry.colors.iter().take(6).enumerate() {
                        draw::rounded(
                            p,
                            Rect::new(x + 21.0 + i as f32 * 21.0, 86.0, 13.0, 13.0).scale(s),
                            6.5 * s,
                            Color::parse(color).unwrap_or(t.accent()).alpha(opacity),
                        );
                    }
                } else {
                    let preview = Rect::new(x + 15.0, 76.0, card_width - 30.0, 56.0).scale(s);
                    draw::rounded(p, preview, 7.0 * s, fg.alpha(0.07));
                    if entry.id == "native-motion" {
                        draw::rounded(
                            p,
                            Rect::new(x + 69.0, 76.0, 96.0, 17.0).scale(s),
                            7.0 * s,
                            fg.alpha(0.65),
                        );
                    } else {
                        for (dx, cw) in [(23.0, 45.0), (84.0, 64.0), (164.0, 45.0)] {
                            draw::rounded(
                                p,
                                Rect::new(x + dx, 82.0, cw, 12.0).scale(s),
                                6.0 * s,
                                fg.alpha(0.50),
                            );
                        }
                    }
                }
                let name: String = entry
                    .name
                    .chars()
                    .take(if self.page == Page::Styles { 26 } else { 19 })
                    .collect();
                line(p, &name, x + 14.0, 60.0 + card_height - 13.0, 11.0, fg);
                if entry.selected {
                    line(
                        p,
                        "●",
                        x + card_width - 17.0,
                        82.0,
                        8.0,
                        t.accent().alpha(opacity),
                    );
                }
            }
        } else if self.page == Page::Controls {
            let start = (self.selected / 4).saturating_sub(2) * 4;
            let step = (w - 40.0) / 4.0;
            for (position, &index) in self.filtered.iter().enumerate().skip(start).take(12) {
                let entry = &self.entries[index];
                let x = 20.0 + ((position - start) % 4) as f32 * step;
                let y = 62.0 + ((position - start) / 4) as f32 * 68.0;
                let selected = position == self.selected;
                draw::rounded(
                    p,
                    Rect::new(x, y, step - 8.0, 60.0).scale(s),
                    11.0 * s,
                    if selected {
                        t.accent().alpha(0.19 * opacity)
                    } else {
                        fg.alpha(0.045)
                    },
                );
                let icon = if entry.icon.is_empty() {
                    "󰒓"
                } else {
                    &entry.icon
                };
                let (icon_width, name_width) = tile_widths[index];
                line(
                    p,
                    icon,
                    x + (step - 8.0 - icon_width) / 2.0,
                    y + 28.0,
                    21.0,
                    if selected {
                        t.accent().alpha(opacity)
                    } else {
                        fg
                    },
                );
                let name: String = entry.name.chars().take(16).collect();
                line(
                    p,
                    &name,
                    x + (step - 8.0 - name_width) / 2.0,
                    y + 48.0,
                    10.0,
                    if selected { fg } else { dim },
                );
            }
        } else {
            let start = self.selected.saturating_sub(5);
            for (position, &index) in self.filtered.iter().enumerate().skip(start).take(6) {
                let entry = &self.entries[index];
                let y = (if self.page == Page::Audio { 90.0 } else { 60.0 })
                    + (position - start) as f32 * 42.0;
                if position == self.selected {
                    draw::rounded(
                        p,
                        Rect::new(18.0, y, w - 36.0, 40.0).scale(s),
                        10.0 * s,
                        fg.alpha(0.13),
                    );
                    draw::rounded(
                        p,
                        Rect::new(19.0, y + 11.0, 2.0, 18.0).scale(s),
                        s,
                        t.accent().alpha(opacity),
                    );
                }
                let audio_device = entry.category == "outputs" || entry.category == "inputs";
                let is_default = audio_device && entry.selected;
                let is_active_profile = entry.category == "configuration" && entry.selected;
                let is_muted = entry.level.is_some() && entry.muted;
                let tile = fg.alpha(0.07);
                let icon_color = if is_muted {
                    t.red().alpha(opacity)
                } else if is_default || is_active_profile {
                    t.accent().alpha(opacity)
                } else {
                    dim
                };
                draw::rounded(
                    p,
                    Rect::new(28.0, y + 5.0, 30.0, 30.0).scale(s),
                    8.0 * s,
                    tile,
                );
                if self.page == Page::Audio && (is_muted || audio_device || is_active_profile) {
                    let icon = if is_muted {
                        muted_icon(&entry.category)
                    } else if entry.icon.is_empty() {
                        entry_icon(entry)
                    } else {
                        &entry.icon
                    };
                    line(p, icon, 36.0, y + 25.0, 13.0, icon_color);
                } else if let Some(image) = self.images.get(&(entry.image.clone(), ImageKind::Icon))
                {
                    let transform = tiny_skia::Transform::from_scale(
                        23.0 * s / image.width() as f32,
                        23.0 * s / image.height() as f32,
                    )
                    .post_translate(31.5 * s, (y + 8.5) * s);
                    p.draw_pixmap(
                        0,
                        0,
                        image.as_ref().as_ref(),
                        &tiny_skia::PixmapPaint {
                            opacity,
                            ..Default::default()
                        },
                        transform,
                        None,
                    );
                } else {
                    line(
                        p,
                        if entry.icon.is_empty() {
                            if self.page == Page::Menu {
                                entry
                                    .name
                                    .split_once("  ")
                                    .map(|(icon, _)| icon)
                                    .unwrap_or("󰀻")
                            } else {
                                "󰀻"
                            }
                        } else {
                            &entry.icon
                        },
                        36.0,
                        y + 25.0,
                        13.0,
                        dim,
                    );
                }
                let display = if self.page == Page::Menu {
                    entry
                        .name
                        .split_once("  ")
                        .map(|(_, name)| name)
                        .unwrap_or(&entry.name)
                } else {
                    &entry.name
                };
                let name: String = display.chars().take(48).collect();
                let detail: String = entry.detail.chars().take(58).collect();
                if entry.level.is_none() {
                    line(p, &name, 71.0, y + 17.0, 12.0, fg);
                }
                if self.page == Page::Audio {
                    let mut tag_x =
                        71.0 + audio_name_widths.get(&index).copied().unwrap_or_default() + 8.0;
                    let tags = [
                        (is_default, "default", t.accent()),
                        (is_active_profile, "active", t.accent()),
                        (is_muted, "muted", t.red()),
                    ];
                    for (_, label, tone) in tags.into_iter().filter(|(shown, ..)| *shown) {
                        line(p, label, tag_x, y + 17.0, 10.0, tone.alpha(opacity));
                        tag_x += label.len() as f32 * 6.5 + 8.0;
                    }
                }
                if let Some(level) = entry.level {
                    line(
                        p,
                        &name.chars().take(30).collect::<String>(),
                        71.0,
                        y + 17.0,
                        12.0,
                        if is_muted { dim } else { fg },
                    );
                    line(
                        p,
                        match (audio_device, is_muted, is_default) {
                            (false, true, _) => "Enter unmute · ←/→ level",
                            (false, false, _) => "Enter mute · ←/→ level",
                            (true, true, true) => "Enter unmute",
                            (true, false, true) => "Enter mute",
                            (true, true, false) => "Enter unmute · Ctrl+Enter set default",
                            (true, false, false) => "Enter mute · Ctrl+Enter set default",
                        },
                        71.0,
                        y + 32.0,
                        9.0,
                        dim,
                    );
                    let x = w - 178.0;
                    draw::rounded(
                        p,
                        Rect::new(x, y + 23.0, 112.0, 4.0).scale(s),
                        2.0 * s,
                        fg.alpha(0.15),
                    );
                    draw::rounded(
                        p,
                        Rect::new(x, y + 23.0, 112.0 * level.min(100) as f32 / 100.0, 4.0).scale(s),
                        2.0 * s,
                        if is_muted {
                            t.red().alpha(0.45 * opacity)
                        } else {
                            t.accent().alpha(opacity)
                        },
                    );
                    if is_muted {
                        line(p, "Muted", w - 62.0, y + 28.0, 10.0, t.red().alpha(opacity));
                    } else {
                        line(p, &format!("{level}%"), w - 58.0, y + 28.0, 10.0, dim);
                    }
                } else {
                    line(p, &detail, 71.0, y + 32.0, 10.0, dim);
                }
            }
        }
        if self.page == Page::Controls {
            let cpu = data.cpu.first().copied().unwrap_or(0.0);
            let memory = data
                .memory
                .as_ref()
                .map(|m| format!("{:.1}/{:.0}G", m.used, m.total))
                .unwrap_or_default();
            let storage = data
                .disk
                .as_ref()
                .map(|disk| {
                    format!(
                        "{:.0}/{:.0}G",
                        disk.total * disk.used_percent / 100.0,
                        disk.total
                    )
                })
                .unwrap_or_else(|| "—".into());
            line(
                p,
                &format!("CPU {cpu:.0}%   Memory {memory}   Storage {storage}"),
                26.0,
                h - 18.0,
                10.0,
                dim,
            );
        }
        if let Some(notice) = notice {
            let tone = if notice.warning { t.red() } else { t.accent() };
            let message: String = notice
                .message
                .chars()
                .take(((w - 120.0) / 7.0) as usize)
                .collect();
            line(p, &message, 26.0, h - 18.0, 10.0, tone.alpha(opacity));
        } else if !self.error.is_empty() && !self.filtered.is_empty() && self.page != Page::Controls
        {
            let error: String = self
                .error
                .chars()
                .take(((w - 120.0) / 7.0) as usize)
                .collect();
            line(p, &error, 26.0, h - 18.0, 10.0, dim);
        }
        line(
            p,
            &format!(
                "{}/{}",
                if self.filtered.is_empty() {
                    0
                } else {
                    self.selected + 1
                },
                self.filtered.len()
            ),
            w - 72.0,
            h - 18.0,
            10.0,
            dim,
        );
        if let Some(rect) = self.media_rect() {
            crate::now_playing::draw(p, text, &data.media, rect, fg, s);
        }
    }
}

fn microphone_category(category: &str) -> bool {
    category == "inputs" || category == "recording"
}
fn muted_icon(category: &str) -> &'static str {
    if microphone_category(category) {
        MUTED_MICROPHONE_ICON
    } else {
        MUTED_SPEAKER_ICON
    }
}
fn entry_icon(entry: &Entry) -> &'static str {
    if microphone_category(&entry.category) {
        "\u{f130}"
    } else {
        "\u{f028}"
    }
}

pub enum Reply {
    Catalog(u64, Result<Arc<Vec<Entry>>, String>),
    Search(u64, u64, Result<Vec<Entry>, String>),
    Filtered(u64, u64, Vec<usize>),
    Images(u64, Vec<ImageKey>, Images, bool),
    ClipboardAction(u64, Result<Option<Vec<Entry>>, String>),
    NativeAction(u64, Result<(), String>),
}
pub type ImageKey = (String, ImageKind);
pub type Images = HashMap<ImageKey, Arc<tiny_skia::Pixmap>>;
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum ImageKind {
    Icon,
    Wallpaper,
    Clipboard,
    Graph,
}
enum Job {
    Load(u64, String),
    Clear(u64),
}
fn run_native_actions(
    receiver: mpsc::Receiver<(u64, Vec<String>)>,
    mut execute: impl FnMut(u64, Vec<String>) -> bool,
) {
    crate::action_queue::run(
        receiver,
        |(id, previous), (next_id, newer)| {
            id == next_id
                && previous.len() == 4
                && newer.len() == 4
                && previous[0] == "audio"
                && previous[1].ends_with("-volume")
                && previous[..3] == newer[..3]
        },
        |(id, arguments)| execute(id, arguments),
    );
}

pub struct Service {
    applications: crate::applications::Catalog,
    search: crate::search::Service,
    jobs: mpsc::Sender<Job>,
    generation: Arc<AtomicU64>,
    image_loader: images::Loader,
    actions: mpsc::Sender<(u64, crate::clipboard::Action)>,
    native_actions: mpsc::Sender<(u64, Vec<String>)>,
    device_actions: mpsc::Sender<(u64, Vec<String>)>,
}
impl Service {
    pub fn native_action(&self, arguments: Vec<String>, id: u64) {
        // Pairing can wait for a user prompt for two minutes. Keep it and
        // its idle/disconnect barrier separate from unrelated controls.
        let queue = match arguments.first().map(String::as_str) {
            Some("wifi" | "bluetooth" | "idle") => &self.device_actions,
            _ => &self.native_actions,
        };
        let _ = queue.send((id, arguments));
    }
    pub fn refresh(&self, model: &mut Model) {
        if model.page == Page::Search || (model.page == Page::Apps && !model.query.is_empty()) {
            self.query(model);
            return;
        }
        let _ = self
            .jobs
            .send(Job::Load(model.generation, model.provider.clone()));
    }
    pub fn start(sender: Sender<Update>) -> Self {
        let applications = crate::applications::Catalog::start(sender.clone());
        let (jobs, receiver) = mpsc::channel();
        let generation = Arc::new(AtomicU64::new(0));
        let search = crate::search::Service::start(sender.clone(), generation.clone());
        let current = generation.clone();
        let image_loader = images::Loader::start(sender.clone());
        let action_queue = |name: &str| {
            let (tx, native_jobs) = mpsc::channel::<(u64, Vec<String>)>();
            let native_sender = sender.clone();
            std::thread::Builder::new()
                .name(name.into())
                .spawn(move || {
                    let mut desktop = crate::desktop::Service::new(native_sender.clone());
                    run_native_actions(native_jobs, |id, arguments| {
                        let result = if arguments
                            .first()
                            .is_some_and(|value| value == "search-activate")
                        {
                            crate::search::activate(&arguments[1..])
                        } else {
                            desktop.execute(&arguments)
                        };
                        if arguments == ["idle"] {
                            return true;
                        }
                        if result.is_ok()
                            && arguments
                                .get(1)
                                .is_some_and(|operation| operation.ends_with("-volume"))
                        {
                            return true;
                        }
                        native_sender
                            .send(Update::Shell(Reply::NativeAction(id, result)))
                            .is_ok()
                    });
                })
                .expect("desktop action worker");
            tx
        };
        let native_actions = action_queue("bar-desktop-actions");
        let device_actions = action_queue("bar-device-actions");
        let (actions, action_jobs) = mpsc::channel();
        let action_sender = sender.clone();
        std::thread::Builder::new()
            .name("bar-clipboard-actions".into())
            .spawn(move || {
                while let Ok((id, action)) = action_jobs.recv() {
                    let result = crate::clipboard::execute(action);
                    if action_sender
                        .send(Update::Shell(Reply::ClipboardAction(id, result)))
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .expect("clipboard action worker");
        std::thread::Builder::new()
            .name("bar-catalog".into())
            .spawn(move || {
                while let Ok(job) = receiver.recv() {
                    match job {
                        Job::Load(id, provider) if id == current.load(Ordering::Relaxed) => {
                            let result: Result<Vec<Entry>, String> = if provider == "clipboard" {
                                crate::clipboard::entries(|| id != current.load(Ordering::Relaxed))
                            } else if let Some(result) = crate::desktop::load(&provider, || {
                                id != current.load(Ordering::Relaxed)
                            }) {
                                result
                            } else {
                                crate::process::output(
                                    Command::new("desktopctl").args(["bar", "catalog", &provider]),
                                    std::time::Duration::from_secs(8),
                                    8 * 1024 * 1024,
                                    || id != current.load(Ordering::Relaxed),
                                )
                                .map_err(|error| error.to_string())
                                .and_then(|output| {
                                    if !output.status.success() {
                                        return Err("Catalog unavailable".into());
                                    }
                                    serde_json::from_slice(&output.stdout)
                                        .map_err(|error| error.to_string())
                                })
                            };
                            let _ = sender
                                .send(Update::Shell(Reply::Catalog(id, result.map(Arc::new))));
                        }
                        Job::Clear(id) if id == current.load(Ordering::Relaxed) => {
                            crate::desktop::release_connections();
                        }
                        _ => {}
                    }
                }
            })
            .expect("catalog worker");
        Self {
            applications,
            search,
            jobs,
            generation,
            image_loader,
            actions,
            native_actions,
            device_actions,
        }
    }
    pub fn load(&self, page: Page) -> u64 {
        self.provider(page.provider())
    }
    pub fn provider(&self, provider: &str) -> u64 {
        self.image_loader.clear();
        let id = self.generation.fetch_add(1, Ordering::Relaxed) + 1;
        self.search.cancel();
        if provider == "apps" {
            self.applications.request(id);
        } else if !provider.is_empty()
            && !provider.starts_with("search/")
            && !provider.starts_with("actions/")
        {
            let _ = self.jobs.send(Job::Load(id, provider.into()));
        }
        id
    }
    pub fn populate(&self, model: &mut Model) {
        if model.page == Page::Apps
            && let Some(entries) = self.applications.cached()
        {
            model.entries = entries;
            model.loading = false;
            model.refreshing = true;
            model.filter();
            model.select_current();
            self.images(model);
        }
    }
    pub fn cancel(&self) {
        self.search.cancel();
        self.native_action(vec!["idle".into()], 0);
        self.image_loader.clear();
        let id = self.generation.fetch_add(1, Ordering::Relaxed) + 1;
        let _ = self.jobs.send(Job::Clear(id));
    }
    pub fn cancel_filter(&self) -> u64 {
        self.search.cancel()
    }
    pub fn query(&self, model: &mut Model) {
        if model.page != Page::Apps && model.page != Page::Search {
            if model.query.is_empty() {
                model.revision = self.search.cancel();
                if !model.entries.is_empty() {
                    model.loading = false;
                }
            } else if model.large_clipboard_query()
                || (model.entries.len() > 100
                    && !matches!(model.page, Page::Audio | Page::Clipboard))
            {
                model.filtered.clear();
                model.selected = 0;
                model.clipboard.first = 0;
                model.clipboard.scroll = 0;
                model.loading = true;
                model.revision =
                    self.search
                        .filter(model.generation, &model.query, &model.entries, false);
            }
            return;
        }
        model
            .conversion
            .take_if(|_| !crate::convert::possible(&model.query));
        if model.plots() {
            let mut request = model.request();
            request.mode.clone_from(&model.graph.look);
            // The last graph and its note stay until the next answer.
            match model.entries_mut().first_mut() {
                Some(entry) if entry.action_provider == "plot" => {
                    entry.id.clone_from(&request.query);
                    entry.name.clone_from(&request.query);
                }
                _ => {
                    model.entries = Default::default();
                    model.filter();
                }
            }
            model.error.clear();
            model.revision = self.search.request(model.generation, request);
            return;
        }
        model.remote = false;
        model.error.clear();
        let catalog = (model.page == Page::Apps)
            .then(|| self.applications.cached())
            .flatten();
        if model.page == Page::Apps {
            if let Some(entries) = &catalog {
                model.entries = entries.clone();
            }
            model.filter();
            if model.query.is_empty() {
                model.revision = self.search.cancel();
                model.loading = false;
                return;
            }
        } else {
            model.entries = Default::default();
            model.filter();
        }
        let request = model.request();
        if model.page == Page::Apps && request.providers == ["desktopapplications", "websearch"] {
            model.loading = model.filtered.is_empty();
            if catalog.is_some() {
                model.revision =
                    self.search
                        .filter(model.generation, &model.query, &model.entries, true);
            }
            return;
        }
        if model.page == Page::Apps && request.providers != ["desktopapplications", "websearch"] {
            model.entries = Default::default();
            model.filter();
        }
        model.loading = model.entries.is_empty();
        model.revision = self.search.request(model.generation, request);
    }
    pub fn resume(&self, model: &mut Model) {
        model.generation = self.provider(&model.provider);
        model.loading = model.entries.is_empty() && !model.provider.is_empty();
        model.refreshing = !model.loading;
        if model.page == Page::Search || (model.page == Page::Apps && !model.query.is_empty()) {
            self.query(model);
        }
    }
    pub fn clipboard_action(&self, action: crate::clipboard::Action) {
        let _ = self
            .actions
            .send((self.generation.load(Ordering::Relaxed), action));
    }
    pub fn images(&self, model: &mut Model) {
        self.image_loader.update(model);
    }
}

fn load_thumbnail(
    path: &str,
    kind: ImageKind,
    cancelled: impl Fn() -> bool,
) -> Result<tiny_skia::Pixmap, String> {
    let (mode, image) = match kind {
        ImageKind::Clipboard => (
            "preview",
            crate::thumbnail::clipboard::preview(path, &cancelled),
        ),
        _ => ("", crate::thumbnail::cached(path, "")),
    };
    if let Some(image) = image {
        return Ok(image);
    }
    let mut command = Command::new("desktopctl");
    command.args(["bar", "thumbnail", path]);
    if !mode.is_empty() {
        command.arg(mode);
    }
    let output = crate::process::output(
        &mut command,
        // Allow desktopctl to enforce its own 15 s wallpaper / 7 s preview deadline.
        Duration::from_secs(if kind == ImageKind::Wallpaper { 16 } else { 8 }),
        64 * 1024,
        cancelled,
    )
    .map_err(|error| error.to_string())?;
    if !output.status.success() {
        return Err(format!(
            "{}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
                .trim()
                .chars()
                .take(300)
                .collect::<String>()
        ));
    }
    crate::assets::png(String::from_utf8_lossy(&output.stdout).trim())
        .ok_or_else(|| "Invalid preview image".into())
}
fn load_icon(path: &str) -> Option<tiny_skia::Pixmap> {
    let bytes = crate::assets::read(path)?;
    if path.ends_with(".svg") {
        let tree = resvg::usvg::Tree::from_data(&bytes, &resvg::usvg::Options::default()).ok()?;
        let mut pixmap = tiny_skia::Pixmap::new(48, 48)?;
        let size = tree.size();
        resvg::render(
            &tree,
            tiny_skia::Transform::from_scale(48.0 / size.width(), 48.0 / size.height()),
            &mut pixmap.as_mut(),
        );
        Some(pixmap)
    } else {
        let source = crate::assets::decode_png(&bytes)?;
        let (w, h) = (source.width(), source.height());
        let mut icon = tiny_skia::Pixmap::new(48, 48)?;
        let scale = (48.0 / w as f32).min(48.0 / h as f32);
        icon.draw_pixmap(
            0,
            0,
            source.as_ref(),
            &tiny_skia::PixmapPaint::default(),
            tiny_skia::Transform::from_scale(scale, scale).post_translate(
                (48.0 - w as f32 * scale) / 2.0,
                (48.0 - h as f32 * scale) / 2.0,
            ),
            None,
        );
        Some(icon)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn completed_previews_are_reused_only_while_visible() {
        let (sender, receiver) = smithay_client_toolkit::reexports::calloop::channel::channel();
        let loader = images::Loader::start(sender);
        let mut model = Model::new(Page::Clipboard, 1, &Theme::default());
        let dir = tempfile::tempdir().unwrap();
        for i in 0..3 {
            let path = dir.path().join(format!("{i}.png"));
            tiny_skia::Pixmap::new(8, 4)
                .unwrap()
                .save_png(&path)
                .unwrap();
            model.entries_mut().push(Entry {
                image: path.to_str().unwrap().to_owned(),
                ..Default::default()
            });
        }
        model.filter();
        loader.update(&mut model);
        for n in 1..=3 {
            let Update::Shell(Reply::Images(_, _, images, done)) = receiver.recv().unwrap() else {
                panic!()
            };
            assert_eq!(images.len(), n);
            assert_eq!(done, n == 3);
            model.images = images;
        }
        let key = model.requested[1].clone();
        let image = model.images[&key].clone();
        model.navigate(1);
        model.clipboard.toggle_preview();
        loader.update(&mut model);
        assert_eq!(model.images.len(), 1);
        assert!(Arc::ptr_eq(&image, &model.images[&key]));
        assert!(!model.images_pending);
    }

    #[test]
    fn native_slider_bursts_coalesce_after_barriers_and_preserve_generations() {
        let (sender, receiver) = mpsc::channel();
        let action = |id, operation: &str, target: &str, value: &str| {
            (
                id,
                vec![
                    "audio".into(),
                    operation.into(),
                    target.into(),
                    value.into(),
                ],
            )
        };
        let first = action(1, "outputs-volume", "1:2", "10");
        let latest = action(1, "outputs-volume", "1:2", "20");
        let mute = action(1, "outputs-mute", "1:2", "true");
        let second = action(1, "inputs-volume", "2:1", "10");
        let second_latest = action(1, "inputs-volume", "2:1", "30");
        let next_generation = action(2, "inputs-volume", "2:1", "40");
        let next_latest = action(2, "inputs-volume", "2:1", "70");
        let radio_on = (
            2,
            vec!["wifi".into(), "/test".into(), "power".into(), "true".into()],
        );
        let radio_off = (
            2,
            vec![
                "wifi".into(),
                "/test".into(),
                "power".into(),
                "false".into(),
            ],
        );
        for item in [
            first,
            latest.clone(),
            mute.clone(),
            second,
            second_latest.clone(),
            next_generation,
            next_latest.clone(),
            radio_on.clone(),
            radio_off.clone(),
        ] {
            sender.send(item).unwrap();
        }
        drop(sender);
        let mut applied = vec![];
        run_native_actions(receiver, |id, args| {
            applied.push((id, args));
            true
        });
        assert_eq!(
            applied,
            [
                latest,
                mute,
                second_latest,
                next_latest,
                radio_on,
                radio_off
            ]
        );
    }
    #[test]
    fn action_acknowledgements_preserve_new_input_and_failed_submissions() {
        let mut model = Model::new(Page::Search, 1, &Theme::default());
        model.query = "submitted".into();
        model.clear_after_action = Some(model.query.to_string());
        model.query = "new input".into();
        model.finish_query_action(true);
        assert_eq!(&*model.query, "new input");
        model.clear_after_action = Some(model.query.to_string());
        model.finish_query_action(false);
        assert_eq!(&*model.query, "new input");
        model.clear_after_action = Some(model.query.to_string());
        model.finish_query_action(true);
        assert!(model.query.is_empty());
    }
    #[test]
    fn search_and_navigation_keep_actions_attached_to_entries() {
        let mut model = Model::new(Page::Controls, 1, &Theme::default());
        model.query = "wall".into();
        model.filter();
        model.navigate(9);
        assert_eq!(model.filtered.len(), 1);
        assert_eq!(
            model.command(),
            Some(vec!["panel".into(), "wallpapers".into()])
        );
        model.query = "no results".into();
        model.filter();
        model.navigate(-1);
        assert_eq!(model.command(), None);
    }
}
