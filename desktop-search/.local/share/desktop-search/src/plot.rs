//! Graphs of what is typed in the launcher. One plotter answers a whole burst of typing, because
//! starting it takes longer than drawing. It leaves by itself once nobody types anymore.
use crate::{
    backend::Backend,
    launch,
    protocol::{Activation, Item, Query},
};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::{
    io::{BufRead, BufReader, Write},
    os::unix::process::CommandExt,
    path::Path,
    process::{ChildStdin, Command, Stdio},
    sync::mpsc::{self, Receiver, RecvTimeoutError},
    time::{Duration, Instant},
};

/// The launcher gives up after five seconds.
const PATIENCE: Duration = Duration::from_secs(4);

/// How the launcher wants its picture, as the query's mode.
#[derive(Deserialize, Serialize)]
struct Look {
    size: [f64; 2],
    scale: f64,
    background: String,
}
#[derive(Serialize)]
struct Request<'a> {
    id: u64,
    text: &'a str,
    file: &'a Path,
    #[serde(flatten)]
    look: &'a Look,
}
#[derive(Deserialize)]
struct Answer {
    id: u64,
    drawn: bool,
    note: String,
    problem: bool,
}

struct Running {
    input: ChildStdin,
    answers: Receiver<Answer>,
}
#[derive(Default)]
pub struct Plotter {
    running: Option<Running>,
    asked: u64,
}

fn start() -> Result<Running> {
    let mut command = Command::new("plot");
    command
        .arg("--previews")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .process_group(0);
    unsafe {
        command.pre_exec(|| {
            crate::reset_child_signals();
            Ok(())
        });
    }
    let mut child = command.spawn().context("Plot is not installed")?;
    let (input, output) = (child.stdin.take().unwrap(), child.stdout.take().unwrap());
    let (sender, answers) = mpsc::channel();
    std::thread::Builder::new()
        .name("search-plotter".into())
        .stack_size(128 * 1024)
        .spawn(move || {
            for line in BufReader::new(output).lines() {
                let answer = line.ok().and_then(|line| serde_json::from_str(&line).ok());
                if answer.is_none_or(|answer| sender.send(answer).is_err()) {
                    let _ = child.kill();
                    break;
                }
            }
            let _ = child.wait();
        })?;
    Ok(Running { input, answers })
}

impl Plotter {
    fn ask(
        &mut self,
        text: &str,
        look: &Look,
        file: &Path,
        cancelled: &impl Fn() -> bool,
    ) -> Result<Option<Answer>> {
        let id = self.asked;
        let mut request = serde_json::to_vec(&Request {
            id,
            text,
            file,
            look,
        })?;
        request.push(b'\n');
        let deadline = Instant::now() + PATIENCE;
        // A plotter that is just leaving does not answer anymore, but a new one does.
        for _ in 0..2 {
            let running = match &mut self.running {
                Some(running) => running,
                none => none.insert(start()?),
            };
            let mut asked = running.input.write_all(&request).is_ok();
            while asked {
                if cancelled() {
                    return Ok(None);
                }
                match running.answers.recv_timeout(Duration::from_millis(5)) {
                    Ok(answer) if answer.id == id => return Ok(Some(answer)),
                    Ok(_) => {}
                    Err(RecvTimeoutError::Timeout) => {
                        ensure!(Instant::now() < deadline, "This takes too long to draw");
                    }
                    Err(RecvTimeoutError::Disconnected) => asked = false,
                }
            }
            self.running = None;
        }
        bail!("Plot stopped unexpectedly")
    }
}

pub fn query(backend: &Backend, query: &Query, cancelled: &impl Fn() -> bool) -> Result<Vec<Item>> {
    let text = query.query.trim();
    let mut item = Item {
        identifier: text.into(),
        text: text.into(),
        provider: "plot".into(),
        actions: vec!["open".into()],
        ..Default::default()
    };
    if !text.is_empty() {
        item.actions.push("copypicture".into());
    }
    if query.mode.is_empty() {
        return Ok(vec![item]);
    }
    let look = serde_json::from_str(&query.mode).context("Unknown picture format")?;
    let mut plotter = backend.plotter.lock().unwrap();
    if cancelled() {
        return Ok(vec![]);
    }
    plotter.asked += 1;
    // Every picture has its own name, so none is mistaken for the one before.
    let file = backend
        .paths
        .socket
        .with_file_name(format!("plot-{}.png", plotter.asked));
    match plotter.ask(text, &look, &file, cancelled) {
        Ok(None) => return Ok(vec![]),
        Ok(Some(answer)) => {
            item.subtext = answer.note;
            if answer.problem {
                item.state.push("problem".into());
            }
            if answer.drawn {
                item.preview = file.to_string_lossy().into_owned();
                item.preview_type = "image".into();
            }
        }
        Err(error) => {
            item.subtext = error.to_string();
            item.state.push("problem".into());
        }
    }
    Ok(vec![item])
}

pub fn activate(backend: &Backend, action: &Activation) -> Result<()> {
    let text = action.identifier.trim();
    match action.action.as_str() {
        "open" | "" => {
            let mut arguments = vec!["plot".to_owned()];
            // Without a formula, the last sheet opens again.
            if !text.is_empty() {
                arguments.extend(["--".to_owned(), text.to_owned()]);
            }
            launch::start(&arguments, &action.context)
        }
        "copypicture" => {
            let file = backend.paths.socket.with_file_name("plot-copy.png");
            let output = crate::process::output(
                Command::new("plot")
                    .args(["--width", "1600", "--height", "1000", "--scale", "2"])
                    .arg("--output")
                    .arg(&file)
                    .args(["--", text]),
                Duration::from_secs(12),
                64 * 1024,
                || false,
            )?;
            ensure!(output.status.success(), "This formula cannot be drawn");
            let copied = launch::copy_file(&file, "image/png");
            let _ = std::fs::remove_file(&file);
            copied
        }
        _ => bail!("Unsupported plot action"),
    }
}
