//! The NixOS menu: rebuilds, generations, updates and packages.
use super::{Choice, Custom, Entry, Launch, Menu, Meter, Scope, Summary, Symbol, Window};
use super::{branch, custom, icon, join, menu};
use crate::{
    core::config::Nix,
    nix::{Generation, NixState, Repository, Running, age, ago, now},
};

/// Nothing on machines without system generations.
pub fn entry(s: &NixState, config: &Nix) -> Option<Entry> {
    let current = s
        .generations
        .iter()
        .find(|g| g.current)
        .or(s.generations.first());
    let current = current.filter(|_| config.enable)?;
    let mut entries = vec![];
    if !config.rebuild.is_empty() {
        entries.push(rebuild(s, &config.rebuild));
    }
    entries.push(generations(s, &config.rollback));
    if config.packages.is_some() {
        let find = Choice::Find(Scope::Packages);
        let entry = Entry::new("packages", "Packages", icon("package"), find)
            .status("Without installing")
            .detail("Try any package")
            .terms("comma shell run try install nixpkgs");
        entries.push(entry);
    }
    if let (Some(flake), false) = (&config.flake, s.inputs.is_empty()) {
        entries.push(updates(s, &config.update, &flake.to_string_lossy()));
    }
    if let Some(disk) = s.disk {
        let launch = Launch::new(&config.clean, Window::Hold);
        let mut entry = Entry::launch("clean", "Clean up", icon("trash"), launch)
            .status(format!("Disk {disk}% full"))
            .detail("Delete old generations")
            .terms("garbage collect gc store disk space");
        entry.meter = Some(Meter {
            alarming: disk >= 90,
            ..Meter::percent(disk)
        });
        entries.push(entry);
    }
    if !config.edit.is_empty() {
        let launch = Launch::new(&config.edit, Window::None);
        let entry = Entry::launch("edit", "Configuration", icon("code"), launch)
            .detail("Open it in the editor")
            .terms("edit flake dotfiles");
        entries.push(entry);
    }

    let running = s.running.as_ref();
    let menu = Menu {
        note: running.map_or_else(|| state(s), started),
        summary: Some(match running {
            Some(running) => progress(running),
            None => Summary {
                title: current.number.to_string(),
                detail: format!("NixOS {} {}", s.release, s.codename),
                meter: None,
            },
        }),
        ..menu("nixos", "NixOS", entries)
    };
    let turning = running.is_some();
    let mut entry = branch(menu, Symbol::Snowflake { turning })
        .status(match running {
            Some(_) => "Rebuilding…".into(),
            None => format!("Generation {}", current.number),
        })
        .detail("Rebuild, roll back, update")
        .terms("nix system flake");
    entry.meter = running.and_then(|running| progress(running).meter);
    Some(entry)
}

/// What the checkout has that the running system does not.
fn state(s: &NixState) -> String {
    let count = |n: usize, one: &str| match n {
        0 => String::new(),
        1 => format!("1 {one}"),
        n => format!("{n} {one}s"),
    };
    let facts = s.repository.as_ref().map_or(vec![], |r| {
        vec![
            count(r.ahead.unwrap_or(0), "commit")
                + if r.ahead > Some(0) { " to build" } else { "" },
            count(r.changes, "uncommitted change"),
        ]
    });
    match join(facts) {
        facts if facts.is_empty() => s
            .generations
            .iter()
            .find(|g| g.current)
            .map(subject)
            .unwrap_or_default(),
        facts => facts,
    }
}

fn clock(seconds: u64) -> String {
    format!("{}:{:02}", seconds / 60, seconds % 60)
}
fn started(running: &Running) -> String {
    format!("“{}” started {}", running.operation, ago(running.started))
}
/// How far a rebuild should be, going by how long it usually takes.
fn progress(running: &Running) -> Summary {
    let elapsed = now().saturating_sub(running.started);
    Summary {
        title: clock(elapsed),
        detail: match running.typical {
            Some(typical) => format!("Usually {}", clock(typical)),
            None => "Rebuilding".into(),
        },
        // It never claims to be done before it is.
        meter: running.typical.map(|typical| Meter {
            value: (elapsed as f64 / typical.max(1) as f64).min(0.97),
            alarming: false,
        }),
    }
}

fn rebuild(s: &NixState, ways: &[Custom]) -> Entry {
    let mut entries: Vec<_> = ways.iter().map(|way| custom(way, "rebuild")).collect();
    if s.running.is_some() {
        for entry in &mut entries {
            entry.enabled = false;
            entry.detail = "A rebuild is already running".into();
        }
    }
    let status = match (&s.running, &s.repository, &s.last) {
        (Some(_), ..) => "Running…".into(),
        (_, _, Some(last)) if !last.ok => "The last one failed".into(),
        (_, Some(Repository { ahead: Some(n), .. }), _) if *n > 0 => match n {
            1 => "1 new commit".into(),
            n => format!("{n} new commits"),
        },
        (_, Some(repository), _) if repository.changes > 0 => "Uncommitted changes".into(),
        (_, Some(_), _) => "Up to date".into(),
        _ => String::new(),
    };
    let menu = Menu {
        note: match (&s.running, &s.last) {
            (Some(running), _) => started(running),
            (None, Some(last)) => {
                let result = if last.ok { "finished" } else { "failed" };
                let when = ago(last.started + last.seconds);
                format!("Last {} {result} {when}", last.operation)
            }
            (None, None) => String::new(),
        },
        ..menu("nixos-rebuild", "Rebuild", entries)
    };
    let mut entry = branch(menu, icon("hammer"))
        .status(status)
        .detail("Build this configuration")
        .terms("switch nixos-rebuild nh build");
    if let Some(running) = &s.running {
        let elapsed = clock(now().saturating_sub(running.started));
        entry.detail = match running.typical {
            Some(typical) => format!("{elapsed} of about {}", clock(typical)),
            None => format!("{elapsed} so far"),
        };
        entry.meter = progress(running).meter;
    }
    entry
}

/// The commit that a generation was built from.
fn subject(generation: &Generation) -> String {
    let commit = generation.commit.as_deref().map(|commit| &commit[..7]);
    let changes = if generation.dirty { " + changes" } else { "" };
    join(vec![
        generation.subject.clone().unwrap_or_default(),
        commit
            .map(|commit| format!("{commit}{changes}"))
            .unwrap_or_default(),
    ])
}

fn generations(s: &NixState, rollback: &[String]) -> Entry {
    let current = s.current().map(|generation| &generation.kernel);
    let entries = s.generations.iter().map(|generation| {
        let number = generation.number.to_string();
        let mut command = rollback.to_vec();
        command.push(number.clone());
        let choice = if generation.current {
            Choice::Nothing
        } else {
            Choice::Launch {
                launch: Launch::new(&command, Window::Hold),
                confirm: false,
            }
        };
        let label = ago(generation.created);
        let mut entry = Entry::new(&number, &label, Symbol::Number(generation.number), choice);
        entry.active = generation.current;
        entry.enabled = true;
        entry.name = Some(format!("Generation {number}"));
        let kernel = if current == Some(&generation.kernel) {
            String::new()
        } else {
            format!("Linux {}", generation.kernel)
        };
        entry.note = join(vec![subject(generation), kernel]);
        entry.terms = format!("rollback {}", entry.note);
        entry
            .status(match (generation.current, generation.booted) {
                (true, _) => "Running",
                (false, true) => "Booted",
                _ => "",
            })
            .detail(if generation.current {
                format!("Linux {}", generation.kernel)
            } else {
                "Roll back to it".into()
            })
    });
    let menu = menu("nixos-generations", "Generations", entries.collect());
    branch(menu, icon("history"))
        .status(format!("{} to go back to", s.generations.len().max(1) - 1))
        .detail("See and undo changes")
        .terms("rollback history undo")
}

fn updates(s: &NixState, update: &[String], flake: &str) -> Entry {
    let command = |input: Option<&str>| {
        let mut command = update.to_vec();
        command.extend(input.map(Into::into));
        command.extend(["--flake".into(), flake.into()]);
        Launch::new(&command, Window::Hold)
    };
    let mut entries = vec![
        Entry::launch("all-inputs", "All inputs", icon("download"), command(None))
            .detail("Update the lock file"),
    ];
    entries.extend(s.inputs.iter().map(|input| {
        let launch = command(Some(&input.name));
        let id = format!("input-{}", input.name);
        Entry::launch(&id, &input.name, icon("branch"), launch)
            .status(old(input.modified))
            .detail("Update this input")
            .terms("update input")
    }));
    let first = &s.inputs[0];
    let menu = menu("nixos-inputs", "Updates", entries);
    branch(menu, icon("download"))
        .status(format!("{} {}", first.name, old(first.modified)))
        .detail("Move the flake's inputs")
        .terms("flake inputs lock upgrade")
}

fn old(modified: u64) -> String {
    format!("{} old", age(now().saturating_sub(modified)))
}

/// A package with the ways to use it without installing it.
pub fn package(name: &str, version: &str, program: &str, description: &str) -> Entry {
    let program = if program == name { "" } else { program };
    let note = join(vec![program.into(), description.into()]);
    let attribute = format!("nixpkgs#{name}");
    // Unfree packages are only allowed through the environment, which is impure.
    let nix = |verb: &str, window| {
        let command = ["nix", verb, "--impure", &attribute];
        Launch::new(
            &["env", "NIXPKGS_ALLOW_UNFREE=1"]
                .iter()
                .chain(&command)
                .collect::<Vec<_>>(),
            window,
        )
    };
    let search = format!("https://search.nixos.org/packages?query={name}");
    let entries = vec![
        Entry::launch("run", "Run", icon("play"), nix("run", Window::Hold))
            .note(format!("$ nix run {attribute}"))
            .detail("Start it once"),
        Entry::launch(
            "shell",
            "Shell",
            icon("terminal"),
            nix("shell", Window::Terminal),
        )
        .note(format!("$ nix shell {attribute}"))
        .detail("Open a shell with it"),
        Entry::launch(
            "look-up",
            "Look up",
            icon("globe"),
            Launch::new(&["xdg-open", &search], Window::None),
        )
        .note(&search)
        .detail("Open its page"),
    ];
    let menu = Menu {
        note: note.clone(),
        ..menu(&format!("package-{name}"), name, entries)
    };
    branch(menu, icon("package")).status(version).note(note)
}
