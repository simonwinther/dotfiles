//! Draws on a thread of its own, so that typing and dragging never wait for a formula.
use crate::engine::{Drawing, Engine, Job};
use plot_core::program::Stop;
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError},
    thread,
    time::{Duration, Instant},
};

/// How long a drawing may take before a newer request replaces it.
const PATIENCE: Duration = Duration::from_millis(250);
/// How long it may take at all.
pub const LONGEST: Duration = Duration::from_secs(10);
/// Formulas can be nested deeply. Memory that is not used is never really taken.
const STACK: usize = 64 << 20;

#[derive(Default)]
struct Desk {
    /// Only the latest request matters.
    job: Option<Job>,
    started: Option<Instant>,
    finished: Option<Finished>,
    closed: bool,
}
pub enum Finished {
    Drawing(Box<Drawing>),
    /// Drawing this sheet hit a bug. The window stays open and keeps the last picture.
    Failed,
    /// Drawing this sheet would take forever.
    Endless,
}
#[derive(Default)]
struct Shared {
    desk: Mutex<Desk>,
    posted: Condvar,
    done: Condvar,
    stop: Stop,
}
impl Shared {
    fn desk(&self) -> MutexGuard<'_, Desk> {
        self.desk.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

pub struct Worker {
    shared: Arc<Shared>,
}

impl Worker {
    /// `notify` runs on the worker's thread whenever a drawing is ready.
    pub fn new(notify: impl Fn() + Send + 'static) -> std::io::Result<Self> {
        let shared = Arc::new(Shared::default());
        let own = shared.clone();
        thread::Builder::new()
            .name("drawing".into())
            .stack_size(STACK)
            .spawn(move || run(&own, &notify))?;
        Ok(Self { shared })
    }

    pub fn post(&self, job: Job) {
        self.shared.desk().job = Some(job);
        self.shared.posted.notify_one();
        self.hurry();
    }

    /// Give up on a slow drawing, sooner when a newer one waits. Returns whether one still waits.
    pub fn hurry(&self) -> bool {
        let desk = self.shared.desk();
        let limit = if desk.job.is_some() {
            PATIENCE
        } else {
            LONGEST
        };
        if desk.started.is_some_and(|s| s.elapsed() > limit) {
            self.shared.stop.raise();
        }
        desk.job.is_some()
    }

    pub fn is_busy(&self) -> bool {
        let desk = self.shared.desk();
        desk.job.is_some() || desk.started.is_some()
    }

    /// The latest drawing, if one is ready soon enough.
    pub fn take(&self, patience: Duration) -> Option<Finished> {
        let mut desk = self.shared.desk();
        let until = Instant::now() + patience;
        while desk.finished.is_none() && (desk.job.is_some() || desk.started.is_some()) {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            desk = self
                .shared
                .done
                .wait_timeout(desk, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        desk.finished.take()
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.shared.desk().closed = true;
        self.shared.stop.raise();
        self.shared.posted.notify_one();
    }
}

fn run(shared: &Shared, notify: &dyn Fn()) {
    let mut engine = Engine::default();
    shared.stop.listen();
    loop {
        let mut desk = shared.desk();
        let job = loop {
            if desk.closed {
                return;
            }
            match desk.job.take() {
                Some(job) => break job,
                None => {
                    desk = shared
                        .posted
                        .wait(desk)
                        .unwrap_or_else(PoisonError::into_inner)
                }
            }
        };
        desk.started = Some(Instant::now());
        shared.stop.lower();
        drop(desk);
        let drawn = catch_unwind(AssertUnwindSafe(|| engine.draw(&job)));
        let mut desk = shared.desk();
        desk.started = None;
        match drawn {
            // A stopped drawing is incomplete.
            _ if shared.stop.is_raised() => {
                engine = Engine::default();
                if desk.job.is_none() {
                    desk.finished = Some(Finished::Endless);
                }
            }
            Ok(drawing) => desk.finished = Some(Finished::Drawing(Box::new(drawing))),
            Err(_) => {
                engine = Engine::default();
                desk.finished = Some(Finished::Failed);
            }
        }
        drop(desk);
        shared.done.notify_all();
        notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        engine::{Row, Stage},
        theme::Palette,
    };
    use plot_core::view::View;

    fn job(text: &str) -> Job {
        Job {
            rows: vec![Row::new(text)],
            stage: Stage::Plane(View::standard([300.0, 200.0])),
            size: [300.0, 200.0],
            density: 1.0,
            middle: [150.0, 100.0],
            rough: false,
            play: None,
            strong: vec![],
            palette: Palette::default(),
            fit: None,
        }
    }

    #[test]
    fn the_latest_request_wins_even_over_a_slow_one() {
        let worker = Worker::new(|| {}).unwrap();
        worker.post(job("x^2"));
        let Some(Finished::Drawing(drawing)) = worker.take(Duration::from_secs(5)) else {
            panic!()
        };
        assert_eq!(drawing.special.len(), 2, "a zero that is also the minimum");
        assert!(worker.take(Duration::ZERO).is_none());

        worker.post(job(
            "sum(sum(sum(i j k, i, 1, 9000), j, 1, 9000), k, 1, 9000)",
        ));
        assert!(worker.take(Duration::from_millis(100)).is_none());
        worker.post(job("sin(x)"));
        let start = Instant::now();
        while worker.hurry() && start.elapsed() < Duration::from_secs(5) {
            thread::sleep(Duration::from_millis(20));
        }
        let Some(Finished::Drawing(drawing)) = worker.take(Duration::from_secs(5)) else {
            panic!()
        };
        assert!(drawing.special.len() > 2);
        assert!(
            start.elapsed() < Duration::from_secs(1),
            "{:?}",
            start.elapsed()
        );
        assert!(!worker.is_busy());
    }
}
