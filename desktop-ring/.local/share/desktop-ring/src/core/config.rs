use crate::monitors::{FixedProfile, MonitorPreference};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub monitors: bool,
    pub laptop: bool,
    pub audio: bool,
    pub bluetooth: bool,
    pub power: bool,
    pub move_streams: bool,
    pub internal_scale: f64,
    pub fixed_profiles: Vec<FixedProfile>,
    pub laptop_preferences: Vec<MonitorPreference>,
    pub nix: Nix,
    /// Added to the first menu, after the built-in ones.
    pub entries: Vec<Custom>,
    /// Starts a program outside the ring's own service.
    pub launcher: Vec<String>,
    /// Opens a window that runs the command after it.
    pub terminal: Vec<String>,
    pub theme: Theme,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            monitors: true,
            laptop: false,
            audio: true,
            bluetooth: true,
            power: true,
            move_streams: false,
            internal_scale: 1.0,
            fixed_profiles: vec![],
            laptop_preferences: vec![],
            nix: Nix::default(),
            entries: vec![],
            launcher: words("uwsm-app --"),
            terminal: words("xdg-terminal-exec --app-id=TUI.float -e"),
            theme: Theme::default(),
        }
    }
}
fn words(command: &str) -> Vec<String> {
    command.split_whitespace().map(Into::into).collect()
}

/// The NixOS menu. It only appears on machines that have system generations.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Nix {
    pub enable: bool,
    /// The checkout of the flake that this machine is built from.
    pub flake: Option<PathBuf>,
    /// Every package's name, version and description, separated by tabs.
    pub packages: Option<PathBuf>,
    /// Packages to offer before anything is typed.
    pub suggestions: Vec<String>,
    /// Ways to rebuild.
    pub rebuild: Vec<Custom>,
    /// Deletes old generations. Like the rollback, it has to ask in its terminal first.
    pub clean: Vec<String>,
    /// Followed by the generation's number.
    pub rollback: Vec<String>,
    /// Followed by the input's name, or by nothing for all of them.
    pub update: Vec<String>,
    pub edit: Vec<String>,
}
impl Default for Nix {
    fn default() -> Self {
        Self {
            enable: true,
            flake: None,
            packages: None,
            suggestions: words("cmatrix cbonsai cava asciiquarium pipes-rs nyancat sl fastfetch"),
            rebuild: vec![],
            clean: words("nh clean all --ask --keep 10 --keep-since 14d"),
            rollback: words("nh os rollback --ask --to"),
            update: words("nix flake update"),
            edit: vec![],
        }
    }
}

/// A command or a menu of commands that the configuration declares.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Custom {
    pub label: String,
    /// A built-in icon's name, a Nerd Font glyph, or an SVG path on a 24-pixel grid.
    pub icon: String,
    /// What it does, for the center of the ring.
    pub detail: String,
    pub command: Vec<String>,
    /// Run the command in a terminal window.
    pub terminal: bool,
    /// Keep that window open once the command is done.
    pub hold: bool,
    /// Ask for a second press.
    pub confirm: bool,
    pub entries: Vec<Custom>,
}
impl Custom {
    fn validate(&self) -> anyhow::Result<()> {
        anyhow::ensure!(!self.label.trim().is_empty(), "a ring entry has no label");
        anyhow::ensure!(
            self.command.is_empty() != self.entries.is_empty(),
            "ring entry {:?} needs either a command or entries",
            self.label
        );
        self.entries.iter().try_for_each(Self::validate)
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Theme {
    pub background: String,
    pub foreground: String,
    pub accent: String,
    /// Marks failures and actions that end the session.
    pub danger: String,
    pub font: String,
    pub icon_font: String,
    pub radius: f64,
    pub animation_ms: u32,
    pub follow_desktop_palette: bool,
}
impl Default for Theme {
    fn default() -> Self {
        Self {
            background: "#1a1b26".into(),
            foreground: "#c0caf5".into(),
            accent: "#7aa2f7".into(),
            danger: "#f7768e".into(),
            font: "Adwaita Sans".into(),
            icon_font: "Symbols Nerd Font".into(),
            radius: 214.0,
            animation_ms: 140,
            follow_desktop_palette: true,
        }
    }
}
pub fn config_path() -> PathBuf {
    std::env::var_os("DESKTOP_RING_CONFIG")
        .map(PathBuf::from)
        .unwrap_or_else(|| base("XDG_CONFIG_HOME", ".config").join("desktop/ring.json"))
}
pub fn base(var: &str, fallback: &str) -> PathBuf {
    std::env::var_os(var).map(PathBuf::from).unwrap_or_else(|| {
        PathBuf::from(std::env::var_os("HOME").expect("HOME must be set")).join(fallback)
    })
}
pub fn load() -> anyhow::Result<Config> {
    let path = config_path();
    let c: Config = serde_json::from_slice(
        &std::fs::read(&path).map_err(|e| anyhow::anyhow!("{}: {e}", path.display()))?,
    )?;
    anyhow::ensure!(
        c.internal_scale.is_finite() && (0.5..=4.0).contains(&c.internal_scale),
        "invalid internal_scale"
    );
    anyhow::ensure!(
        c.theme.radius.is_finite() && (150.0..=400.0).contains(&c.theme.radius),
        "radius must be 150..400 logical pixels"
    );
    for p in &c.fixed_profiles {
        p.validate()?;
    }
    for entry in c.entries.iter().chain(&c.nix.rebuild) {
        entry.validate()?;
    }
    Ok(c)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn declared_entries_are_either_commands_or_menus() {
        let entry = |json: &str| serde_json::from_str::<Custom>(json).unwrap().validate();
        assert!(entry(r#"{"label": "Monitor", "command": ["btop"], "terminal": true}"#).is_ok());
        let nested = r#"{"label": "Tools", "entries": [{"label": "Pick", "command": ["x"]}]}"#;
        assert!(entry(nested).is_ok());
        assert!(entry(r#"{"label": "", "command": ["btop"]}"#).is_err());
        assert!(entry(r#"{"label": "Nothing"}"#).is_err());
        assert!(entry(r#"{"label": "Outer", "entries": [{"label": "Inner"}]}"#).is_err());
        assert!(serde_json::from_str::<Custom>(r#"{"lable": "Typo"}"#).is_err());
    }
}
