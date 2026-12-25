//! What NixOS knows about this machine: its generations and the commits behind them, how
//! old the flake's inputs are, and whether a rebuild is running.
use crate::core::config;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NixState {
    /// "26.05" and "Yarara".
    pub release: String,
    pub codename: String,
    /// The newest first. Empty on other distributions.
    pub generations: Vec<Generation>,
    pub inputs: Vec<Input>,
    pub repository: Option<Repository>,
    /// The kernel that runs after a restart, when that changes the booted system.
    pub restart: Option<String>,
    /// How full the file system of the store is, in percent.
    pub disk: Option<u32>,
    pub last: Option<Rebuild>,
    pub running: Option<Running>,
}
impl NixState {
    pub fn current(&self) -> Option<&Generation> {
        self.generations.iter().find(|g| g.current)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Generation {
    pub number: u32,
    /// When it was built, in seconds since 1970.
    pub created: u64,
    pub kernel: String,
    /// The configuration's commit, and its first line where the checkout knows it.
    pub commit: Option<String>,
    pub subject: Option<String>,
    /// It was built from more than that commit.
    pub dirty: bool,
    pub current: bool,
    pub booted: bool,
}

/// A flake input that `nix flake update` can move.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Input {
    pub name: String,
    pub modified: u64,
}

/// The checkout that this machine is built from.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Repository {
    pub changes: usize,
    /// Commits that the running system does not have yet.
    pub ahead: Option<usize>,
}

/// One line of the log that nixos-rebuild-desktop and nh share.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Rebuild {
    pub operation: String,
    pub started: u64,
    pub seconds: u64,
    pub ok: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Running {
    pub operation: String,
    pub started: u64,
    /// How many seconds the same operation usually takes.
    pub typical: Option<u64>,
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| time.as_secs())
}

fn log() -> PathBuf {
    config::base("XDG_STATE_HOME", ".local/state").join("nixos-rebuild/times.csv")
}

/// Read everything anew. This starts Git, so it does not belong on an event loop.
pub fn discover(config: &config::Nix) -> NixState {
    let run = Path::new("/run");
    let mut generations = generations(Path::new("/nix/var/nix/profiles"), run);
    if generations.is_empty() {
        return NixState::default();
    }
    let (release, codename) = release(&text(Path::new("/etc/os-release")));
    let flake = config.flake.as_deref();
    let history = history(&text(&log()));
    NixState {
        release,
        codename,
        repository: flake.and_then(|flake| repository(flake, &mut generations)),
        inputs: flake.map_or(vec![], |flake| inputs(&text(&flake.join("flake.lock")))),
        restart: restart(run),
        disk: disk(Path::new("/nix/store")),
        running: running(Path::new("/proc"), &history),
        last: history.into_iter().next_back(),
        generations,
    }
}

/// Look for a rebuild only, which is cheap enough to repeat while the ring is open.
pub fn rebuilding() -> Option<Running> {
    let proc = Path::new("/proc");
    // The log only matters once there is something to compare it with.
    running(proc, &[]).and_then(|_| running(proc, &history(&text(&log()))))
}

fn text(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_default()
}

fn release(os_release: &str) -> (String, String) {
    let value = |name: &str| {
        let line = os_release.lines().find_map(|line| line.strip_prefix(name));
        line.unwrap_or_default().trim_matches('"').to_string()
    };
    let mut codename = value("VERSION_CODENAME=");
    if let Some(first) = codename.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    (value("VERSION_ID="), codename)
}

fn generations(profiles: &Path, run: &Path) -> Vec<Generation> {
    let system = |name: &str| fs::canonicalize(run.join(name)).ok();
    let (current, booted) = (system("current-system"), system("booted-system"));
    let selected = fs::read_link(profiles.join("system")).ok();
    let mut found: Vec<_> = fs::read_dir(profiles)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|link| {
            let name = link.file_name().into_string().ok()?;
            let number = name.strip_prefix("system-")?.strip_suffix("-link")?;
            let path = fs::canonicalize(link.path()).ok()?;
            let created = link.metadata().ok()?.modified().ok()?;
            let commit = commit(&text(&path.join("sw/bin/nixos-version")));
            let generation = Generation {
                number: number.parse().ok()?,
                created: created.duration_since(UNIX_EPOCH).ok()?.as_secs(),
                kernel: kernel(&path).unwrap_or_default(),
                dirty: commit.as_ref().is_some_and(|(_, dirty)| *dirty),
                commit: commit.map(|(hash, _)| hash),
                ..Default::default()
            };
            Some((
                selected.as_deref() == Some(Path::new(&name)),
                path,
                generation,
            ))
        })
        .collect();
    // Rebuilding without changes gives several generations the same system. The profile's
    // own choice represents it, and otherwise the newest.
    found
        .sort_by_key(|(selected, _, generation)| std::cmp::Reverse((*selected, generation.number)));
    let index = |system: &Option<PathBuf>| {
        let system = system.as_ref()?;
        found.iter().position(|(_, path, _)| path == system)
    };
    let (current, booted) = (index(&current), index(&booted));
    if let Some(i) = current {
        found[i].2.current = true;
    }
    if let Some(i) = booted {
        found[i].2.booted = true;
    }
    let mut generations: Vec<_> = found.into_iter().map(|(.., g)| g).collect();
    generations.sort_by_key(|g| std::cmp::Reverse(g.number));
    generations
}

/// The version in a link such as `/nix/store/…-linux-zen-6.18.3/bzImage`.
fn kernel(system: &Path) -> Option<String> {
    let link = fs::read_link(system.join("kernel")).ok()?;
    let package = link.parent()?.file_name()?.to_str()?;
    let (_, name) = package.split_once("-linux-")?;
    Some(name[name.find(|c: char| c.is_ascii_digit())?..].into())
}

/// The configuration's revision, which NixOS writes into its version command, and whether
/// the checkout had changes on top of it.
fn commit(version_command: &str) -> Option<(String, bool)> {
    let (_, rest) = version_command.split_once(r#""configurationRevision":""#)?;
    let hash: String = rest.chars().take_while(char::is_ascii_hexdigit).collect();
    let dirty = rest[hash.len()..].starts_with("-dirty");
    (hash.len() >= 40).then_some((hash, dirty))
}

fn restart(run: &Path) -> Option<String> {
    let (booted, current) = (run.join("booted-system"), run.join("current-system"));
    let changed = ["kernel", "initrd", "kernel-modules"].iter().any(|part| {
        let link = |system: &Path| fs::canonicalize(system.join(part)).ok();
        matches!((link(&booted), link(&current)), (Some(a), Some(b)) if a != b)
    });
    changed.then(|| kernel(&current).unwrap_or_default())
}

fn disk(path: &Path) -> Option<u32> {
    let space = rustix::fs::statvfs(path).ok()?;
    let used = space.f_blocks.checked_sub(space.f_bfree)?;
    // Like df, leave out what only root may fill.
    let usable = (used + space.f_bavail).max(1);
    Some((100 * used).div_ceil(usable) as u32)
}

fn git(repository: &Path, args: &[&str]) -> Option<String> {
    let output = Command::new("git")
        // Reading must never hold the index lock while a commit needs it.
        .arg("--no-optional-locks")
        .arg("-C")
        .arg(repository)
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    output.status.success().then_some(text)
}

/// Inspect the checkout, and name the generations after their commits.
fn repository(flake: &Path, generations: &mut [Generation]) -> Option<Repository> {
    let log = git(flake, &["log", "-n", "1000", "--format=%H%x09%s"])?;
    let commits: Vec<_> = log.lines().filter_map(|l| l.split_once('\t')).collect();
    let subjects: HashMap<_, _> = commits.iter().copied().collect();
    for generation in generations.iter_mut() {
        let subject = generation.commit.as_deref().and_then(|c| subjects.get(c));
        generation.subject = subject.map(|s| (*s).into());
    }
    let running = generations.iter().find(|g| g.current);
    let running = running.and_then(|g| g.commit.as_deref());
    Some(Repository {
        changes: git(flake, &["status", "--porcelain"])?.lines().count(),
        ahead: running.and_then(|commit| commits.iter().position(|(hash, _)| *hash == commit)),
    })
}

/// The inputs that an update can move: nixpkgs, then the others from the oldest on.
fn inputs(lock: &str) -> Vec<Input> {
    let lock: serde_json::Value = serde_json::from_str(lock).unwrap_or_default();
    let nodes = &lock["nodes"];
    let root = lock["root"].as_str().unwrap_or("root");
    let direct = nodes[root]["inputs"].as_object();
    let mut inputs: Vec<_> = direct
        .into_iter()
        .flatten()
        .filter_map(|(name, node)| {
            // Inputs that follow another one are lists, and a pinned revision stays put.
            let node = &nodes[node.as_str()?];
            let pinned = node["original"].get("rev").is_some();
            (!pinned).then_some(Input {
                name: name.clone(),
                modified: node["locked"]["lastModified"].as_u64()?,
            })
        })
        .collect();
    inputs.sort_by_key(|input| (input.name != "nixpkgs", input.modified));
    inputs
}

fn history(csv: &str) -> Vec<Rebuild> {
    csv.lines()
        .filter_map(|line| {
            let mut fields = line.split(',');
            Some(Rebuild {
                started: unix_time(fields.next()?)?,
                operation: fields.next()?.into(),
                seconds: fields.next()?.parse().ok()?,
                ok: fields.next()? == "0",
            })
        })
        .collect()
}

/// Seconds since 1970 of a UTC time such as `2026-12-23T17:04:34Z`.
fn unix_time(iso: &str) -> Option<u64> {
    let number = |from: usize, to: usize| iso.get(from..to)?.parse::<i64>().ok();
    let (year, month, day) = (number(0, 4)?, number(5, 7)?, number(8, 10)?);
    // Counting years from March puts leap days last.
    let (year, month) = if month > 2 {
        (year, month - 3)
    } else {
        (year - 1, month + 9)
    };
    let leap_days = year / 4 - year / 100 + year / 400;
    let days = 365 * year + leap_days + (153 * month + 2) / 5 + day - 1 - 719_468;
    let time = number(11, 13)? * 3600 + number(14, 16)? * 60 + number(17, 19)?;
    (days * 86_400 + time).try_into().ok()
}

/// The median duration of the latest successful runs.
fn typical(history: &[Rebuild], operation: &str) -> Option<u64> {
    let median = |operation: &str| {
        let mut recent: Vec<_> = history
            .iter()
            .rev()
            // The shortest ones had nothing to build.
            .filter(|r| r.ok && r.operation == operation && r.seconds >= 5)
            .take(7)
            .map(|r| r.seconds)
            .collect();
        recent.sort_unstable();
        recent.get(recent.len() / 2).copied()
    };
    match operation {
        // nh is logged as a build followed by its activation.
        "switch" | "test" | "boot" => Some(median("build")? + median("activate").unwrap_or(0)),
        "update" => median("update").or_else(|| median("build")),
        other => median(other),
    }
}

fn running(proc: &Path, history: &[Rebuild]) -> Option<Running> {
    let uptime: f64 = text(&proc.join("uptime"))
        .split_whitespace()
        .next()?
        .parse()
        .ok()?;
    let (elapsed, operation) = fs::read_dir(proc)
        .ok()?
        .flatten()
        .filter(|entry| entry.file_name().as_encoded_bytes()[0].is_ascii_digit())
        .filter_map(|entry| {
            let process = entry.path();
            let command = fs::read(process.join("cmdline")).ok()?;
            let command = String::from_utf8_lossy(&command);
            let arguments: Vec<_> = command.split('\0').collect();
            let (script, operation) = operation(&arguments)?;
            // The script waits for Enter once it is done, but gives its lock back first.
            if script && fs::read_link(process.join("fd/9")).is_err() {
                return None;
            }
            // The name in parentheses may contain spaces; the start time is field 22.
            let stat = text(&process.join("stat"));
            let ticks = stat.rsplit_once(')')?.1.split_whitespace().nth(19)?;
            let started = ticks.parse::<f64>().ok()? / 100.0;
            Some(((uptime - started).max(0.0) as u64, operation.to_string()))
        })
        .max()?;
    Some(Running {
        typical: typical(history, &operation),
        started: now().saturating_sub(elapsed),
        operation,
    })
}

/// What a command line rebuilds, if it is one, and whether it is nixos-rebuild-desktop.
fn operation<'a>(arguments: &[&'a str]) -> Option<(bool, &'a str)> {
    fn name(path: &str) -> &str {
        path.rsplit('/').next().unwrap_or(path)
    }
    // Both are shell scripts, so their interpreter may come first.
    let shell = arguments
        .first()
        .is_some_and(|first| matches!(name(first), "bash" | "sh"));
    let arguments = &arguments[usize::from(shell)..];
    let verb = |argument: &&&str| {
        matches!(
            **argument,
            "build" | "switch" | "boot" | "test" | "update" | "activate"
        )
    };
    match name(arguments.first()?) {
        "nixos-rebuild-desktop" => Some((true, arguments.get(1).filter(verb).unwrap_or(&"build"))),
        "nh" => {
            let os = arguments.iter().position(|argument| *argument == "os")?;
            Some((false, arguments.get(os + 1).filter(verb)?))
        }
        _ => None,
    }
}

/// "2 days ago", for a time in seconds since 1970.
pub fn ago(time: u64) -> String {
    match now().saturating_sub(time) {
        0..60 => "just now".into(),
        seconds => format!("{} ago", age(seconds)),
    }
}
/// How long something has existed, in its largest unit.
pub fn age(seconds: u64) -> String {
    let count = |n: u64, unit: &str| format!("{n} {unit}{}", if n == 1 { "" } else { "s" });
    match seconds {
        0..3600 => format!("{} min", seconds / 60),
        3600..86_400 => count(seconds / 3600, "hour"),
        86_400..1_209_600 => count(seconds / 86_400, "day"),
        1_209_600..5_184_000 => count(seconds / 604_800, "week"),
        _ => count(seconds / 2_592_000, "month"),
    }
}

/// How often to look again while a ring is open.
pub const PULSE: Duration = Duration::from_secs(2);

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    struct Folder(PathBuf);
    impl Folder {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!("ring-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
        fn write(&self, path: &str, content: &str) {
            let path = self.0.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, content).unwrap();
        }
        /// A built system as it looks in the store.
        fn system(&self, name: &str, kernel: &str, commit: &str) -> PathBuf {
            let system = format!("store/{name}-nixos-system");
            let revision = format!(r#"{{"configurationRevision":"{commit}","nixosVersion":"x"}}"#);
            self.write(&format!("{system}/sw/bin/nixos-version"), &revision);
            let image = format!("store/abc-linux-{kernel}/bzImage");
            self.write(&image, "");
            symlink(self.0.join(image), self.0.join(&system).join("kernel")).unwrap();
            self.0.join(system)
        }
    }
    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn generations_know_their_kernel_commit_and_role() {
        let folder = Folder::new("generations");
        let hash = "18dac0bc630adfe6b044935575d16a3a1aad553b";
        let old = folder.system("old", "6.18.3", "");
        let new = folder.system("new", "zen-6.18.9", &format!("{hash}-dirty"));
        fs::create_dir_all(folder.0.join("run")).unwrap();
        fs::create_dir_all(folder.0.join("profiles")).unwrap();
        let link = |target: &Path, name: &str| symlink(target, folder.0.join(name)).unwrap();
        link(&old, "profiles/system-9-link");
        link(&new, "profiles/system-10-link");
        // Rebuilt without changes, then rolled back to the first of the two.
        link(&new, "profiles/system-11-link");
        link(Path::new("system-10-link"), "profiles/system");
        link(&old, "profiles/other-3-link");
        link(&new, "run/current-system");
        link(&old, "run/booted-system");
        let found = generations(&folder.0.join("profiles"), &folder.0.join("run"));
        let numbers: Vec<_> = found.iter().map(|g| g.number).collect();
        assert_eq!(
            numbers,
            [11, 10, 9],
            "the newest first, by number and not by name"
        );
        let roles: Vec<_> = found.iter().map(|g| (g.current, g.booted)).collect();
        assert_eq!(roles, [(false, false), (true, false), (false, true)]);
        assert_eq!(found[1].kernel, "6.18.9");
        assert_eq!(found[1].commit.as_deref(), Some(hash));
        assert!(found[1].dirty);
        assert_eq!((found[2].commit.as_ref(), found[2].dirty), (None, false));
        assert_eq!(restart(&folder.0.join("run")).as_deref(), Some("6.18.9"));
    }

    #[test]
    fn a_checkout_names_generations_and_counts_what_is_missing() {
        let folder = Folder::new("checkout");
        let run = |args: &[&str]| {
            let identity = ["-c", "user.name=T", "-c", "user.email=t@example.org"];
            let all: Vec<_> = identity.iter().chain(args).copied().collect();
            git(&folder.0, &all).unwrap_or_else(|| panic!("git {args:?}"))
        };
        if git(&folder.0, &["init", "--quiet"]).is_none() {
            return; // Git is not installed.
        }
        run(&["commit", "--quiet", "--allow-empty", "-m", "Add the ring"]);
        let commit = run(&["rev-parse", "HEAD"]).trim().to_string();
        run(&["commit", "--quiet", "--allow-empty", "-m", "Polish it"]);
        folder.write("flake.nix", "{ }");
        let mut generations = [
            Generation {
                current: true,
                commit: Some(commit),
                ..Default::default()
            },
            Generation {
                commit: Some("0".repeat(40)),
                ..Default::default()
            },
        ];
        let state = repository(&folder.0, &mut generations).unwrap();
        assert_eq!((state.changes, state.ahead), (1, Some(1)));
        assert_eq!(generations[0].subject.as_deref(), Some("Add the ring"));
        assert_eq!(generations[1].subject, None);
    }

    #[test]
    fn only_inputs_that_can_move_are_offered() {
        let lock = r#"{"root": "root", "nodes": {
            "root": {"inputs": {"disko": "disko", "hyprland": "hyprland", "nixpkgs": "nixpkgs_2",
                "shared": ["disko", "nixpkgs"], "old": "old"}},
            "disko": {"locked": {"lastModified": 300}, "original": {"repo": "disko"}},
            "old": {"locked": {"lastModified": 100}, "original": {"ref": "main"}},
            "hyprland": {"locked": {"lastModified": 200}, "original": {"rev": "efb5"}},
            "nixpkgs_2": {"locked": {"lastModified": 400}, "original": {"ref": "nixos-26.05"}}}}"#;
        let names: Vec<_> = inputs(lock).into_iter().map(|i| i.name).collect();
        assert_eq!(names, ["nixpkgs", "old", "disko"]);
        assert!(inputs("").is_empty());
    }

    #[test]
    fn the_rebuild_log_gives_times_and_a_typical_duration() {
        let log = "2026-12-13T19:10:55Z,build,0,1,nh\n\
            2026-12-13T19:11:06Z,build,114,0,nh\n\
            2026-12-13T19:13:00Z,activate,25,0,nh\n\
            2026-12-17T15:06:19Z,build,3,0\n\
            2026-12-19T22:48:20Z,build,103,0\n\
            2026-12-23T16:04:27Z,build,709,0\n\
            broken line\n\
            2026-12-23T17:04:34Z,update,424,1\n";
        let history = history(log);
        assert_eq!(history.len(), 7);
        let last = history.last().unwrap();
        assert_eq!((last.started, last.ok), (1_798_045_474, false));
        assert_eq!(typical(&history, "build"), Some(114));
        assert_eq!(typical(&history, "switch"), Some(139));
        assert_eq!(
            typical(&history, "update"),
            Some(114),
            "falls back to builds"
        );
        assert_eq!(unix_time("2024-02-29T00:00:00Z"), Some(1_709_164_800));
    }

    #[test]
    fn rebuilds_are_recognized_by_their_command_line() {
        let script = "/nix/store/x/bin/nixos-rebuild-desktop";
        for (arguments, expected) in [
            (vec!["nh", "os", "switch", "--ask"], Some((false, "switch"))),
            (
                vec!["bash", "/bin/nh", "-v", "os", "test"],
                Some((false, "test")),
            ),
            (vec!["/bin/bash", script, "update"], Some((true, "update"))),
            (vec![script, ""], Some((true, "build"))),
            (vec!["nh", "os", "info"], None),
            (vec!["nh", "search", "build"], None),
            (vec!["rg", "nh", "os", "switch"], None),
            (vec!["vim", script], None),
        ] {
            assert_eq!(operation(&arguments), expected, "{arguments:?}");
        }
    }

    #[test]
    fn a_running_rebuild_is_found_until_it_waits_for_enter() {
        let folder = Folder::new("proc");
        folder.write("uptime", "1000.00 1.0");
        folder.write("77/cmdline", "bash\0/bin/nixos-rebuild-desktop\0build\0");
        // Field 22 is the start in hundredths of a second after the boot.
        let fields: Vec<_> = (3..30).map(|n| (n * 100).to_string()).collect();
        let stat = format!("77 (nixos rebuild) d) {}", fields.join(" "));
        folder.write("77/stat", &stat.replace(" 2200 ", " 94000 "));
        assert_eq!(running(&folder.0, &[]), None, "it no longer holds its lock");
        folder.write("77/fd/x", "");
        symlink("/run/rebuild.lock", folder.0.join("77/fd/9")).unwrap();
        let found = running(&folder.0, &[]).unwrap();
        assert_eq!(found.operation, "build");
        assert!((59..=61).contains(&(now() - found.started)));
    }

    #[test]
    fn ages_use_their_largest_unit() {
        for (seconds, text) in [
            (90, "1 min"),
            (3600, "1 hour"),
            (170_000, "1 day"),
            (400_000, "4 days"),
            (3_456_000, "5 weeks"),
            (12_000_000, "4 months"),
        ] {
            assert_eq!(age(seconds), text);
        }
    }

    #[test]
    fn the_release_comes_with_its_name() {
        let text = "NAME=NixOS\nVERSION_CODENAME=yarara\nVERSION_ID=\"26.05\"\n";
        assert_eq!(release(text), ("26.05".into(), "Yarara".into()));
        assert_eq!(release(""), (String::new(), String::new()));
    }
}
