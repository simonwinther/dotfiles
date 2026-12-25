//! What the ring offers, built from a snapshot of the desktop. Rendering and
//! navigation know nothing about displays, audio, Bluetooth or power.
mod nixos;
use super::{
    Action, DeviceKind, Snapshot,
    config::{Config, Custom},
    launch::{Launch, Window, typed},
};
use crate::{
    audio::{AudioAction, AudioState, Device},
    bluetooth::BluetoothAction,
    monitors::{
        self, DisplayState, Position,
        arrange::{self, Tile},
    },
    power::{PowerAction, Profile},
    vitals::{Battery, Flow, span},
};
pub use nixos::package;
use std::borrow::Cow;

/// A volume that scrolling adjusts: the default output or the default input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Channel {
    Output,
    Input,
}
impl Channel {
    pub const ALL: [Self; 2] = [Self::Output, Self::Input];
    pub fn input(self) -> bool {
        self == Self::Input
    }
    pub fn devices(self, audio: &AudioState) -> &[Device] {
        match self {
            Self::Output => &audio.outputs,
            Self::Input => &audio.inputs,
        }
    }
    pub fn current(self, audio: &AudioState) -> Option<&Device> {
        self.devices(audio).iter().find(|d| d.active)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Symbol {
    /// The screens as they stand on the desk, with the laptop's own panel marked.
    Screens {
        tiles: Vec<Tile>,
        laptop: Option<usize>,
    },
    /// A speaker or microphone that reflects its current level.
    Volume(Channel),
    Muted(Channel),
    Device(DeviceKind),
    Bluetooth,
    BluetoothOff,
    /// The NixOS logo, which turns while something is being built.
    Snowflake {
        turning: bool,
    },
    Number(u32),
    /// A built-in icon's name, a font's glyph or an SVG path.
    Icon(Cow<'static, str>),
}
const fn icon(name: &'static str) -> Symbol {
    Symbol::Icon(Cow::Borrowed(name))
}

/// What typing searches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// Every entry of the ring.
    Everything,
    /// Every package in nixpkgs.
    Packages,
}

#[derive(Debug, Clone)]
pub enum Choice {
    /// Explains something without offering an action.
    Nothing,
    Open(Menu),
    /// The display editor, which lives outside the ring.
    Arrange,
    Find(Scope),
    /// A program, which takes over from the ring.
    Launch {
        launch: Launch,
        confirm: bool,
    },
    Run {
        action: Action,
        /// Whether choosing it finishes the visit to the ring.
        close: bool,
        /// Whether it takes a second press, because it ends the session.
        confirm: bool,
    },
}

/// A share of something, drawn as an arc.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Meter {
    /// From 0 to 1.
    pub value: f64,
    pub alarming: bool,
}
impl Meter {
    fn percent(percent: u32) -> Self {
        Self {
            value: f64::from(percent.min(100)) / 100.0,
            alarming: false,
        }
    }
}

/// What the center says about a whole menu.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Summary {
    pub title: String,
    pub detail: String,
    pub meter: Option<Meter>,
}

#[derive(Debug, Clone, Default)]
pub struct Menu {
    pub id: String,
    pub label: String,
    /// One line of facts, shown above the ring.
    pub note: String,
    pub summary: Option<Summary>,
    /// The volume that scrolling adjusts anywhere in this menu.
    pub channel: Option<Channel>,
    pub entries: Vec<Entry>,
}

#[derive(Debug, Clone)]
pub struct Entry {
    pub id: String,
    pub label: String,
    /// The current state, shown inside the sector.
    pub status: String,
    /// What choosing the entry does, shown in the hub.
    pub detail: String,
    /// Replaces the menu's own note while the entry is selected.
    pub note: String,
    /// The full name, where the label relies on its surroundings.
    pub name: Option<String>,
    /// Other words to find it by.
    pub terms: String,
    pub symbol: Symbol,
    /// Drawn along the outer edge.
    pub meter: Option<Meter>,
    pub active: bool,
    pub enabled: bool,
    pub channel: Option<Channel>,
    pub choice: Choice,
}
impl Entry {
    pub fn new(id: &str, label: &str, symbol: Symbol, choice: Choice) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            status: String::new(),
            detail: String::new(),
            note: String::new(),
            name: None,
            terms: String::new(),
            symbol,
            meter: None,
            active: false,
            enabled: !matches!(choice, Choice::Nothing),
            channel: None,
            choice,
        }
    }
    /// An action that leaves the ring open.
    fn act(id: &str, label: &str, symbol: Symbol, action: Action) -> Self {
        let choice = Choice::Run {
            action,
            close: false,
            confirm: false,
        };
        Self::new(id, label, symbol, choice)
    }
    fn finish(id: &str, label: &str, symbol: Symbol, action: Action) -> Self {
        let choice = Choice::Run {
            action,
            close: true,
            confirm: false,
        };
        Self::new(id, label, symbol, choice)
    }
    /// A program that the ring makes way for.
    fn launch(id: &str, label: &str, symbol: Symbol, launch: Launch) -> Self {
        let note = format!("$ {}", typed(&launch.command));
        let choice = Choice::Launch {
            launch,
            confirm: false,
        };
        Self::new(id, label, symbol, choice).note(note)
    }
    fn status(mut self, status: impl Into<String>) -> Self {
        self.status = status.into();
        self
    }
    fn detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = detail.into();
        self
    }
    fn note(mut self, note: impl Into<String>) -> Self {
        self.note = note.into();
        self
    }
    fn terms(mut self, terms: &str) -> Self {
        self.terms = terms.into();
        self
    }
    /// The name outside its own menu.
    pub fn name(&self) -> &str {
        self.name.as_deref().unwrap_or(&self.label)
    }
    pub fn submenu(&self) -> Option<&Menu> {
        match &self.choice {
            Choice::Open(menu) => Some(menu),
            _ => None,
        }
    }
}

fn menu(id: &str, label: &str, entries: Vec<Entry>) -> Menu {
    Menu {
        id: id.into(),
        label: label.into(),
        entries,
        ..Default::default()
    }
}
fn branch(menu: Menu, symbol: Symbol) -> Entry {
    let (id, label) = (menu.id.clone(), menu.label.clone());
    Entry::new(&id, &label, symbol, Choice::Open(menu))
}

pub fn build(s: &Snapshot, config: &Config) -> Menu {
    let mut entries = vec![displays(&s.displays)];
    entries.extend(Channel::ALL.map(|channel| audio(&s.audio, channel)));
    entries.push(bluetooth(s));
    entries.extend(nixos::entry(&s.nix, &config.nix));
    if s.power.available || s.power.error.is_some() {
        entries.push(system(s));
    }
    entries.extend(config.entries.iter().map(|entry| custom(entry, "custom")));
    let mut facts = vec![s.vitals.host.clone()];
    if !s.nix.release.is_empty() {
        facts.push(format!("NixOS {}", s.nix.release));
    }
    if !s.vitals.kernel.is_empty() {
        facts.push(format!("Linux {}", s.vitals.kernel));
        facts.push(format!("up {}", span(s.vitals.uptime)));
    }
    Menu {
        note: join(facts),
        channel: Some(Channel::Output),
        ..menu("root", "Desktop", entries)
    }
}
fn join(facts: Vec<String>) -> String {
    let facts: Vec<_> = facts.into_iter().filter(|fact| !fact.is_empty()).collect();
    facts.join("  ·  ")
}

/// Entries that no menu lists, but that a search finds.
pub fn hidden(s: &Snapshot) -> Vec<Entry> {
    let fetch = Launch::new(&["fastfetch"], Window::Hold);
    let symbol = Symbol::Snowflake { turning: true };
    let boast = Entry::launch("btw", "I use NixOS, btw", symbol, fetch);
    let nixos = s.nix.current().is_some();
    nixos.then(|| boast.terms("arch")).into_iter().collect()
}

/// An entry that the configuration declares.
fn custom(entry: &Custom, parent: &str) -> Entry {
    let id = format!("{parent}/{}", entry.label);
    let symbol = |default: &'static str| match entry.icon.as_str() {
        "" => icon(default),
        icon => Symbol::Icon(Cow::Owned(icon.into())),
    };
    if !entry.entries.is_empty() {
        let entries = entry.entries.iter().map(|e| custom(e, &id)).collect();
        return branch(menu(&id, &entry.label, entries), symbol("more")).detail(&entry.detail);
    }
    let window = match (entry.terminal, entry.hold) {
        (_, true) => Window::Hold,
        (true, false) => Window::Terminal,
        (false, false) => Window::None,
    };
    let launch = Launch::new(&entry.command, window);
    let default = if window == Window::None {
        "play"
    } else {
        "terminal"
    };
    let mut result = Entry::launch(&id, &entry.label, symbol(default), launch.clone());
    result.choice = Choice::Launch {
        launch,
        confirm: entry.confirm,
    };
    result.detail(&entry.detail)
}

fn screens(displays: &DisplayState, position: Option<Position>) -> Symbol {
    let active: Vec<_> = displays.monitors.iter().filter(|m| !m.disabled).collect();
    let laptop = active.iter().position(|m| m.internal());
    let mut tiles: Vec<_> = active
        .iter()
        .filter_map(|m| arrange::tile(&monitors::current_rule(m)).ok())
        .collect();
    if let (Some(position), Some(i)) = (position, laptop)
        && let Ok(rules) = monitors::laptop_plan(&displays.monitors, position, active[i].scale)
    {
        for (tile, monitor) in tiles.iter_mut().zip(&active) {
            if let Some(rule) = rules.iter().find(|r| r.output == monitor.name) {
                (tile.x, tile.y) = (rule.x, rule.y);
            }
        }
    }
    Symbol::Screens { tiles, laptop }
}

fn displays(s: &DisplayState) -> Entry {
    let mut entries = vec![];
    if s.can_arrange() {
        let mut editor = Entry::new("arrange", "Arrange", screens(s, None), Choice::Arrange)
            .detail("Drag screens to match your desk");
        editor.active = s.custom;
        entries.push(editor);
    }
    if s.switchable {
        // Clockwise from the top, so each preset sits where it puts the laptop.
        for (position, label, detail) in [
            (Position::Right, "Right", "Laptop to the right"),
            (Position::Below, "Below", "Laptop below"),
            (Position::Left, "Left", "Laptop to the left"),
        ] {
            let action = Action::Layout { position };
            let mut entry = Entry::finish(label, label, screens(s, Some(position)), action);
            entry.detail = detail.into();
            entry.active = s.position == Some(position);
            entries.push(entry);
        }
    }
    if entries.is_empty() {
        entries.extend(s.monitors.iter().map(|m| {
            let mut entry = Entry::new(
                &m.name,
                if m.internal() { "Laptop" } else { &m.model },
                Symbol::Device(DeviceKind::Display),
                Choice::Nothing,
            )
            .status(format!("{} × {}", m.width, m.height))
            .detail(format!("{:.0} Hz · {}×", m.refresh, m.scale));
            entry.active = !m.disabled;
            entry
        }));
    }
    if let Some(error) = &s.diagnostic {
        let notice = Entry::new("display-error", "Problem", icon("notice"), Choice::Nothing);
        entries.push(notice.detail(error));
    }
    let status = match s.monitors.iter().filter(|m| !m.disabled).count() {
        1 => "1 screen".into(),
        n => format!("{n} screens"),
    };
    let editor_only = matches!(&entries[..], [only] if matches!(only.choice, Choice::Arrange));
    let modes = s.monitors.iter().filter(|m| !m.disabled).map(|m| {
        let (name, width, height, rate) = (&m.name, m.width, m.height, m.refresh);
        format!("{name} {width}×{height}@{rate:.0}")
    });
    let entry = if editor_only {
        Entry::new("displays", "Displays", screens(s, None), Choice::Arrange)
    } else {
        let menu = Menu {
            note: join(modes.collect()),
            ..menu("displays", "Displays", entries)
        };
        branch(menu, screens(s, None))
    };
    entry
        .status(status)
        .detail("Arrange your screens")
        .terms("screens monitors layout")
}

fn audio(s: &AudioState, channel: Channel) -> Entry {
    let input = channel.input();
    let (id, label) = match channel {
        Channel::Output => ("audio-output", "Sound"),
        Channel::Input => ("audio-input", "Microphone"),
    };
    let current = channel.current(s);
    let muted = current.is_some_and(|d| d.muted);
    let adjustable = current.map(|_| channel);
    let mut entries: Vec<_> = channel
        .devices(s)
        .iter()
        .map(|d| {
            let label = if d.short_label.is_empty() {
                &d.label
            } else {
                &d.short_label
            };
            let action = AudioAction::Select {
                input,
                name: d.name.clone(),
            };
            let symbol = Symbol::Device(d.kind);
            let mut entry = Entry::finish(&d.identity, label, symbol, Action::Audio { action });
            (entry.status, entry.detail) = if !d.available {
                ("Unplugged".into(), "Nothing is plugged in".into())
            } else if d.active {
                ("In use".into(), String::new())
            } else {
                (String::new(), "Switch to this".into())
            };
            entry.active = d.active;
            entry.enabled = d.available;
            if d.label != *label {
                entry.note.clone_from(&d.label);
            }
            entry
        })
        .collect();
    if current.is_some() {
        let action = Action::Audio {
            action: AudioAction::Mute { input },
        };
        let label = if muted { "Unmute" } else { "Mute" };
        let mut mute = Entry::act("mute", label, Symbol::Muted(channel), action);
        mute.active = muted;
        entries.push(mute);
    }
    if entries.is_empty() {
        let reason = s.error.as_deref().unwrap_or("Nothing is connected");
        let none = Entry::new("no-devices", "No devices", icon("notice"), Choice::Nothing);
        entries.push(none.detail(reason));
    }
    for entry in &mut entries {
        entry.channel = adjustable;
    }
    let status = match current {
        Some(d) if d.muted => "Muted",
        Some(d) if d.short_label.is_empty() => &d.label,
        Some(d) => &d.short_label,
        None => "Unavailable",
    };
    let menu = Menu {
        // The short name is on the sector already.
        note: current
            .map(|d| d.label.clone())
            .filter(|full| full != status)
            .unwrap_or_default(),
        channel: adjustable,
        ..menu(id, label, entries)
    };
    let mut entry = branch(menu, Symbol::Volume(channel)).status(status);
    entry.channel = adjustable;
    entry.terms(if input {
        "audio input mic"
    } else {
        "audio output volume speakers headphones"
    })
}

fn bluetooth(s: &Snapshot) -> Entry {
    let bluetooth = &s.bluetooth;
    let on = bluetooth.adapters.iter().any(|a| a.powered);
    let mut entries = vec![];
    for d in &bluetooth.devices {
        let path = d.path.clone();
        let action = if d.connected {
            BluetoothAction::Disconnect { path }
        } else {
            BluetoothAction::Connect { path }
        };
        let symbol = Symbol::Device(d.kind);
        let mut entry = Entry::act(&d.path, &d.label, symbol, Action::Bluetooth { action });
        let busy = s.busy.as_deref() == Some(&d.path);
        (entry.status, entry.detail) = match (busy, d.connected, d.battery) {
            (true, true, _) => ("Disconnecting…".into(), String::new()),
            (true, false, _) => ("Connecting…".into(), String::new()),
            (_, true, Some(charge)) => (format!("{charge}%"), "Disconnect".into()),
            (_, true, None) => ("Connected".into(), "Disconnect".into()),
            (_, false, _) if on => (String::new(), "Connect".into()),
            (_, false, _) => (String::new(), "Turn on and connect".into()),
        };
        entry.active = d.connected;
        entry.enabled = s.busy.is_none();
        entries.push(entry);
    }
    for a in &bluetooth.adapters {
        let (label, symbol) = if a.powered {
            ("Turn off", Symbol::BluetoothOff)
        } else {
            ("Turn on", Symbol::Bluetooth)
        };
        let action = BluetoothAction::Power {
            path: a.path.clone(),
            on: !a.powered,
        };
        let mut entry = Entry::act(&a.path, label, symbol, Action::Bluetooth { action });
        if bluetooth.adapters.len() > 1 {
            entry.status.clone_from(&a.label);
        }
        entry.enabled = s.busy.is_none();
        entries.push(entry);
    }
    if entries.is_empty() {
        let reason = bluetooth.error.as_deref().unwrap_or("No adapter found");
        let none = Entry::new(
            "no-bluetooth",
            "Unavailable",
            icon("notice"),
            Choice::Nothing,
        );
        entries.push(none.detail(reason));
    }
    let connected: Vec<_> = bluetooth.devices.iter().filter(|d| d.connected).collect();
    let status = match &connected[..] {
        _ if bluetooth.adapters.is_empty() => "Unavailable".into(),
        _ if !on => "Off".into(),
        [] => "On".into(),
        [only] => only.label.clone(),
        several => format!("{} connected", several.len()),
    };
    let symbol = if on {
        Symbol::Bluetooth
    } else {
        Symbol::BluetoothOff
    };
    let charged = connected.iter().map(|d| match d.battery {
        Some(charge) => format!("{} {charge}%", d.label),
        None => d.label.clone(),
    });
    let menu = Menu {
        note: join(charged.collect()),
        ..menu("bluetooth", "Bluetooth", entries)
    };
    branch(menu, symbol)
        .status(status)
        .detail("Connect a device")
}

fn system(s: &Snapshot) -> Entry {
    let actions = [
        (
            PowerAction::Lock,
            "lock",
            "Lock the screen",
            "screen session",
        ),
        (
            PowerAction::Sleep,
            "moon",
            "Lock, then suspend",
            "suspend standby",
        ),
        (
            PowerAction::Logout,
            "log-out",
            "End this session",
            "logout exit quit",
        ),
        (
            PowerAction::Restart,
            "restart",
            "Restart the computer",
            "reboot",
        ),
        (
            PowerAction::Shutdown,
            "power",
            "Power off",
            "shutdown poweroff halt",
        ),
    ];
    // Only another system action holds these back, never a device that is connecting.
    let running = actions
        .iter()
        .any(|(action, ..)| s.busy.as_deref() == Some(action.label()));
    let mut entries: Vec<_> = actions
        .into_iter()
        .map(|(action, name, detail, terms)| {
            let sleep = action == PowerAction::Sleep;
            let choice = Choice::Run {
                action: Action::Power { action },
                close: true,
                confirm: !sleep && action != PowerAction::Lock,
            };
            let mut entry = Entry::new(action.label(), action.label(), icon(name), choice);
            entry.enabled = !running && (!sleep || s.power.can_suspend);
            entry
                .detail(match &s.power.error {
                    Some(error) if sleep => error,
                    _ => detail,
                })
                .terms(terms)
        })
        .collect();
    if let Some(kernel) = &s.nix.restart {
        let restart = &mut entries[3];
        (restart.status, restart.detail) = if *kernel == s.vitals.kernel {
            ("Update waiting".into(), "Finishes the last update".into())
        } else {
            ("New kernel".into(), format!("Starts Linux {kernel}"))
        };
    }
    // Between the entries that keep the session and those that end it.
    entries.splice(2..2, s.power.profile.map(|active| power_mode(s, active)));
    let vitals = &s.vitals;
    let mut facts = vec![];
    facts.extend(vitals.cpu.map(|cpu| format!("CPU {cpu}%")));
    facts.extend(vitals.memory.map(|used| format!("Memory {used}%")));
    facts.extend(vitals.temperature.map(|degrees| format!("{degrees} °C")));
    let battery = vitals.battery;
    if let Some(Battery { deciwatts, .. }) = battery
        && deciwatts > 0
    {
        facts.push(format!("{:.1} W", f64::from(deciwatts) / 10.0));
    }
    let menu = Menu {
        note: join(facts),
        summary: battery.map(charge),
        ..menu("system", "System", entries)
    };
    let mut entry = branch(menu, icon("power"))
        .detail("Lock, sleep or power off")
        .terms("battery power");
    if let Some(battery) = battery {
        entry.meter = charge(battery).meter;
        entry.status = match battery.flow {
            Flow::Charging => format!("{}%, charging", battery.percent),
            _ => format!("{}%", battery.percent),
        };
    } else if vitals.uptime > 0 {
        entry.status = format!("Up {}", span(vitals.uptime));
    }
    entry
}

fn charge(battery: Battery) -> Summary {
    let time = battery.remaining.map(span);
    Summary {
        title: format!("{}%", battery.percent),
        detail: match (battery.flow, time) {
            (Flow::Charging, Some(time)) => format!("Full in {time}"),
            (Flow::Charging, None) => "Charging".into(),
            (Flow::Draining, Some(time)) => format!("{time} left"),
            (Flow::Draining, None) => "On battery".into(),
            (Flow::Resting, _) => "Plugged in".into(),
        },
        meter: Some(Meter {
            alarming: battery.flow == Flow::Draining && battery.percent <= 15,
            ..Meter::percent(battery.percent)
        }),
    }
}

fn power_mode(s: &Snapshot, active: Profile) -> Entry {
    let symbol = |profile| {
        icon(match profile {
            Profile::Performance => "bolt",
            Profile::Balanced => "scale",
            Profile::PowerSaver => "leaf",
        })
    };
    let entries = s.power.profiles.iter().map(|&profile| {
        let (label, action) = (profile.label(), Action::Profile { profile });
        let mut entry = Entry::act(label, label, symbol(profile), action);
        entry.active = profile == active;
        entry.detail(match profile {
            Profile::Performance => "Fast and warm",
            Profile::Balanced => "Fast when needed",
            Profile::PowerSaver => "Quiet and lasting",
        })
    });
    let menu = menu("power-mode", "Power mode", entries.collect());
    branch(menu, symbol(active))
        .status(active.label())
        .detail("Speed or battery life")
        .terms("profile battery")
}

/// Ends the name of a menu that continues another one.
const MORE: &str = "-more";
/// Whether an entry only leads to the rest of its menu.
pub fn continues(entry: &Entry) -> bool {
    entry.submenu().is_some_and(|menu| menu.id.ends_with(MORE))
}

/// Keep sectors large. Longer menus continue behind a More entry, so nothing is lost.
pub fn paged(m: &Menu) -> Menu {
    let mut entries: Vec<Entry> = m
        .entries
        .iter()
        .map(|e| Entry {
            choice: match &e.choice {
                Choice::Open(submenu) => Choice::Open(paged(submenu)),
                other => other.clone(),
            },
            ..e.clone()
        })
        .collect();
    if entries.len() > 8 {
        let more = Menu {
            id: format!("{}{MORE}", m.id),
            label: "More".into(),
            entries: entries.split_off(7),
            ..m.clone()
        };
        let mut entry = branch(paged(&more), icon("more"));
        entry.channel = m.channel;
        entries.push(entry);
    }
    Menu {
        entries,
        ..m.clone()
    }
}
