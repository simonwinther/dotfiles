pub mod audio;
pub mod battery;
pub mod clock;
pub mod cpu;
pub mod disk;
pub mod media;
pub mod mem;
pub mod network;
pub mod tray;
pub mod weather;
pub mod workspaces;

#[derive(Clone, Debug, Default)]
pub struct Data {
    pub cpu: Vec<f32>,
    pub memory: Option<mem::Memory>,
    pub disk: Option<disk::Disk>,
    pub battery: Option<battery::Battery>,
    pub audio: audio::Audio,
    pub microphone: audio::Audio,
    pub network: network::Network,
    pub media: media::Media,
    pub weather: weather::Weather,
    pub tray: Vec<tray::Item>,
}

pub enum Update {
    /// A menu command and the output that had focus when it arrived.
    Command(String, Option<String>),
    Shell(crate::shell::Reply),
    Prompt(crate::prompt::Request),
    Picker(std::sync::Arc<crate::picker::Request>, Option<String>),
    Cpu(Vec<f32>),
    Memory(Option<mem::Memory>),
    Disk(Option<disk::Disk>),
    Battery(Option<battery::Battery>),
    Audio(bool, audio::Audio),
    Network(network::Network),
    Media(media::Media),
    MediaArt(String, Option<std::sync::Arc<tiny_skia::Pixmap>>),
    NetworkSignals(std::collections::HashMap<String, i16>),
    Weather(weather::Weather),
    Tray(Vec<tray::Item>),
    Workspaces(String, Option<workspaces::Snapshot>),
}

/// What the visible views draw beyond the compact notch, which needs only
/// battery and Wi-Fi strength.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Demand {
    /// CPU, memory and disk usage.
    pub system: bool,
    /// Wi-Fi strength as a live number instead of four bars.
    pub signal: bool,
}

/// Starts, stops or paces samples as the visible views change.
pub struct Metrics {
    current: Demand,
    changes: std::sync::mpsc::Sender<Demand>,
}
impl Metrics {
    pub fn request(&mut self, demand: Demand) {
        if self.current != demand {
            self.current = demand;
            let _ = self.changes.send(demand);
        }
    }
}

/// Per-core CPU usage over the interval since the previous sample.
#[derive(Default)]
struct CpuSampler {
    previous: Vec<cpu::Times>,
    taken: Option<std::time::Instant>,
}
impl CpuSampler {
    fn sample(&mut self, now: std::time::Instant) -> Vec<f32> {
        let current = cpu::parse(&std::fs::read_to_string("/proc/stat").unwrap_or_default());
        let usage = cpu::usage(&self.previous, &current);
        self.previous = current;
        self.taken = Some(now);
        usage
    }
    /// When a newly shown view can first measure usage: at once, unless the
    /// baseline is so recent that it still needs the rest of its period.
    fn due(&self, now: std::time::Instant, period: std::time::Duration) -> std::time::Instant {
        self.taken.map_or(now, |taken| now.max(taken + period))
    }
}

fn sample_metrics(
    metrics: smithay_client_toolkit::reexports::calloop::channel::Sender<Update>,
    changes: std::sync::mpsc::Receiver<Demand>,
) {
    use std::sync::mpsc::RecvTimeoutError;
    use std::time::{Duration, Instant};
    const CPU: usize = 0;
    const MEMORY: usize = 1;
    const DISK: usize = 2;
    const BATTERY: usize = 3;
    const SIGNALS: usize = 4;
    const LIVE: Duration = Duration::from_secs(2);
    // Reading the signal queries the Wi-Fi driver. Four bars need it only as
    // often as the battery, so both share one wakeup.
    const IDLE: Duration = Duration::from_secs(10);
    let mut demand = Demand::default();
    let mut cpu = CpuSampler::default();
    let mut previous_signals = Default::default();
    let mut previous_battery = None;
    let now = Instant::now();
    // System samples pause while no view draws them.
    let mut deadlines = [None, None, None, Some(now), Some(now)];
    cpu.sample(now);
    loop {
        let now = Instant::now();
        for (task, deadline) in deadlines.iter_mut().enumerate() {
            if deadline.is_none_or(|deadline| now < deadline) {
                continue;
            }
            let period = match task {
                CPU => LIVE,
                MEMORY => Duration::from_secs(3),
                DISK => Duration::from_secs(30),
                SIGNALS if demand.signal => LIVE,
                _ => IDLE,
            };
            let update = match task {
                SIGNALS => {
                    let signals = network::signals();
                    (signals != previous_signals).then(|| {
                        previous_signals = signals.clone();
                        Update::NetworkSignals(signals)
                    })
                }
                CPU => Some(Update::Cpu(cpu.sample(now))),
                MEMORY => Some(Update::Memory(
                    std::fs::read_to_string("/proc/meminfo")
                        .ok()
                        .and_then(|s| mem::parse(&s)),
                )),
                DISK => Some(Update::Disk(disk::read())),
                BATTERY => {
                    let battery = battery::read();
                    (battery != previous_battery).then(|| {
                        previous_battery = battery.clone();
                        Update::Battery(battery)
                    })
                }
                _ => unreachable!("metrics task {task}"),
            };
            if let Some(update) = update
                && metrics.send(update).is_err()
            {
                return;
            }
            *deadline = Some(now + period);
        }
        let next = deadlines.iter().flatten().min().copied();
        match changes.recv_timeout(next.map_or(Duration::MAX, |next| {
            next.saturating_duration_since(Instant::now())
        })) {
            Ok(wanted) => {
                let now = Instant::now();
                if wanted.system != demand.system {
                    let start = wanted.system.then_some(now);
                    deadlines[CPU] = start.map(|now| cpu.due(now, LIVE));
                    deadlines[MEMORY] = start;
                    deadlines[DISK] = start;
                }
                if wanted.signal != demand.signal {
                    deadlines[SIGNALS] = if wanted.signal {
                        Some(now)
                    } else {
                        deadlines[BATTERY]
                    };
                }
                demand = wanted;
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

pub fn workers(
    sender: smithay_client_toolkit::reexports::calloop::channel::Sender<Update>,
    foreground: crate::theme::Color,
) -> (tray::Client, Metrics) {
    let metrics = sender.clone();
    let (changes, requested) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("bar-metrics".into())
        .spawn(move || sample_metrics(metrics, requested))
        .expect("metrics worker");
    let audio = sender.clone();
    audio::listen(move |mic, value| {
        let _ = audio.send(Update::Audio(mic, value));
    });
    let network = sender.clone();
    network::listen(move |value| {
        let _ = network.send(Update::Network(value));
    });
    media::listen(sender.clone());
    let weather = sender.clone();
    std::thread::Builder::new()
        .name("bar-weather".into())
        .spawn(move || {
            loop {
                if weather.send(Update::Weather(weather::read())).is_err() {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_secs(600));
            }
        })
        .expect("weather worker");
    let tray = tray::Client::new(foreground, move |items| {
        let _ = sender.send(Update::Tray(items));
    });
    (
        tray,
        Metrics {
            current: Demand::default(),
            changes,
        },
    )
}
