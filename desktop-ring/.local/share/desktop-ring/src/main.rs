use anyhow::{Context, Result, bail, ensure};
use desktop_ring::{
    core::{
        self, Action, Request, config,
        find::{self, Found},
        menu::{self, Choice, Menu},
    },
    monitors::Position,
};
use std::{
    io::{IsTerminal, Write},
    os::unix::{
        net::UnixStream,
        process::{CommandExt, ExitStatusExt},
    },
    process::{Command, ExitCode, ExitStatus, Stdio},
    time::{Duration, Instant, SystemTime},
};
use tokio::signal::unix::{SignalKind, signal};

const USAGE: &str = "\
desktop-ring menu [ENTRY]    open the ring, or one of its menus; again to close it
desktop-ring menu /          search the ring
desktop-ring menu ,          run a package without installing it
desktop-ring list            every entry with its address
desktop-ring run ENTRY       choose an entry, such as system/lock
desktop-ring status          everything the ring knows, as JSON
desktop-ring config          the configuration with its defaults, as JSON
desktop-ring layout left|right|below
desktop-ring cycle | rescan | daemon | action JSON
desktop-ring exec [--hold] -- COMMAND";

fn main() -> Result<ExitCode> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let arg = |i: usize| args.get(i).map(String::as_str);
    let action = match arg(0) {
        Some("daemon") => return daemon().map(|()| ExitCode::SUCCESS),
        Some("menu") => return open(arg(1).unwrap_or_default()).map(|()| ExitCode::SUCCESS),
        Some("list") => return list().map(|()| ExitCode::SUCCESS),
        Some("run") => {
            let entry = arg(1).context("run: which entry? See desktop-ring list")?;
            return choose(entry).map(|()| ExitCode::SUCCESS);
        }
        Some("exec") => return exec(&args[1..]),
        Some("config") => {
            println!("{}", serde_json::to_string_pretty(&config::load()?)?);
            return Ok(ExitCode::SUCCESS);
        }
        Some("status") => None,
        Some("rescan") => Some(Action::Rescan),
        Some("cycle") => Some(Action::Cycle),
        Some("layout") => Some(Action::Layout {
            position: match arg(1) {
                Some("left") => Position::Left,
                Some("right") => Position::Right,
                Some("below") => Position::Below,
                _ => bail!("layout: left, right, or below"),
            },
        }),
        Some("action") => {
            let json = arg(1).context("action requires a JSON argument")?;
            Some(serde_json::from_str(json)?)
        }
        _ => {
            println!("{USAGE}");
            return Ok(ExitCode::SUCCESS);
        }
    };
    let request = action.map_or(Request::Status, |action| Request::Act { action });
    let snapshot = core::request(&request)?;
    println!("{}", serde_json::to_string_pretty(&snapshot)?);
    Ok(ExitCode::SUCCESS)
}

fn daemon() -> Result<()> {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?
        .block_on(core::daemon(config::load()?))
}

/// Tell the waiting UI what to open, which toggles the ring when that is nothing. This
/// binary does not link GTK, so a key press reaches the UI within milliseconds. Without
/// a waiting UI, become one that exits when closed.
fn open(entry: &str) -> Result<()> {
    if let Ok(mut stream) = UnixStream::connect(core::menu_socket_path()?) {
        return Ok(stream.write_all(entry.as_bytes())?);
    }
    let ui = std::env::current_exe()?.with_file_name("desktop-ring-ui");
    let error = Command::new(&ui).arg(entry).exec();
    Err(error).with_context(|| format!("cannot start {}", ui.display()))
}

fn current() -> Result<Menu> {
    let snapshot = core::request(&Request::Status)?;
    Ok(menu::build(&snapshot, &config::load()?))
}

fn list() -> Result<()> {
    let root = current()?;
    let found = find::all(&root);
    let width = |found: &Found| found.address.chars().count();
    let width = found.iter().map(width).max().unwrap_or(0);
    let mut out = std::io::stdout().lock();
    for Found { entry, address, .. } in &found {
        let facts = [entry.status.as_str(), entry.note.as_str()];
        let facts: Vec<_> = facts.into_iter().filter(|fact| !fact.is_empty()).collect();
        // Closing the pipe early, as head does, is not a failure.
        if writeln!(out, "{address:width$}  {}", facts.join(", ")).is_err() {
            break;
        }
    }
    Ok(())
}

/// Do what choosing an entry in the ring does. Typing its address is the confirmation.
fn choose(address: &str) -> Result<()> {
    let root = current()?;
    let found = find::all(&root);
    let entry = found
        .iter()
        .find(|found| found.address == address)
        .with_context(|| format!("no entry {address:?}. See desktop-ring list"))?
        .entry;
    ensure!(
        entry.enabled,
        "{} is unavailable: {}",
        entry.name(),
        entry.detail
    );
    match &entry.choice {
        Choice::Run { action, .. } => core::request(&Request::Act {
            action: action.clone(),
        })
        .map(drop),
        Choice::Launch { launch, .. } => launch.start(&config::load()?),
        Choice::Open(_) | Choice::Arrange | Choice::Find(_) => open(address),
        Choice::Nothing => bail!("{} has nothing to run", entry.name()),
    }
}

/// When a program last read from this terminal, which takes someone who types.
fn last_input() -> Option<SystemTime> {
    std::fs::metadata("/dev/stdin")
        .and_then(|t| t.accessed())
        .ok()
}

/// Run a command in the ring's own terminal window: say what it is, keep the window open
/// for reading, and tell the desktop when something that took a while is done.
fn exec(args: &[String]) -> Result<ExitCode> {
    let split = args.iter().position(|a| a == "--").context(USAGE)?;
    let hold = args[..split].iter().any(|a| a == "--hold");
    let command = &args[split + 1..];
    let (program, arguments) = command.split_first().context(USAGE)?;
    let title = core::launch::typed(command);
    println!("\x1b[1;34m❄\x1b[0m \x1b[1m{title}\x1b[0m\n");
    let (started, before) = (Instant::now(), last_input());
    let status = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async {
            // Ctrl+C is for the command. This only has to outlive it.
            let _interrupt = signal(SignalKind::interrupt())?;
            let mut child = tokio::process::Command::new(program)
                .args(arguments)
                .spawn()?;
            child.wait().await
        });
    let elapsed = started.elapsed();
    let interrupt = SignalKind::interrupt().as_raw_value();
    let interrupted = |status: &ExitStatus| {
        status.signal() == Some(interrupt) || status.code() == Some(128 + interrupt)
    };
    let ok = status.as_ref().is_ok_and(ExitStatus::success);
    let stopped = status.as_ref().is_ok_and(interrupted);
    let (color, result) = match &status {
        Ok(_) if ok => (32, "Done".into()),
        Ok(_) if stopped => (33, "Stopped".into()),
        Ok(status) => (31, format!("Failed ({status})")),
        Err(error) => (31, format!("Cannot run {program}: {error}")),
    };
    let time = elapsed.as_secs();
    let result = format!("{result} after {}:{:02}", time / 60, time % 60);
    if elapsed > Duration::from_secs(15) && hold && !stopped {
        let urgency = if ok { "normal" } else { "critical" };
        let _ = Command::new("notify-send")
            .args([
                "--app-name=Desktop Ring",
                "--urgency",
                urgency,
                &result,
                &title,
            ])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    // Whoever typed into it knows how it ended. Other failures have to stay readable.
    let known = ok || stopped || last_input() != before;
    if hold || !known {
        print!("\n\x1b[1;{color}m{result}\x1b[0m. Press Enter to close.");
        std::io::stdout().flush()?;
        if std::io::stdin().is_terminal() {
            let _ = std::io::stdin().read_line(&mut String::new());
        }
    }
    let code = status.ok().and_then(|s| s.code()).unwrap_or(1);
    Ok(ExitCode::from(u8::try_from(code).unwrap_or(1)))
}
