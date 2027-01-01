use super::{Action, Manager, config::Config};
use crate::{
    monitors::{self, DisplayState, Monitor, Position, Rule, arrange, ipc},
    profiles::Preferences,
};
use anyhow::{Context, Result, ensure};

impl DisplayState {
    pub fn can_arrange(&self) -> bool {
        self.setup.is_some() && self.monitors.len() > 1 && self.monitors.iter().all(|m| !m.disabled)
    }
}

fn plan(config: &Config, prefs: &Preferences, ms: &[Monitor]) -> Result<(DisplayState, Vec<Rule>)> {
    let setup = monitors::setup_key(ms);
    let saved = setup.as_ref().and_then(|k| prefs.arrangements.get(k));
    let preset = setup.as_ref().and_then(|k| prefs.layouts.get(k)).copied();
    let fixed = monitors::fixed_plan(&config.fixed_profiles, ms)?;
    let switchable = config.laptop
        && fixed.is_none()
        && setup.is_some()
        && ms.len() >= 2
        && ms.iter().filter(|m| m.internal()).count() == 1;
    let custom = saved.is_some() && !(switchable && preset.is_some());
    // Preserve an unfamiliar multi-display setup until the user chooses a layout.
    let position = if switchable && !custom {
        preset.or_else(|| (ms.len() == 2).then_some(Position::default()))
    } else {
        None
    };
    let (mut profile, mut rules) = if let Some(fixed) = fixed {
        fixed
    } else if switchable && (position.is_some() || custom) {
        let mut ordered = ms.to_vec();
        if let Some(layout) = saved {
            // Recover the physical order even when the dock enumerates its ports differently.
            for m in &mut ordered {
                if let Some(t) = layout.get(&arrange::key(m)) {
                    m.x = t.x;
                }
            }
        }
        (
            "Laptop + external".into(),
            monitors::configured_laptop_plan(
                &ordered,
                position.unwrap_or_default(),
                config.internal_scale,
                &config.laptop_preferences,
            )?,
        )
    } else if config.laptop && ms.len() == 1 && ms[0].internal() {
        let mut rule = monitors::current_rule(&ms[0]);
        rule.scale = config.internal_scale;
        rule.x = 0;
        rule.y = 0;
        ("Laptop panel".into(), vec![rule])
    } else if custom {
        (
            "Custom".into(),
            ms.iter().map(monitors::current_rule).collect(),
        )
    } else {
        ("Safe fallback".into(), monitors::fallback_plan(ms))
    };
    if custom && let Some(layout) = saved {
        arrange::place(ms, &mut rules, layout)?;
        profile = "Custom".into();
    }
    let diagnostic = (setup.is_none() && ms.len() > 1).then(|| {
        "Displays have indistinguishable identifiers. Preserving their current positions.".into()
    });
    Ok((
        DisplayState {
            profile,
            setup,
            switchable,
            custom,
            position,
            diagnostic,
            ..Default::default()
        },
        rules,
    ))
}

impl Manager {
    pub(super) async fn displays(&mut self) -> Result<()> {
        let ms = ipc::discover().await?;
        let (mut state, rules) = match plan(&self.config, &self.preferences, &ms) {
            Ok(p) => p,
            Err(e) => {
                let setup = monitors::setup_key(&ms);
                self.state.displays = DisplayState {
                    custom: setup
                        .as_ref()
                        .is_some_and(|k| self.preferences.arrangements.contains_key(k)),
                    setup,
                    monitors: ms,
                    profile: "Unapplied profile".into(),
                    diagnostic: Some(e.to_string()),
                    ..Default::default()
                };
                return Ok(());
            }
        };
        let fingerprint = serde_json::to_string(&(&state.setup, &rules))?;
        state.diagnostic = state.diagnostic.or_else(|| self.preferences_error.clone());
        if self.rejected.as_ref() == Some(&fingerprint) {
            state.diagnostic = self.state.displays.diagnostic.clone().or(state.diagnostic);
        } else if !rules.is_empty()
            && let Err(e) = ipc::apply(&rules, &ms).await
        {
            state.diagnostic = Some(e.to_string());
            self.rejected = Some(fingerprint);
        }
        state.monitors = ipc::discover().await.unwrap_or(ms);
        self.state.displays = state;
        Ok(())
    }

    pub(super) async fn change_layout(&mut self, action: Action) -> Result<()> {
        ensure!(
            self.config.monitors && self.state.displays.can_arrange(),
            "No editable layout"
        );
        ensure!(
            self.preferences_error.is_none(),
            "Repair the preferences file before saving a layout"
        );
        let ms = ipc::discover().await?;
        let setup = monitors::setup_key(&ms).context("Ambiguous display identities")?;
        ensure!(
            self.state.displays.setup.as_ref() == Some(&setup) && ms.iter().all(|m| !m.disabled),
            "Displays changed. Reopen Displays."
        );
        let mut prefs = self.preferences.clone();
        prefs.version = 1;
        prefs.arrangements.remove(&setup);
        prefs.layouts.remove(&setup);
        match action {
            Action::Arrange { tiles } => {
                // Check the preview against the live outputs as well as the configured modes.
                let mut live: Vec<_> = ms.iter().map(monitors::current_rule).collect();
                arrange::place(&ms, &mut live, &tiles)?;
                prefs.arrangements.insert(setup.clone(), tiles);
            }
            Action::ResetLayout => {}
            Action::Layout { .. } | Action::Cycle => {
                ensure!(
                    self.state.displays.switchable,
                    "No laptop layouts for this setup"
                );
                let position = match action {
                    Action::Layout { position } => position,
                    _ => self
                        .state
                        .displays
                        .position
                        .map_or(Position::Left, Position::next),
                };
                prefs.layouts.insert(setup.clone(), position);
            }
            _ => anyhow::bail!("Expected a display action"),
        }
        let (state, rules) = plan(&self.config, &prefs, &ms)?;
        if state.position.is_some() && ms.len() > 2 {
            prefs
                .arrangements
                .insert(setup, arrange::capture(&ms, &rules)?);
        }
        ipc::apply(&rules, &ms).await?;
        if let Err(e) = prefs.save() {
            if let Ok(now) = ipc::discover().await
                && monitors::setup_key(&now) == state.setup
            {
                let original: Vec<_> = ms.iter().map(monitors::current_rule).collect();
                let _ = ipc::apply(&original, &now).await;
            }
            return Err(e.context("Could not save display positions"));
        }
        self.preferences = prefs;
        self.rejected = None;
        self.displays().await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::{Snapshot, menu};
    use crate::monitors::{current_rule, setup_key};

    fn dock() -> (Config, Vec<Monitor>) {
        let config = Config {
            laptop: true,
            internal_scale: 1.2,
            ..Default::default()
        };
        let screen = |name: &str, serial: &str, x, y, width, height, scale| Monitor {
            make: "Maker".into(),
            model: "Display".into(),
            serial: serial.into(),
            name: name.into(),
            x,
            y,
            width,
            height,
            scale,
            refresh: 60.,
            modes: vec![format!("{width}x{height}@60Hz")],
            ..Default::default()
        };
        (
            config,
            vec![
                screen("eDP-1", "panel", 5120, 270, 1920, 1080, 1.2),
                screen("DP-4", "middle", 2560, 0, 2560, 1440, 1.0),
                screen("DP-5", "left", 0, 0, 2560, 1440, 1.0),
            ],
        )
    }

    #[test]
    fn new_dock_preserves_positions_and_offers_both_controls() {
        let (config, ms) = dock();
        let (mut displays, rules) = plan(&config, &Preferences::default(), &ms).unwrap();
        assert!(rules.is_empty());
        assert_eq!(displays.position, None);
        displays.monitors = ms;
        let snapshot = Snapshot {
            displays,
            ..Default::default()
        };
        let root = menu::build(&snapshot, &Config::default());
        assert_eq!(root.entries[0].status, "3 screens");
        // Clockwise from the top, so every preset sits on the side it stands for.
        let entries = &root.entries[0].submenu().unwrap().entries;
        let labels: Vec<_> = entries.iter().map(|e| e.label.as_str()).collect();
        assert_eq!(labels, ["Arrange", "Right", "Below", "Left"]);
        assert!(entries.iter().all(|e| e.enabled && !e.active));
    }

    #[test]
    fn presets_and_custom_positions_survive_reversed_ports_and_discovery_order() {
        let (config, mut ms) = dock();
        let setup = setup_key(&ms).unwrap();
        let rules: Vec<_> = ms.iter().map(current_rule).collect();
        let mut prefs: Preferences =
            serde_json::from_str(r#"{"version":1,"layouts":{"old":"left"}}"#).unwrap();
        prefs
            .arrangements
            .insert(setup.clone(), arrange::capture(&ms, &rules).unwrap());
        let mut restored: Preferences =
            serde_json::from_slice(&serde_json::to_vec(&prefs).unwrap()).unwrap();
        assert_eq!(restored.layouts["old"], Position::Left);
        ms.swap(1, 2);
        ms[1].name = "DP-8".into();
        ms[1].x = 2560;
        ms[2].name = "DP-9".into();
        ms[2].x = 0;
        for custom in [true, false] {
            if !custom {
                restored.layouts.insert(setup.clone(), Position::Right);
            }
            let (state, rules) = plan(&config, &restored, &ms).unwrap();
            assert_eq!(state.custom, custom);
            assert_eq!(rules[0].output, "DP-8");
            assert_eq!(rules[0].x, 0);
            assert_eq!(rules[1].x, 2560);
            assert_eq!((rules[2].x, rules[2].y), (5120, 270));
        }
    }

    #[test]
    fn custom_plan_normalizes_negative_offsets_and_rejects_stale_screens() {
        let (cfg, ms) = dock();
        let mut prefs = Preferences::default();
        let rules: Vec<_> = ms.iter().map(current_rule).collect();
        let mut tiles = arrange::capture(&ms, &rules).unwrap();
        let panel = tiles.get_mut(&arrange::key(&ms[0])).unwrap();
        panel.x = 1760;
        panel.y = -900;
        let setup = setup_key(&ms).unwrap();
        prefs.arrangements.insert(setup.clone(), tiles.clone());
        let (_, rules) = plan(&cfg, &prefs, &ms).unwrap();
        assert_eq!((rules[2].x, rules[2].y), (1760, 0));
        assert_eq!(rules[0].y, 900);
        let mut other = ms.clone();
        other[1].serial = "replaced".into();
        let mut live: Vec<_> = other.iter().map(current_rule).collect();
        assert!(arrange::place(&other, &mut live, &tiles).is_err());
        assert!(plan(&cfg, &prefs, &other).unwrap().1.is_empty());
        tiles.get_mut(&arrange::key(&ms[1])).unwrap().h = 1080;
        prefs.arrangements.insert(setup, tiles);
        assert!(plan(&cfg, &prefs, &ms).is_err());
    }

    #[test]
    fn duplicate_identities_prevent_editing_and_single_external_keeps_default() {
        let (cfg, mut ms) = dock();
        ms[1].serial.clear();
        ms[2].serial.clear();
        let prefs = Preferences::default();
        let (mut displays, rules) = plan(&cfg, &prefs, &ms).unwrap();
        displays.monitors = ms.clone();
        assert!(!displays.switchable && !displays.can_arrange());
        assert!(rules.is_empty());
        let (displays, _) = plan(&cfg, &prefs, &ms[..2]).unwrap();
        assert_eq!(displays.position, Some(Position::Below));
    }
}
