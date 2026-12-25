//! How the machine is doing right now, read from /proc and /sys.
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

/// Percentages are whole numbers, so that an idle machine does not look like news.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Vitals {
    pub host: String,
    pub kernel: String,
    /// Seconds since the machine started.
    pub uptime: u64,
    /// Processor use since the previous sample, unless that was too long ago.
    pub cpu: Option<u32>,
    /// Memory that programs cannot get without swapping.
    pub memory: Option<u32>,
    /// Degrees Celsius of the processor.
    pub temperature: Option<u32>,
    pub battery: Option<Battery>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Battery {
    pub percent: u32,
    pub flow: Flow,
    /// Seconds until it is full or empty.
    pub remaining: Option<u64>,
    /// Power going in or out, in tenths of a watt.
    pub deciwatts: u32,
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Flow {
    Charging,
    Draining,
    /// Plugged in, but full or held at a charge limit.
    #[default]
    Resting,
}

/// Older samples say nothing about the processor's use right now.
const RECENT: Duration = Duration::from_secs(10);

pub struct Sampler {
    root: PathBuf,
    /// When the processor counters were read, and its busy and total time.
    last: Option<(Instant, u64, u64)>,
}
impl Default for Sampler {
    fn default() -> Self {
        Self::new("/")
    }
}
impl Sampler {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            last: None,
        }
    }

    pub fn sample(&mut self) -> Vitals {
        let text = |path: &str| read(&self.root.join(path)).unwrap_or_default();
        let uptime = text("proc/uptime");
        let cpu = processor(&text("proc/stat"));
        let vitals = Vitals {
            host: text("proc/sys/kernel/hostname"),
            kernel: text("proc/sys/kernel/osrelease"),
            uptime: uptime
                .split('.')
                .next()
                .and_then(|seconds| seconds.parse().ok())
                .unwrap_or(0),
            cpu: cpu.zip(self.last).and_then(|((busy, total), last)| {
                let passed = total.checked_sub(last.2).filter(|passed| *passed > 0)?;
                (last.0.elapsed() < RECENT)
                    .then(|| percent(busy.saturating_sub(last.1) as f64, passed as f64))
            }),
            memory: memory(&text("proc/meminfo")),
            temperature: temperature(&self.root.join("sys/class/hwmon")),
            battery: battery(&self.root.join("sys/class/power_supply")),
        };
        self.last = cpu.map(|(busy, total)| (Instant::now(), busy, total));
        vitals
    }
}

fn read(path: &Path) -> Option<String> {
    Some(fs::read_to_string(path).ok()?.trim().into())
}
fn percent(part: f64, whole: f64) -> u32 {
    (100.0 * part / whole).round().clamp(0.0, 100.0) as u32
}

/// Busy and total processor time since the machine started.
fn processor(stat: &str) -> Option<(u64, u64)> {
    // user, nice, system, idle, iowait, irq, softirq, steal
    let times: Vec<u64> = stat
        .lines()
        .next()?
        .strip_prefix("cpu ")?
        .split_whitespace()
        .take(8)
        .filter_map(|time| time.parse().ok())
        .collect();
    let total: u64 = times.iter().sum();
    let idle = times.get(3)? + times.get(4)?;
    Some((total - idle, total))
}

fn memory(meminfo: &str) -> Option<u32> {
    let kilobytes = |name: &str| -> Option<f64> {
        let line = meminfo.lines().find_map(|line| line.strip_prefix(name))?;
        line.split_whitespace().next()?.parse().ok()
    };
    let total = kilobytes("MemTotal:")?;
    Some(percent(total - kilobytes("MemAvailable:")?, total))
}

fn temperature(sensors: &Path) -> Option<u32> {
    let sensors: Vec<_> = fs::read_dir(sensors).ok()?.flatten().collect();
    ["k10temp", "coretemp", "zenpower", "cpu_thermal", "thinkpad"]
        .iter()
        .find_map(|wanted| {
            let sensor = sensors
                .iter()
                .find(|sensor| read(&sensor.path().join("name")).as_deref() == Some(wanted))?;
            let millidegrees: f64 = read(&sensor.path().join("temp1_input"))?.parse().ok()?;
            Some((millidegrees / 1000.0).round().max(0.0) as u32)
        })
}

/// All batteries of the machine together, without those of mice and headsets.
fn battery(supplies: &Path) -> Option<Battery> {
    let (mut now, mut full, mut rate, mut watts) = (0.0, 0.0, 0.0, 0.0);
    let mut flow = Flow::Resting;
    for supply in fs::read_dir(supplies).ok()?.flatten() {
        let text = |name: &str| read(&supply.path().join(name));
        let number = |name: &str| -> Option<f64> { text(name)?.parse().ok() };
        if text("type").as_deref() != Some("Battery") || text("scope").as_deref() == Some("Device")
        {
            continue;
        }
        // Batteries report either energy and power, or charge and current.
        let volts = number("voltage_now").unwrap_or(0.0) / 1e6;
        if let (Some(energy), Some(capacity)) = (number("energy_now"), number("energy_full")) {
            let power = number("power_now").unwrap_or(0.0).abs();
            (now, full) = (now + energy, full + capacity);
            (rate, watts) = (rate + power, watts + power / 1e6);
        } else if let (Some(charge), Some(capacity)) = (number("charge_now"), number("charge_full"))
        {
            let current = number("current_now").unwrap_or(0.0).abs();
            (now, full) = (now + charge * volts, full + capacity * volts);
            (rate, watts) = (rate + current * volts, watts + current * volts / 1e6);
        } else if let Some(percent) = number("capacity") {
            (now, full) = (now + percent, full + 100.0);
        }
        match text("status").as_deref() {
            Some("Charging") => flow = Flow::Charging,
            Some("Discharging") if flow != Flow::Charging => flow = Flow::Draining,
            _ => {}
        }
    }
    let left = match flow {
        Flow::Charging => full - now,
        Flow::Draining => now,
        Flow::Resting => 0.0,
    };
    (full > 0.0).then(|| Battery {
        percent: percent(now, full),
        flow,
        // Next to no power means the estimate would be hours of noise.
        remaining: (flow != Flow::Resting && watts > 0.5)
            .then(|| (left.max(0.0) / rate * 3600.0) as u64),
        deciwatts: (watts * 10.0).round() as u32,
    })
}

/// A duration in its one or two largest units.
pub fn span(seconds: u64) -> String {
    let (minutes, hours, days) = (seconds / 60, seconds / 3600, seconds / 86_400);
    match (days, hours, minutes) {
        (0, 0, 0) => format!("{seconds} s"),
        (0, 0, _) => format!("{minutes} min"),
        (0, _, _) if minutes % 60 == 0 => format!("{hours} h"),
        (0, _, _) => format!("{hours} h {} min", minutes % 60),
        (1, _, _) => "1 day".into(),
        _ => format!("{days} days"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Machine(PathBuf);
    impl Machine {
        fn new(name: &str) -> Self {
            let root = std::env::temp_dir().join(format!("ring-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&root);
            Self(root)
        }
        fn write(&self, path: &str, text: &str) {
            let path = self.0.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, format!("{text}\n")).unwrap();
        }
        fn supply(&self, name: &str, values: &[(&str, &str)]) {
            for (key, value) in values {
                self.write(&format!("sys/class/power_supply/{name}/{key}"), value);
            }
        }
    }
    impl Drop for Machine {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn processor_use_covers_the_time_between_two_samples() {
        let machine = Machine::new("cpu");
        machine.write("proc/stat", "cpu  100 0 100 700 100 0 0 0 0 0\ncpu0 1 2 3");
        machine.write("proc/uptime", "7500.52 1234.5");
        machine.write("proc/meminfo", "MemTotal: 1000 kB\nMemAvailable: 640 kB");
        machine.write("sys/class/hwmon/hwmon0/name", "nvme");
        machine.write("sys/class/hwmon/hwmon0/temp1_input", "31000");
        machine.write("sys/class/hwmon/hwmon3/name", "k10temp");
        machine.write("sys/class/hwmon/hwmon3/temp1_input", "51875");
        let mut sampler = Sampler::new(&machine.0);
        let first = sampler.sample();
        assert_eq!(first.cpu, None, "one sample has nothing to compare with");
        assert_eq!((first.uptime, first.memory), (7500, Some(36)));
        assert_eq!(first.temperature, Some(52));
        assert!(first.battery.is_none());
        machine.write("proc/stat", "cpu  160 0 115 800 125 0 0 0 0 0");
        assert_eq!(sampler.sample().cpu, Some(38));
        assert_eq!(sampler.sample().cpu, None, "no time has passed");
    }

    #[test]
    fn batteries_add_up_and_those_of_other_devices_do_not_count() {
        let machine = Machine::new("battery");
        machine.supply("AC", &[("type", "Mains"), ("online", "0")]);
        let mouse = [
            ("type", "Battery"),
            ("scope", "Device"),
            ("capacity", "5"),
            ("status", "Discharging"),
        ];
        machine.supply("hid-mouse", &mouse);
        assert!(Sampler::new(&machine.0).sample().battery.is_none());
        machine.supply(
            "BAT0",
            &[
                ("type", "Battery"),
                ("status", "Discharging"),
                ("energy_now", "20000000"),
                ("energy_full", "40000000"),
                ("power_now", "10000000"),
            ],
        );
        let battery = |machine: &Machine| Sampler::new(&machine.0).sample().battery.unwrap();
        let draining = battery(&machine);
        assert_eq!((draining.percent, draining.flow), (50, Flow::Draining));
        assert_eq!((draining.remaining, draining.deciwatts), (Some(7200), 100));
        machine.supply("BAT0", &[("status", "Not charging"), ("power_now", "0")]);
        let resting = battery(&machine);
        assert_eq!((resting.flow, resting.remaining), (Flow::Resting, None));
        // The same battery described by charge and current.
        machine.supply(
            "BAT1",
            &[
                ("type", "Battery"),
                ("status", "Charging"),
                ("charge_now", "1000000"),
                ("charge_full", "2000000"),
                ("current_now", "1000000"),
                ("voltage_now", "10000000"),
            ],
        );
        let both = battery(&machine);
        assert_eq!((both.percent, both.flow), (50, Flow::Charging));
        assert_eq!(both.deciwatts, 100);
    }

    #[test]
    fn durations_read_like_someone_would_say_them() {
        let spoken = [
            (42, "42 s"),
            (240, "4 min"),
            (7200, "2 h"),
            (7980, "2 h 13 min"),
            (90_000, "1 day"),
            (900_000, "10 days"),
        ];
        for (seconds, text) in spoken {
            assert_eq!(span(seconds), text);
        }
    }
}
