//! Pictures for the desktop's launcher, drawn while someone types a formula there.
//!
//! One process answers everything that is typed in a row, because loading the fonts takes longer
//! than drawing. Requests and answers are lines of JSON on its standard input and output.
use crate::{
    document::Sessions,
    engine::{Drawing, Job, Row, Stage},
    export::{self, Export, replace},
    fit::Fit,
    theme::Palette,
    worker::{Finished, Worker},
};
use anyhow::{Result, ensure};
use plot_core::{syntax, view::Spot, view::View};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{self, BufRead, Write},
    path::PathBuf,
    sync::mpsc::{self, RecvTimeoutError},
    thread,
    time::Duration,
};

/// How long to wait for more typing before the memory goes back to the system.
const IDLE: Duration = Duration::from_secs(20);
/// How often to look whether a formula takes too long.
const CHECK: Duration = Duration::from_millis(50);

#[derive(Clone, Debug, Deserialize)]
struct Request {
    id: u64,
    /// The formulas, or nothing for the last sheet.
    text: String,
    /// Where the picture goes. The one before it disappears.
    file: PathBuf,
    /// In pixels, before the scale.
    size: Spot,
    scale: f64,
    /// The color behind the picture, like "#000000".
    background: String,
}

#[derive(Debug, Default, PartialEq, Serialize)]
struct Answer {
    id: u64,
    /// Whether there is a new picture. Unfinished formulas keep the last one.
    drawn: bool,
    note: String,
    /// The note says what is wrong.
    problem: bool,
}

enum Event {
    Asked(Request),
    Finished,
    Closed,
}

impl Request {
    /// `aside` is how far the graph moves out of the legend's way.
    fn job(&self, aside: Spot) -> Result<Job> {
        ensure!(
            self.size.iter().all(|v| (50.0..=4096.0).contains(v))
                && (0.25..=8.0).contains(&self.scale),
            "Unusual size"
        );
        let (mut rows, mut stage) = (
            syntax::split(&self.text)
                .into_iter()
                .map(Row::new)
                .collect(),
            None,
        );
        if self.text.trim().is_empty()
            && let Some((_, sheet)) = Sessions::new().and_then(|s| s.recent().next())
        {
            stage = sheet.space().map(Stage::Space);
            rows = sheet.rows;
        }
        Ok(Job {
            rows,
            stage: stage.unwrap_or(Stage::Plane(View::standard(self.size))),
            size: self.size,
            density: self.scale,
            middle: self.middle(aside),
            rough: false,
            play: None,
            strong: vec![],
            palette: Palette::load_on(&self.background),
            fit: Some(Fit::First(None)),
        })
    }

    fn middle(&self, aside: Spot) -> Spot {
        [0, 1].map(|k| self.size[k] / 2.0 + aside[k])
    }

    fn answer(&self, drawing: &Drawing) -> Answer {
        let problem = drawing
            .lines
            .iter()
            .filter_map(|l| l.problem.as_ref())
            .find(|p| !p.unfinished);
        let note = match problem {
            Some(problem) => problem.message.clone(),
            None if !self.text.trim().is_empty() => String::new(),
            None if drawing.rows.is_empty() => "Type a formula, such as sin(x)/x".into(),
            None => "Last sheet".into(),
        };
        let drawn = drawing.lines.is_empty() || drawing.lines.iter().any(|l| l.problem.is_none());
        Answer {
            id: self.id,
            drawn,
            note,
            problem: problem.is_some(),
        }
    }

    fn save(&self, drawing: &Drawing, middle: Spot) -> Result<()> {
        let palette = Palette::load_on(&self.background);
        let (rows, stage) = (&drawing.rows[..], drawing.stage);
        let export = Export {
            rows,
            stage,
            size: self.size,
            scale: self.scale,
            middle,
            palette,
            pi: false,
            legend: true,
        };
        let mut data = vec![];
        export::png(&mut export.paint(drawing)?, &mut data)?;
        replace(&self.file, &data)
    }
}

/// Answer requests until nobody types anymore.
pub fn run() -> Result<()> {
    let (sender, events) = mpsc::channel();
    let finished = sender.clone();
    let worker = Worker::new(move || {
        let _ = finished.send(Event::Finished);
    })?;
    thread::Builder::new()
        .name("requests".into())
        .spawn(move || {
            for line in io::stdin().lock().lines() {
                let Some(request) = line.ok().and_then(|l| serde_json::from_str(&l).ok()) else {
                    break;
                };
                if sender.send(Event::Asked(request)).is_err() {
                    return;
                }
            }
            let _ = sender.send(Event::Closed);
        })?;
    let mut asked: Option<Request> = None;
    let mut shown: Option<PathBuf> = None;
    // The legend of the last picture tells where the middle of the next one belongs.
    let mut aside = [0.0; 2];
    let mut moved = false;
    loop {
        let answer = match events.recv_timeout(if asked.is_some() { CHECK } else { IDLE }) {
            Ok(Event::Asked(request)) => {
                worker.post(request.job(aside)?);
                asked = Some(request);
                moved = false;
                continue;
            }
            // Only the latest request still matters.
            Ok(Event::Finished) if worker.is_busy() => continue,
            Ok(Event::Finished) => {
                let (Some(finished), Some(request)) = (worker.take(Duration::ZERO), asked.take())
                else {
                    continue;
                };
                match finished {
                    Finished::Drawing(drawing) => {
                        let middle = export::middle(request.size, &drawing.lines, &drawing.rows);
                        if middle != request.middle(aside) && !moved {
                            aside = [0, 1].map(|k| middle[k] - request.size[k] / 2.0);
                            worker.post(request.job(aside)?);
                            asked = Some(request);
                            moved = true;
                            continue;
                        }
                        let answer = request.answer(&drawing);
                        if answer.drawn {
                            request.save(&drawing, middle)?;
                            if let Some(old) = shown
                                .replace(request.file)
                                .filter(|old| Some(old) != shown.as_ref())
                            {
                                let _ = fs::remove_file(old);
                            }
                        }
                        answer
                    }
                    Finished::Endless => failure(request.id, "This takes too long to draw"),
                    Finished::Failed => failure(request.id, "This could not be drawn"),
                }
            }
            Err(RecvTimeoutError::Timeout) if asked.is_some() => {
                worker.hurry();
                continue;
            }
            Ok(Event::Closed) | Err(_) => break,
        };
        let mut out = io::stdout().lock();
        serde_json::to_writer(&mut out, &answer)?;
        out.write_all(b"\n")?;
        out.flush()?;
    }
    if let Some(old) = shown {
        let _ = fs::remove_file(old);
    }
    Ok(())
}

fn failure(id: u64, note: &str) -> Answer {
    Answer {
        id,
        note: note.into(),
        problem: true,
        ..Answer::default()
    }
}
