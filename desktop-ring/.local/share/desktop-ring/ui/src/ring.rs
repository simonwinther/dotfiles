//! Where the user is in the ring and what a key, click or scroll means there.
//! Nothing here draws or talks to GTK.
use anyhow::{Context, Result};
use desktop_ring::{
    audio::{AudioAction, Device},
    core::{
        Action, Snapshot,
        config::Config,
        find::{self, Matches, Packages},
        launch::Launch,
        menu::{self, Channel, Choice, Entry, Menu, Scope, Symbol},
    },
};
use std::rc::Rc;

/// What the window has to do after an entry was chosen.
#[derive(Debug)]
pub enum Outcome {
    Stay,
    Entered,
    Arrange,
    Run { action: Action, close: bool },
    Launch(Launch),
}

/// What the arc around the center measures.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Dial {
    pub channel: Option<Channel>,
    /// From 0 to 1.
    pub value: f64,
    pub muted: bool,
    pub alarming: bool,
}

/// A search on top of the menu where it was started.
struct Finder {
    scope: Scope,
    query: String,
    /// How many steps of the path lead to it. The others are inside its results.
    depth: usize,
    /// What was selected when it opened.
    from: Option<String>,
    results: Menu,
    /// How many there are, of which the menu shows the best.
    count: usize,
}

/// A volume being dragged. One request is in flight at a time; newer values replace
/// each other while they wait, so fast scrolling never queues up behind the daemon.
struct Drag {
    wanted: f64,
    sent: Option<u32>,
}

pub struct Ring {
    /// What the daemon last reported.
    reported: Snapshot,
    /// The report with changes that are still on their way to the daemon.
    snapshot: Snapshot,
    config: Rc<Config>,
    root: Menu,
    /// Entries that only a search finds.
    hidden: Vec<Entry>,
    /// Loaded by the first search for a package.
    packages: Option<Packages>,
    path: Vec<String>,
    finder: Option<Finder>,
    selected: Option<String>,
    /// The selected entry was chosen once and waits for its confirmation.
    armed: bool,
    /// The entry whose action has not been answered yet.
    pub running: Option<String>,
    drags: [Option<Drag>; 2],
}

impl Ring {
    pub fn new(snapshot: Snapshot, config: Rc<Config>) -> Self {
        Self {
            root: menu::paged(&menu::build(&snapshot, &config)),
            hidden: menu::hidden(&snapshot),
            reported: snapshot.clone(),
            snapshot,
            config,
            packages: None,
            path: vec![],
            finder: None,
            selected: None,
            armed: false,
            running: None,
            drags: [None, None],
        }
    }

    pub fn snapshot(&self) -> &Snapshot {
        &self.snapshot
    }
    /// The menus from the root to the visible one.
    fn levels(&self) -> Vec<&Menu> {
        let mut levels = vec![&self.root];
        for step in 0..=self.path.len() {
            levels.extend(
                self.finder
                    .as_ref()
                    .filter(|finder| finder.depth == step)
                    .map(|finder| &finder.results),
            );
            let Some(id) = self.path.get(step) else {
                break;
            };
            let entries = &levels[levels.len() - 1].entries;
            match entries
                .iter()
                .find(|e| e.id == *id)
                .and_then(Entry::submenu)
            {
                Some(menu) => levels.push(menu),
                None => break,
            }
        }
        levels
    }
    pub fn current(&self) -> &Menu {
        self.levels().pop().expect("the root is always visible")
    }
    pub fn at_root(&self) -> bool {
        self.path.is_empty() && self.finder.is_none()
    }
    /// The names of the menus that lead here, to see which sector connects two of them.
    pub fn chain(&self) -> Vec<String> {
        let Some(finder) = &self.finder else {
            return self.path.clone();
        };
        let mut chain = self.path[..finder.depth].to_vec();
        // A search that was started by key still belongs to its entry's menu.
        let own = find::all(&self.root)
            .into_iter()
            .find(|found| matches!(found.entry.choice, Choice::Find(s) if s == finder.scope));
        chain.extend(
            own.iter()
                .flat_map(|found| &found.path)
                .map(|e| e.id.clone()),
        );
        chain.push(finder.results.id.clone());
        chain.extend_from_slice(&self.path[finder.depth..]);
        chain
    }
    pub fn selected(&self) -> Option<&Entry> {
        self.index().map(|i| &self.current().entries[i])
    }
    pub fn index(&self) -> Option<usize> {
        let id = self.selected.as_ref()?;
        self.current().entries.iter().position(|e| e.id == *id)
    }
    pub fn armed(&self) -> bool {
        self.armed
    }
    pub fn busy(&self, entry: &Entry) -> bool {
        // Search results carry the path to their entry.
        let own = find::steps(&entry.id).next_back();
        self.running.as_ref() == Some(&entry.id) || self.snapshot.busy.as_deref() == own
    }

    /// One line about the selection, or else about the menu.
    pub fn note(&self) -> &str {
        let selected = self.selected();
        let own = selected.map(|entry| entry.note.as_str());
        let inside = selected.and_then(Entry::submenu).map(|menu| &*menu.note);
        [own, inside, Some(&*self.current().note)]
            .into_iter()
            .flatten()
            .find(|note| !note.is_empty())
            .unwrap_or_default()
    }
    /// What the arc around the center shows: a volume, a battery, a disk or a rebuild.
    pub fn dial(&self) -> Option<Dial> {
        if self.armed {
            return None;
        }
        let channel = self.channel();
        if let Some(device) = channel.and_then(|c| self.volume(c)) {
            return Some(Dial {
                channel,
                value: f64::from(device.volume.min(100)) / 100.0,
                muted: device.muted,
                alarming: false,
            });
        }
        let meter = match self.selected() {
            Some(entry) => entry.meter,
            None => self.current().summary.as_ref().and_then(|s| s.meter),
        }?;
        Some(Dial {
            channel: None,
            value: meter.value,
            muted: false,
            alarming: meter.alarming,
        })
    }
    /// Whether the center shows the NixOS logo here, which gives way to a volume that is
    /// about to be adjusted and to a question.
    pub fn snowflake(&self) -> bool {
        let volume = self
            .selected()
            .is_some_and(|entry| matches!(entry.symbol, Symbol::Volume(_)));
        self.at_root() && !self.armed && !volume && self.snapshot.nix.current().is_some()
    }

    /// What is being typed, and what it searches.
    pub fn query(&self) -> Option<(Scope, &str)> {
        let finder = self.finder.as_ref()?;
        let visible = finder.depth == self.path.len();
        visible.then_some((finder.scope, finder.query.as_str()))
    }
    pub fn typing(&self) -> bool {
        self.query().is_some()
    }
    pub fn offers_packages(&self) -> bool {
        self.config.nix.enable && self.config.nix.packages.is_some()
    }
    /// How many packages there are to choose from.
    pub fn stock(&self) -> usize {
        self.packages.as_ref().map_or(0, Packages::count)
    }
    pub fn matches(&self) -> usize {
        self.finder.as_ref().map_or(0, |finder| finder.count)
    }
    /// Start typing, from wherever the ring is.
    pub fn find(&mut self, scope: Scope) -> Result<()> {
        if scope == Scope::Packages && self.packages.is_none() {
            let index = self.config.nix.packages.as_ref();
            let index = index.context("There is no list of packages")?;
            self.packages = Some(Packages::load(index).context("Cannot read the packages")?);
        }
        if let Some(finder) = self.finder.take() {
            self.path.truncate(finder.depth);
            self.selected = finder.from;
        }
        self.armed = false;
        self.finder = Some(Finder {
            scope,
            query: String::new(),
            depth: self.path.len(),
            from: self.selected.take(),
            results: Menu::default(),
            count: 0,
        });
        self.edit(|_| {});
        Ok(())
    }
    /// Change what is searched for. The best match is always ready to be chosen.
    pub fn edit(&mut self, change: impl FnOnce(&mut String)) {
        if !self.typing() {
            return;
        }
        if let Some(finder) = &mut self.finder {
            change(&mut finder.query);
        }
        self.search();
        self.armed = false;
        self.select(Some(0));
    }
    fn search(&mut self) {
        let Some(finder) = &mut self.finder else {
            return;
        };
        let query = finder.query.trim();
        let (id, label, found) = match (finder.scope, &self.packages) {
            (Scope::Packages, Some(packages)) if query.is_empty() => {
                let best = packages.named(&self.config.nix.suggestions);
                let count = best.len();
                ("packages", "Packages", Matches { best, count })
            }
            (Scope::Packages, Some(packages)) => ("packages", "Packages", packages.search(query)),
            _ => (
                "find",
                "Search",
                find::search(&self.root, &self.hidden, query),
            ),
        };
        finder.count = found.count;
        finder.results = Menu {
            id: id.into(),
            label: label.into(),
            entries: found.best,
            ..Default::default()
        };
    }

    /// Jump to an entry by its address, as `desktop-ring list` prints it, or to a search.
    /// Returns false if the ring is already there.
    pub fn go(&mut self, address: &str) -> Result<bool> {
        let before = self.chain();
        match address {
            "/" => self.find(Scope::Everything)?,
            "," => self.find(Scope::Packages)?,
            _ => {
                let found = find::all(&self.root);
                let found = found
                    .into_iter()
                    .find(|found| found.address == address)
                    .with_context(|| format!("There is no {address:?} in the ring"))?;
                let path = found.path.iter().map(|entry| entry.id.clone()).collect();
                let (id, choice) = (found.entry.id.clone(), found.entry.choice.clone());
                self.finder = None;
                self.armed = false;
                self.path = path;
                self.selected = Some(id.clone());
                match choice {
                    Choice::Open(_) => {
                        self.path.push(id);
                        self.selected = None;
                    }
                    Choice::Find(scope) => self.find(scope)?,
                    _ => return Ok(true),
                }
            }
        }
        Ok(self.chain() != before)
    }

    pub fn update(&mut self, snapshot: Snapshot) {
        self.reported = snapshot;
        self.refresh();
    }
    /// Drop guesses about finished requests and show what the daemon reported.
    fn refresh(&mut self) {
        self.snapshot = self.reported.clone();
        // The daemon may still be reporting a level from before the current drag.
        for channel in Channel::ALL {
            if let Some(Drag {
                wanted,
                sent: Some(_),
            }) = self.drags[channel as usize]
            {
                self.preview(channel, |device| {
                    device.volume = wanted.round() as u32;
                    device.muted = false;
                });
            }
        }
        self.rebuild();
    }
    fn preview(&mut self, channel: Channel, change: impl FnOnce(&mut Device)) {
        let audio = &mut self.snapshot.audio;
        let devices = match channel {
            Channel::Output => &mut audio.outputs,
            Channel::Input => &mut audio.inputs,
        };
        if let Some(device) = devices.iter_mut().find(|d| d.active) {
            change(device);
        }
    }
    /// An action failed, so nothing it promised is true.
    pub fn failed(&mut self) {
        self.running = None;
        self.refresh();
    }
    fn rebuild(&mut self) {
        self.root = menu::paged(&menu::build(&self.snapshot, &self.config));
        self.hidden = menu::hidden(&self.snapshot);
        let everything = |finder: &Finder| finder.scope == Scope::Everything;
        if self.finder.as_ref().is_some_and(everything) {
            self.search();
        }
        // Leave menus whose hardware disappeared, but keep every surviving level.
        let below = self.levels().len() - 1;
        let depth = self.finder.as_ref().map(|finder| finder.depth);
        if depth.is_some_and(|depth| below > depth) {
            // One of the levels is the search itself.
            self.path.truncate(below - 1);
        } else {
            self.finder = None;
            self.path.truncate(below);
        }
        if self.selected().is_none_or(|e| !e.enabled) {
            self.armed = false;
        }
        if self.selected().is_none() {
            self.selected = None;
        }
    }

    pub fn select(&mut self, index: Option<usize>) -> bool {
        let id = index.and_then(|i| self.current().entries.get(i).map(|e| e.id.clone()));
        if id == self.selected {
            return false;
        }
        self.selected = id;
        self.armed = false;
        true
    }

    pub fn choose(&mut self) -> Outcome {
        let Some(entry) = self.selected().filter(|e| e.enabled).cloned() else {
            return Outcome::Stay;
        };
        match entry.choice {
            Choice::Nothing => Outcome::Stay,
            Choice::Open(_) => {
                if matches!(self.query(), Some((Scope::Everything, _))) {
                    // The result is somewhere else in the ring, so continue from there.
                    self.path = find::steps(&entry.id).map(Into::into).collect();
                    self.finder = None;
                } else {
                    self.path.push(entry.id);
                }
                self.selected = None;
                Outcome::Entered
            }
            Choice::Find(scope) => match self.find(scope) {
                Ok(()) => Outcome::Entered,
                Err(_) => Outcome::Stay,
            },
            Choice::Arrange => Outcome::Arrange,
            Choice::Run { confirm: true, .. } | Choice::Launch { confirm: true, .. }
                if !self.armed =>
            {
                self.armed = true;
                Outcome::Stay
            }
            Choice::Launch { launch, .. } => {
                self.armed = false;
                Outcome::Launch(launch)
            }
            Choice::Run {
                action:
                    Action::Audio {
                        action: AudioAction::Mute { input },
                    },
                close,
                ..
            } => Outcome::Run {
                action: self.toggle_mute(if input {
                    Channel::Input
                } else {
                    Channel::Output
                }),
                close,
            },
            Choice::Run { .. } if self.running.is_some() => Outcome::Stay,
            Choice::Run { action, close, .. } => {
                self.armed = false;
                self.running = Some(entry.id);
                Outcome::Run { action, close }
            }
        }
    }

    /// Step back once: withdraw a confirmation, then leave the menu. The entry that led
    /// here stays selected. Returns false at the root, where back means close.
    pub fn back(&mut self) -> bool {
        if std::mem::take(&mut self.armed) {
            return true;
        }
        if self.typing() {
            self.selected = self.finder.take().and_then(|finder| finder.from);
            return true;
        }
        let Some(left) = self.path.pop() else {
            return false;
        };
        self.selected = Some(left);
        true
    }

    /// The volume that scrolling adjusts right now.
    pub fn channel(&self) -> Option<Channel> {
        let channel = match self.selected() {
            Some(entry) => entry.channel,
            None => self.current().channel,
        };
        channel.filter(|c| c.current(&self.snapshot.audio).is_some())
    }
    pub fn volume(&self, channel: Channel) -> Option<&Device> {
        channel.current(&self.snapshot.audio)
    }

    /// Show the new level at once and return the request to send, if none is in flight.
    pub fn adjust(&mut self, channel: Channel, delta: f64) -> Option<Action> {
        let device = self.volume(channel)?;
        let (volume, muted) = (f64::from(device.volume), device.muted);
        if delta > 0.0 && volume >= 100.0 && !muted {
            // Other programs may boost beyond 100%. Raising must not lower that.
            return None;
        }
        let drag = self.drags[channel as usize].get_or_insert(Drag {
            wanted: volume,
            sent: None,
        });
        if drag.sent.is_none() && (drag.wanted - volume).abs() >= 1.0 {
            // Someone else changed the volume since the last drag.
            drag.wanted = volume;
        }
        drag.wanted = (drag.wanted + delta).clamp(0.0, 100.0);
        let percent = drag.wanted.round() as u32;
        let idle = drag.sent.is_none();
        if !muted && idle && f64::from(percent) == volume {
            return None;
        }
        if idle {
            drag.sent = Some(percent);
        }
        self.preview(channel, |device| {
            device.volume = percent;
            device.muted = false;
        });
        self.rebuild();
        idle.then(|| level(channel, percent))
    }
    /// The last level was answered. Returns the next request if the user kept going.
    pub fn adjusted(&mut self, channel: Channel, ok: bool) -> Option<Action> {
        let slot = &mut self.drags[channel as usize];
        let drag = slot.as_mut()?;
        let percent = drag.wanted.round() as u32;
        if ok && drag.sent != Some(percent) {
            drag.sent = Some(percent);
            return Some(level(channel, percent));
        }
        *slot = None;
        if !ok {
            self.refresh();
        }
        None
    }
    pub fn mute(&mut self) -> Option<Action> {
        let channel = self.channel()?;
        Some(self.toggle_mute(channel))
    }
    /// Show the toggle at once and return its request.
    fn toggle_mute(&mut self, channel: Channel) -> Action {
        self.preview(channel, |device| device.muted = !device.muted);
        self.rebuild();
        Action::Audio {
            action: AudioAction::Mute {
                input: channel.input(),
            },
        }
    }
    /// Give the keyboard a starting point: the entry in use, or else the first.
    pub fn focus(&mut self) {
        let entries = &self.current().entries;
        let usable = |e: &Entry| e.enabled;
        let index = entries
            .iter()
            .position(|e| e.active && usable(e))
            .or_else(|| entries.iter().position(usable));
        self.select(index);
    }
}

fn level(channel: Channel, percent: u32) -> Action {
    Action::Audio {
        action: AudioAction::Level {
            input: channel.input(),
            percent,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use desktop_ring::power::PowerAction;

    fn desk() -> Snapshot {
        serde_json::from_value(serde_json::json!({
            "displays": {"monitors": [], "profile": "", "setup": null, "position": null,
                "switchable": false, "diagnostic": null},
            "audio": {"error": null, "inputs": [], "outputs": [
                {"name": "speakers", "identity": "speakers", "label": "Speakers",
                    "available": true, "active": true, "muted": false, "volume": 40},
                {"name": "dock", "identity": "dock", "label": "Dock",
                    "available": true, "active": false, "muted": false, "volume": 70}]},
            "bluetooth": {"adapters": [], "devices": [], "error": null},
            "power": {"available": true, "can_suspend": true, "error": null},
            "busy": null, "message": null
        }))
        .unwrap()
    }
    fn ring(snapshot: Snapshot) -> Ring {
        Ring::new(snapshot, Default::default())
    }
    /// A machine with NixOS and a list of two packages.
    fn nixos(name: &str) -> Ring {
        use desktop_ring::nix::Generation;
        let index = std::env::temp_dir().join(format!("ring-ui-{name}-{}", std::process::id()));
        std::fs::write(
            &index,
            "sl\t5.05\tsl\tSteam locomotive\nslurp\t1.6\t\tSelect a region\n",
        )
        .unwrap();
        let mut config = Config::default();
        config.nix.packages = Some(index);
        config.nix.suggestions = vec!["sl".into()];
        let mut snapshot = desk();
        snapshot.nix.generations = vec![Generation {
            number: 80,
            current: true,
            ..Default::default()
        }];
        Ring::new(snapshot, Rc::new(config))
    }
    fn type_in(ring: &mut Ring, text: &str) {
        ring.edit(|query| query.push_str(text));
    }
    fn pick(ring: &mut Ring, id: &str) -> Outcome {
        let index = ring.current().entries.iter().position(|e| e.id == id);
        assert!(index.is_some(), "{id} is not in {}", ring.current().id);
        ring.select(index);
        ring.choose()
    }
    fn percent(action: Option<Action>) -> Option<u32> {
        match action? {
            Action::Audio {
                action: AudioAction::Level { percent, .. },
            } => Some(percent),
            other => panic!("expected a level, got {other:?}"),
        }
    }

    #[test]
    fn back_leaves_one_level_and_reselects_the_way_in_before_closing() {
        let mut ring = ring(desk());
        assert!(matches!(pick(&mut ring, "audio-output"), Outcome::Entered));
        assert_eq!(ring.current().id, "audio-output");
        assert!(ring.back());
        assert!(ring.at_root());
        assert_eq!(ring.selected().unwrap().id, "audio-output");
        assert!(!ring.back(), "back at the root closes the ring");
    }

    #[test]
    fn ending_the_session_takes_a_second_press_that_back_can_withdraw() {
        let mut ring = ring(desk());
        pick(&mut ring, "system");
        assert!(matches!(pick(&mut ring, "Shut down"), Outcome::Stay));
        assert!(ring.armed());
        assert!(ring.back() && !ring.armed());
        assert_eq!(ring.current().id, "system");
        ring.choose();
        ring.select(Some(0));
        assert!(!ring.armed(), "moving away withdraws the confirmation");
        pick(&mut ring, "Shut down");
        assert!(matches!(
            ring.choose(),
            Outcome::Run {
                action: Action::Power {
                    action: PowerAction::Shutdown
                },
                close: true
            }
        ));
    }

    #[test]
    fn fast_scrolling_shows_every_step_but_keeps_one_request_in_flight() {
        let mut ring = ring(desk());
        let output = Channel::Output;
        assert_eq!(percent(ring.adjust(output, 5.0)), Some(45));
        assert_eq!(percent(ring.adjust(output, 5.0)), None);
        assert_eq!(percent(ring.adjust(output, 5.0)), None);
        assert_eq!(ring.volume(output).unwrap().volume, 55);
        // A late snapshot from before the drag must not make the dial jump back.
        ring.update(desk());
        assert_eq!(ring.volume(output).unwrap().volume, 55);
        assert_eq!(percent(ring.adjusted(output, true)), Some(55));
        assert_eq!(percent(ring.adjusted(output, true)), None);
        ring.update(desk());
        assert_eq!(ring.volume(output).unwrap().volume, 40);
    }

    #[test]
    fn failed_requests_restore_what_the_daemon_reported() {
        let mut ring = ring(desk());
        let output = Channel::Output;
        ring.adjust(output, 25.0);
        assert!(ring.adjusted(output, false).is_none());
        assert_eq!(ring.volume(output).unwrap().volume, 40);
        assert!(ring.mute().is_some());
        assert!(ring.volume(output).unwrap().muted);
        ring.failed();
        assert!(!ring.volume(output).unwrap().muted);
    }

    #[test]
    fn raising_a_boosted_volume_never_lowers_it() {
        let mut boosted = desk();
        boosted.audio.outputs[0].volume = 130;
        let mut ring = ring(boosted);
        assert_eq!(percent(ring.adjust(Channel::Output, 5.0)), None);
        assert_eq!(percent(ring.adjust(Channel::Output, -5.0)), Some(100));
    }

    #[test]
    fn keyboard_navigation_starts_at_the_entry_in_use() {
        let mut ring = ring(desk());
        ring.focus();
        assert_eq!(ring.index(), Some(0));
        pick(&mut ring, "audio-output");
        ring.focus();
        assert_eq!(ring.selected().unwrap().id, "speakers");
    }

    #[test]
    fn small_touchpad_steps_add_up_and_levels_stay_in_range() {
        let mut ring = ring(desk());
        let output = Channel::Output;
        assert_eq!(percent(ring.adjust(output, 0.3)), None);
        assert_eq!(percent(ring.adjust(output, 0.3)), Some(41));
        ring.adjusted(output, true);
        assert_eq!(percent(ring.adjust(output, 500.0)), Some(100));
        ring.adjusted(output, true);
        assert_eq!(percent(ring.adjust(output, -500.0)), Some(0));
    }

    #[test]
    fn scrolling_follows_the_selection_and_ignores_unrelated_entries() {
        let mut ring = ring(desk());
        assert_eq!(ring.channel(), Some(Channel::Output));
        ring.select(Some(1));
        assert_eq!(ring.channel(), Some(Channel::Output));
        ring.select(Some(0));
        assert_eq!(ring.channel(), None);
        pick(&mut ring, "system");
        assert_eq!(ring.channel(), None);
        assert!(ring.mute().is_none());
    }

    #[test]
    fn vanished_hardware_leaves_its_menu_but_keeps_the_ring_usable() {
        let mut ring = ring(desk());
        pick(&mut ring, "system");
        let mut snapshot = desk();
        snapshot.power.available = false;
        ring.update(snapshot);
        assert!(ring.at_root());
        assert!(ring.selected().is_none());
    }

    #[test]
    fn a_search_result_leads_into_the_menu_it_belongs_to() {
        let mut ring = nixos("result");
        pick(&mut ring, "audio-output");
        ring.find(Scope::Everything).unwrap();
        assert!(ring.typing() && !ring.at_root());
        type_in(&mut ring, "generation");
        assert_eq!(ring.selected().unwrap().name(), "Generations");
        assert!(matches!(ring.choose(), Outcome::Entered));
        assert_eq!(ring.current().id, "nixos-generations");
        assert!(ring.back());
        assert_eq!(
            ring.current().id,
            "nixos",
            "back follows the ring from here"
        );
    }

    #[test]
    fn leaving_a_search_returns_to_where_it_was_started() {
        let mut ring = nixos("leave");
        pick(&mut ring, "audio-output");
        ring.select(Some(1));
        let selected = ring.selected().unwrap().id.clone();
        ring.find(Scope::Everything).unwrap();
        type_in(&mut ring, "zzz");
        assert!(ring.current().entries.is_empty() && ring.selected().is_none());
        assert!(matches!(ring.choose(), Outcome::Stay));
        assert!(ring.back());
        assert_eq!(ring.current().id, "audio-output");
        assert_eq!(ring.selected().unwrap().id, selected);
    }

    #[test]
    fn a_package_opens_on_top_of_its_search() {
        let mut ring = nixos("package");
        ring.find(Scope::Packages).unwrap();
        assert_eq!(ring.stock(), 2);
        assert_eq!(ring.current().entries.len(), 1, "suggestions come first");
        type_in(&mut ring, "slu");
        assert_eq!(ring.selected().unwrap().label, "slurp");
        assert_eq!(ring.note(), "Select a region");
        assert!(matches!(ring.choose(), Outcome::Entered));
        assert_eq!(ring.chain(), ["nixos", "packages", "package-slurp"]);
        assert!(!ring.typing(), "keys choose again inside the package");
        // News from the daemon must not close what is open.
        let snapshot = ring.reported.clone();
        ring.update(snapshot);
        assert_eq!(ring.current().id, "package-slurp");
        ring.select(Some(0));
        assert!(matches!(ring.choose(), Outcome::Launch(_)));
        assert!(ring.back());
        assert_eq!(ring.query(), Some((Scope::Packages, "slu")));
        assert!(ring.back() && ring.at_root());
    }

    #[test]
    fn addresses_open_menus_and_select_entries() {
        let mut ring = nixos("address");
        assert!(ring.go("sound").unwrap());
        assert_eq!(ring.current().id, "audio-output");
        assert!(!ring.go("sound").unwrap(), "it is already there");
        assert!(ring.go("system/shut-down").unwrap());
        assert_eq!(ring.selected().unwrap().label, "Shut down");
        assert!(!ring.armed(), "jumping there is not a first press");
        assert!(ring.go("nixos/packages").unwrap() && ring.typing());
        assert!(!ring.go(",").unwrap(), "both lead to the same search");
        assert!(ring.go("nowhere").is_err());
    }

    #[test]
    fn the_dial_follows_the_selection_and_makes_way_for_questions() {
        use desktop_ring::vitals::{Battery, Flow};
        let mut snapshot = desk();
        snapshot.vitals.battery = Some(Battery {
            percent: 10,
            flow: Flow::Draining,
            ..Default::default()
        });
        let mut ring = ring(snapshot);
        let dial = ring.dial().unwrap();
        assert_eq!((dial.channel, dial.value), (Some(Channel::Output), 0.4));
        pick(&mut ring, "system");
        let dial = ring.dial().unwrap();
        assert_eq!((dial.channel, dial.value, dial.alarming), (None, 0.1, true));
        pick(&mut ring, "Shut down");
        assert!(ring.armed() && ring.dial().is_none());
    }

    #[test]
    fn the_logo_only_shows_on_nixos_and_not_over_a_volume() {
        assert!(!ring(desk()).snowflake());
        let mut ring = nixos("logo");
        assert!(ring.snowflake());
        ring.select(Some(0));
        assert!(ring.snowflake());
        ring.select(Some(1));
        assert!(!ring.snowflake());
        pick(&mut ring, "system");
        assert!(!ring.snowflake());
    }
}
