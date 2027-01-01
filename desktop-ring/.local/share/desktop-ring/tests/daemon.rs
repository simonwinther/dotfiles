//! The service as a whole, with every module that needs hardware or a desktop turned off.
use std::{
    path::PathBuf,
    process::{Child, Command, Stdio},
    thread::sleep,
    time::{Duration, Instant},
};

const RING: &str = env!("CARGO_BIN_EXE_desktop-ring");

struct Service {
    root: PathBuf,
    process: Child,
}
impl Service {
    fn start() -> Self {
        let root = std::env::temp_dir().join(format!("ring-daemon-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let modules = r#"{"monitors":false,"audio":false,"bluetooth":false,"power":false}"#;
        std::fs::write(root.join("ring.json"), modules).unwrap();
        let process = Self::command(&root, "daemon").spawn().unwrap();
        Self { root, process }
    }
    fn command(root: &PathBuf, verb: &str) -> Command {
        let mut command = Command::new(RING);
        command
            .arg(verb)
            .env("XDG_RUNTIME_DIR", root)
            .env("XDG_STATE_HOME", root)
            .env("DESKTOP_RING_CONFIG", root.join("ring.json"))
            .stderr(Stdio::null());
        command
    }
    fn uptime(&self) -> Option<u64> {
        let output = Self::command(&self.root, "status").output().unwrap();
        let state: serde_json::Value = serde_json::from_slice(&output.stdout).ok()?;
        state["vitals"]["uptime"].as_u64()
    }
}
impl Drop for Service {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn uptime() -> u64 {
    let text = std::fs::read_to_string("/proc/uptime").unwrap();
    text.split('.').next().unwrap().parse().unwrap()
}

#[test]
fn asking_once_gets_the_present_state_without_anyone_opening_the_ring() {
    let service = Service::start();
    let deadline = Instant::now() + Duration::from_secs(10);
    while service.uptime().is_none() {
        assert!(Instant::now() < deadline, "the service does not answer");
        sleep(Duration::from_millis(20));
    }
    sleep(Duration::from_millis(1100));
    let before = uptime();
    let answer = service.uptime().unwrap();
    assert!(
        (before..=uptime()).contains(&answer),
        "{answer} is not {before}"
    );
}
