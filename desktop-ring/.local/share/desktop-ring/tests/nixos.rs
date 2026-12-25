use desktop_ring::{
    core::{
        Snapshot,
        config::{Config, Custom},
        find::{self, Packages},
        launch::{Window, typed},
        menu::{self, Choice, Entry, Menu, Symbol},
    },
    nix::{Generation, Input, NixState, Rebuild, Repository, Running, now},
    power::Profile,
    vitals::{Battery, Flow, Vitals},
};

const DAY: u64 = 86_400;

fn machine() -> (Snapshot, Config) {
    let generation = |number: u32, days: u64, subject: &str| Generation {
        number,
        created: now() - days * DAY,
        kernel: "6.18.63".into(),
        commit: Some(format!("{number:040}")),
        subject: Some(subject.into()),
        ..Default::default()
    };
    let mut s = Snapshot {
        nix: NixState {
            release: "26.05".into(),
            codename: "Yarara".into(),
            generations: vec![
                generation(80, 2, "Load the scroll lock extension"),
                generation(79, 3, "Update the file picker"),
                generation(78, 6, "Pin dictation terms"),
            ],
            inputs: vec![Input {
                name: "nixpkgs".into(),
                modified: now() - 36 * DAY,
            }],
            repository: Some(Repository {
                changes: 5,
                ahead: Some(2),
            }),
            disk: Some(61),
            ..Default::default()
        },
        vitals: Vitals {
            host: "lambda".into(),
            kernel: "6.18.63".into(),
            uptime: 7980,
            cpu: Some(12),
            memory: Some(36),
            temperature: Some(52),
            battery: Some(Battery {
                percent: 72,
                flow: Flow::Charging,
                remaining: Some(1500),
                deciwatts: 241,
            }),
        },
        ..Default::default()
    };
    s.nix.generations[0].current = true;
    s.nix.generations[1].booted = true;
    s.power.available = true;
    s.power.can_suspend = true;
    s.power.profile = Some(Profile::Balanced);
    s.power.profiles = Profile::ALL.into();
    let config = Config {
        nix: serde_json::from_value(serde_json::json!({
            "flake": "/home/me/nixos-config",
            "packages": "/packages.tsv",
            "edit": ["editor", "/home/me/nixos-config"],
            "rebuild": [
                {"label": "Switch", "command": ["nh", "os", "switch"], "hold": true},
                {"label": "Build", "command": ["nh", "os", "build"], "hold": true}]
        }))
        .unwrap(),
        ..Default::default()
    };
    (s, config)
}
fn within<'a>(menu: &'a Menu, id: &str) -> &'a Entry {
    let entry = menu.entries.iter().find(|e| e.id == id);
    entry.unwrap_or_else(|| panic!("{id} is not in {}", menu.id))
}
fn labels(menu: &Menu) -> Vec<&str> {
    menu.entries.iter().map(|e| e.label.as_str()).collect()
}
fn command(entry: &Entry) -> (String, Window, bool) {
    match &entry.choice {
        Choice::Launch { launch, confirm } => (typed(&launch.command), launch.window, *confirm),
        other => panic!("{} does not launch: {other:?}", entry.label),
    }
}

#[test]
fn the_first_menu_and_the_nixos_menu_have_one_entry_per_arm_of_the_snowflake() {
    let (s, config) = machine();
    let root = menu::build(&s, &config);
    assert_eq!(
        labels(&root),
        [
            "Displays",
            "Sound",
            "Microphone",
            "Bluetooth",
            "NixOS",
            "System"
        ]
    );
    let nixos = within(&root, "nixos").submenu().unwrap();
    assert_eq!(
        labels(nixos),
        [
            "Rebuild",
            "Generations",
            "Packages",
            "Updates",
            "Clean up",
            "Configuration"
        ]
    );
    let system = within(&root, "system").submenu().unwrap();
    assert_eq!(
        labels(system),
        [
            "Lock",
            "Sleep",
            "Power mode",
            "Log out",
            "Restart",
            "Shut down"
        ]
    );
    assert_eq!(
        root.note,
        "lambda  ·  NixOS 26.05  ·  Linux 6.18.63  ·  up 2 h 13 min"
    );
    assert_eq!(nixos.note, "2 commits to build  ·  5 uncommitted changes");
    assert_eq!(system.note, "CPU 12%  ·  Memory 36%  ·  52 °C  ·  24.1 W");
    let battery = system.summary.as_ref().unwrap();
    assert_eq!(
        (&*battery.title, &*battery.detail),
        ("72%", "Full in 25 min")
    );
}

#[test]
fn other_distributions_get_no_nixos_menu() {
    let (mut s, mut config) = machine();
    config.nix.enable = false;
    assert_eq!(menu::build(&s, &config).entries.len(), 5);
    config.nix.enable = true;
    s.nix = NixState::default();
    let root = menu::build(&s, &config);
    assert_eq!(root.entries.len(), 5);
    assert!(menu::hidden(&s).is_empty());
}

#[test]
fn rolling_back_shows_the_difference_first_and_the_running_generation_does_nothing() {
    let (s, config) = machine();
    let root = menu::build(&s, &config);
    let nixos = within(&root, "nixos").submenu().unwrap();
    let generations = within(nixos, "nixos-generations").submenu().unwrap();
    let [current, booted, old] = &generations.entries[..] else {
        panic!("{:?}", labels(generations));
    };
    assert!(current.active && matches!(current.choice, Choice::Nothing));
    assert_eq!((&*booted.status, &*booted.label), ("Booted", "3 days ago"));
    assert_eq!(old.symbol, Symbol::Number(78));
    assert_eq!(old.note, "Pin dictation terms  ·  0000000");
    let expected = ("nh os rollback --ask --to 78".into(), Window::Hold, false);
    assert_eq!(command(old), expected);
    let clean = command(within(nixos, "clean"));
    assert!(
        clean.0.contains("--ask"),
        "nothing is deleted unseen: {clean:?}"
    );
}

#[test]
fn a_running_rebuild_shows_its_progress_and_blocks_another_one() {
    let (mut s, config) = machine();
    s.nix.running = Some(Running {
        operation: "switch".into(),
        started: now() - 65,
        typical: Some(130),
    });
    let root = menu::build(&s, &config);
    let entry = within(&root, "nixos");
    assert_eq!(entry.symbol, Symbol::Snowflake { turning: true });
    assert!((0.49..0.53).contains(&entry.meter.unwrap().value));
    let nixos = entry.submenu().unwrap();
    let summary = nixos.summary.as_ref().unwrap();
    assert_eq!(summary.detail, "Usually 2:10");
    let rebuild = within(nixos, "nixos-rebuild").submenu().unwrap();
    assert!(rebuild.entries.iter().all(|e| !e.enabled));
    // One that takes longer than ever must not look finished.
    s.nix.running.as_mut().unwrap().typical = Some(10);
    let root = menu::build(&s, &config);
    assert!(within(&root, "nixos").meter.unwrap().value < 1.0);
}

#[test]
fn the_rebuild_entry_says_what_is_waiting() {
    let (mut s, config) = machine();
    let status = |s: &Snapshot| {
        let root = menu::build(s, &config);
        let nixos = within(&root, "nixos").submenu().unwrap();
        within(nixos, "nixos-rebuild").status.clone()
    };
    assert_eq!(status(&s), "2 new commits");
    s.nix.repository.as_mut().unwrap().ahead = Some(0);
    assert_eq!(status(&s), "Uncommitted changes");
    s.nix.repository.as_mut().unwrap().changes = 0;
    assert_eq!(status(&s), "Up to date");
    s.nix.last = Some(Rebuild {
        operation: "update".into(),
        ok: false,
        ..Default::default()
    });
    assert_eq!(status(&s), "The last one failed");
}

#[test]
fn a_new_kernel_is_announced_where_the_restart_is() {
    let (mut s, config) = machine();
    let restart = |s: &Snapshot| {
        let root = menu::build(s, &config);
        let entry = within(within(&root, "system").submenu().unwrap(), "Restart");
        (entry.status.clone(), entry.detail.clone())
    };
    assert_eq!(restart(&s), (String::new(), "Restart the computer".into()));
    s.nix.restart = Some("6.18.70".into());
    assert_eq!(
        restart(&s),
        ("New kernel".into(), "Starts Linux 6.18.70".into())
    );
    s.nix.restart = Some("6.18.63".into());
    assert_eq!(restart(&s).0, "Update waiting");
}

#[test]
fn declared_entries_join_the_first_menu() {
    let (s, mut config) = machine();
    config.entries = serde_json::from_value::<Vec<Custom>>(serde_json::json!([
        {"label": "Tools", "icon": "star", "entries": [
            {"label": "Monitor", "command": ["btop"], "terminal": true},
            {"label": "Wipe", "command": ["wipe"], "confirm": true}]}
    ]))
    .unwrap();
    let root = menu::build(&s, &config);
    let tools = within(&root, "custom/Tools").submenu().unwrap();
    let monitor = command(&tools.entries[0]);
    assert_eq!(monitor, ("btop".into(), Window::Terminal, false));
    assert_eq!(
        command(&tools.entries[1]),
        ("wipe".into(), Window::None, true)
    );
}

#[test]
fn every_entry_has_its_own_address() {
    let (s, config) = machine();
    let root = menu::paged(&menu::build(&s, &config));
    let mut addresses: Vec<_> = find::all(&root).into_iter().map(|f| f.address).collect();
    for expected in [
        "system/shut-down",
        "system/power-mode/balanced",
        "nixos/generations/generation-79",
        "nixos/rebuild/switch",
    ] {
        assert!(
            addresses.iter().any(|a| a == expected),
            "{expected}: {addresses:?}"
        );
    }
    let count = addresses.len();
    addresses.sort();
    addresses.dedup();
    assert_eq!(addresses.len(), count);
}

#[test]
fn devices_with_the_same_name_or_none_still_have_addresses() {
    let (mut s, config) = machine();
    let device = |(i, label)| {
        serde_json::json!({"path": format!("/hci0/dev_{i}"), "address": "", "label": label,
            "connected": false, "audio": true})
    };
    let labels = ["Buds", "Buds", "", "…"];
    let devices: Vec<_> = labels.into_iter().enumerate().map(device).collect();
    s.bluetooth = serde_json::from_value(serde_json::json!({
        "adapters": [{"path": "/hci0", "label": "", "powered": true}],
        "devices": devices,
        "error": null
    }))
    .unwrap();
    let root = menu::build(&s, &config);
    let addresses: Vec<_> = find::all(&root).into_iter().map(|f| f.address).collect();
    let devices: Vec<_> = addresses
        .iter()
        .filter(|a| a.starts_with("bluetooth/"))
        .collect();
    assert_eq!(
        devices,
        [
            "bluetooth/buds",
            "bluetooth/buds-2",
            "bluetooth/hci0-dev-2",
            "bluetooth/hci0-dev-3",
            "bluetooth/turn-off"
        ]
    );
}

#[test]
fn generations_tell_what_a_rollback_would_change() {
    let (mut s, config) = machine();
    s.nix.generations[1].dirty = true;
    s.nix.generations[2].kernel = "6.18.54".into();
    let root = menu::build(&s, &config);
    let nixos = within(&root, "nixos").submenu().unwrap();
    let entries = &within(nixos, "nixos-generations")
        .submenu()
        .unwrap()
        .entries;
    let notes: Vec<_> = entries.iter().map(|e| e.note.as_str()).collect();
    assert_eq!(notes[0], "Load the scroll lock extension  ·  0000000");
    assert_eq!(notes[1], "Update the file picker  ·  0000000 + changes");
    assert_eq!(
        notes[2],
        "Pin dictation terms  ·  0000000  ·  Linux 6.18.54"
    );
}

#[test]
fn typing_finds_entries_by_name_synonym_and_letters() {
    let (s, config) = machine();
    let root = menu::paged(&menu::build(&s, &config));
    let best = |query: &str| {
        let found = find::search(&root, &menu::hidden(&s), query);
        assert!(found.best.len() <= 8 && found.count >= found.best.len());
        found.best.first().map(|e| e.name().to_string())
    };
    for (query, name) in [
        ("shut", "Shut down"),
        ("reboot", "Restart"),
        ("suspend", "Sleep"),
        ("shd", "Shut down"),
        ("balanced", "Balanced"),
        ("79", "Generation 79"),
        ("scroll lock", "Generation 80"),
        ("garbage", "Clean up"),
        ("btw", "I use NixOS, btw"),
    ] {
        assert_eq!(best(query).as_deref(), Some(name), "{query}");
    }
    assert_eq!(best("zzz"), None);
    assert_eq!(find::search(&root, &[], " ").best.len(), root.entries.len());
    let result = &find::search(&root, &[], "79").best[0];
    let steps: Vec<_> = find::steps(&result.id).collect();
    assert_eq!(steps, ["nixos", "nixos-generations", "79"]);
}

#[test]
fn packages_are_ranked_by_name_then_command_then_description() {
    let index = std::env::temp_dir().join(format!("ring-packages-{}", std::process::id()));
    std::fs::write(
        &index,
        "gitui\t0.27\tgitui\tBlazing fast terminal UI for Git\n\
         lazygit\t0.66\tlazygit\tSimple terminal UI for git commands\n\
         git\t2.51\tgit\tDistributed version control system\n\
         git-lfs\t3.7\t\tVersioning of large files\n\
         legit\t1.2\tlegit\tHelper scripts\n\
         rgx\t0.12\trgx\tRegex tester\n\
         ripgrep\t15.1\trg\tSearch tool, faster than Grep\n\
         yazi\t\t\t\n",
    )
    .unwrap();
    let packages = Packages::load(&index).unwrap();
    std::fs::remove_file(&index).unwrap();
    assert_eq!(packages.count(), 8);
    let names = |query: &str| -> Vec<_> {
        let found = packages.search(query);
        assert_eq!(found.count, found.best.len());
        found.best.into_iter().map(|e| e.label).collect()
    };
    assert_eq!(
        names("git"),
        ["git", "gitui", "git-lfs", "legit", "lazygit"]
    );
    assert_eq!(names("terminal git"), ["gitui", "lazygit"]);
    assert_eq!(names("GREP"), ["ripgrep"]);
    assert_eq!(names("rg")[..2], ["ripgrep", "rgx"]);
    assert_eq!(names("r")[..2], ["rgx", "ripgrep"]);
    let ripgrep = &packages.search("rg").best[0];
    assert_eq!(ripgrep.note, "rg  ·  Search tool, faster than Grep");
    assert!(names("nothing like it").is_empty());
    let suggested = packages.named(&["yazi".into(), "missing".into(), "git".into()]);
    assert_eq!(suggested.len(), 2);

    let git = &packages.search("git").best[0];
    assert_eq!(
        (&*git.status, &*git.note),
        ("2.51", "Distributed version control system")
    );
    let menu = git.submenu().unwrap();
    assert_eq!(labels(menu), ["Run", "Shell", "Look up"]);
    let shell = command(&menu.entries[1]);
    assert_eq!(
        shell,
        (
            "env NIXPKGS_ALLOW_UNFREE=1 nix shell --impure nixpkgs#git".into(),
            Window::Terminal,
            false
        )
    );
    assert_eq!(menu.entries[1].note, "$ nix shell nixpkgs#git");
}
