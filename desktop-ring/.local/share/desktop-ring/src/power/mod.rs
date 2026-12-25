use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::time::Duration;
use tokio::process::Command;
use zbus::{Connection, Proxy};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PowerAction {
    Lock,
    Sleep,
    Logout,
    Restart,
    Shutdown,
}
impl PowerAction {
    pub fn label(self) -> &'static str {
        match self {
            Self::Lock => "Lock",
            Self::Sleep => "Sleep",
            Self::Logout => "Log out",
            Self::Restart => "Restart",
            Self::Shutdown => "Shut down",
        }
    }
    /// The same commands as the desktop's system menu.
    fn command(self) -> (&'static str, &'static [&'static str]) {
        match self {
            Self::Lock => ("systemctl", &["--user", "start", "desktop-lock.service"]),
            Self::Sleep => ("systemctl", &["--no-block", "suspend"]),
            Self::Logout => ("uwsm", &["stop"]),
            Self::Restart => ("systemctl", &["reboot"]),
            Self::Shutdown => ("systemctl", &["poweroff"]),
        }
    }
}

/// How power-profiles-daemon balances speed against heat and battery life.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Profile {
    PowerSaver,
    Balanced,
    Performance,
}
impl Profile {
    pub const ALL: [Self; 3] = [Self::Performance, Self::Balanced, Self::PowerSaver];
    pub fn label(self) -> &'static str {
        match self {
            Self::PowerSaver => "Power saver",
            Self::Balanced => "Balanced",
            Self::Performance => "Performance",
        }
    }
    fn name(self) -> &'static str {
        match self {
            Self::PowerSaver => "power-saver",
            Self::Balanced => "balanced",
            Self::Performance => "performance",
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PowerState {
    pub available: bool,
    pub can_suspend: bool,
    pub error: Option<String>,
    /// The active profile, and those that this hardware supports.
    #[serde(default)]
    pub profile: Option<Profile>,
    #[serde(default)]
    pub profiles: Vec<Profile>,
}

pub type Inhibitor = (String, String, String, String, u32, u32);

async fn logind(connection: &Connection) -> Result<Proxy<'_>> {
    Ok(Proxy::new(
        connection,
        "org.freedesktop.login1",
        "/org/freedesktop/login1",
        "org.freedesktop.login1.Manager",
    )
    .await?)
}

pub async fn discover() -> PowerState {
    let result: Result<String> = tokio::time::timeout(Duration::from_secs(3), async {
        let connection = Connection::system().await?;
        Ok(logind(&connection).await?.call("CanSuspend", &()).await?)
    })
    .await
    .context("Sleep capability query timed out")
    .and_then(|r| r);
    let (profile, profiles) = profiles().await;
    let state = PowerState {
        profile,
        profiles,
        ..Default::default()
    };
    match result {
        Ok(capability) => PowerState {
            available: true,
            can_suspend: matches!(capability.as_str(), "yes" | "challenge"),
            error: (!matches!(capability.as_str(), "yes" | "challenge"))
                .then(|| "Sleep is unavailable for this session".into()),
            ..state
        },
        Err(e) => PowerState {
            error: Some(format!("Sleep: {e}")),
            ..state
        },
    }
}

async fn profiles_daemon(connection: &Connection) -> Result<Proxy<'_>> {
    Ok(Proxy::new(
        connection,
        "org.freedesktop.UPower.PowerProfiles",
        "/org/freedesktop/UPower/PowerProfiles",
        "org.freedesktop.UPower.PowerProfiles",
    )
    .await?)
}

/// The active and the supported profiles. Machines without the daemon have none.
pub async fn profiles() -> (Option<Profile>, Vec<Profile>) {
    type Properties = Vec<std::collections::HashMap<String, zbus::zvariant::OwnedValue>>;
    let read = async {
        let connection = Connection::system().await?;
        let proxy = profiles_daemon(&connection).await?;
        let active: String = proxy.get_property("ActiveProfile").await?;
        let supported: Properties = proxy.get_property("Profiles").await?;
        let supported: Vec<String> = supported
            .into_iter()
            .filter_map(|mut profile| profile.remove("Profile")?.try_into().ok())
            .collect();
        let known = |name: &str| Profile::ALL.into_iter().find(|p| p.name() == name);
        let all = Profile::ALL.into_iter();
        anyhow::Ok((
            known(&active),
            all.filter(|p| supported.iter().any(|name| name == p.name()))
                .collect(),
        ))
    };
    match tokio::time::timeout(Duration::from_secs(3), read).await {
        Ok(Ok(profiles)) => profiles,
        _ => Default::default(),
    }
}

pub async fn set_profile(profile: Profile) -> Result<()> {
    tokio::time::timeout(Duration::from_secs(5), async {
        let connection = Connection::system().await?;
        let proxy = profiles_daemon(&connection).await?;
        proxy.set_property("ActiveProfile", profile.name()).await?;
        Ok(())
    })
    .await
    .context("The power profile did not change in time")?
}

pub fn has_sleep_guard(inhibitors: &[Inhibitor], pid: u32) -> bool {
    pid != 0
        && inhibitors.iter().any(|(what, _, _, mode, _, owner)| {
            *owner == pid && mode == "delay" && what.split(':').any(|s| s == "sleep")
        })
}

pub async fn prepare() -> Result<()> {
    tokio::time::timeout(Duration::from_secs(8), async {
        let connection = Connection::system().await?;
        check_on(&connection, std::ffi::OsStr::new("systemctl")).await
    })
    .await
    .context("Sleep protection check timed out")?
}

pub async fn run(action: PowerAction) -> Result<()> {
    // Authentication may require user input. The daemon runs this off its event
    // loop after acknowledging the selection so the exclusive menu can close.
    tokio::time::timeout(Duration::from_secs(120), async {
        if action == PowerAction::Sleep {
            let connection = Connection::system().await?;
            return suspend_on(&connection, std::ffi::OsStr::new("systemctl")).await;
        }
        let (program, args) = action.command();
        execute(std::ffi::OsStr::new(program), args).await
    })
    .await
    .context("Authorization timed out")?
}

async fn execute(program: &std::ffi::OsStr, args: &[&str]) -> Result<()> {
    let output = Command::new(program)
        .kill_on_drop(true)
        .args(args)
        .output()
        .await
        .with_context(|| format!("Cannot run {}", program.display()))?;
    ensure!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr).trim()
    );
    Ok(())
}

async fn check_on(connection: &Connection, systemctl: &std::ffi::OsStr) -> Result<()> {
    let proxy = logind(connection).await?;
    let capability: String = proxy.call("CanSuspend", &()).await?;
    ensure!(
        matches!(capability.as_str(), "yes" | "challenge"),
        "Sleep is unavailable"
    );
    // Require the existing session daemon's actual logind inhibitor, not merely
    // a running locker process. Hypridle releases it on Wayland lock notification.
    let output = Command::new(systemctl)
        .kill_on_drop(true)
        .args([
            "--user",
            "show",
            "--property=MainPID",
            "--value",
            "desktop-hypridle.service",
        ])
        .output()
        .await
        .context("Cannot inspect sleep protection")?;
    ensure!(output.status.success(), "Cannot inspect sleep protection");
    let pid = String::from_utf8(output.stdout)?
        .trim()
        .parse()
        .unwrap_or(0);
    let inhibitors: Vec<Inhibitor> = proxy.call("ListInhibitors", &()).await?;
    ensure!(
        has_sleep_guard(&inhibitors, pid),
        "Sleep protection is not ready; check desktop-hypridle.service before retrying"
    );
    Ok(())
}

async fn suspend_on(connection: &Connection, systemctl: &std::ffi::OsStr) -> Result<()> {
    check_on(connection, systemctl).await?;
    execute(systemctl, PowerAction::Sleep.command().1).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader, Write},
        process::{Child, Stdio},
        sync::{Arc, Mutex},
    };

    struct Bus(Child, std::path::PathBuf);
    impl Drop for Bus {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
            let _ = std::fs::remove_dir_all(&self.1);
        }
    }
    struct Login(Arc<Mutex<(String, Vec<Inhibitor>)>>);
    #[zbus::interface(name = "org.freedesktop.login1.Manager")]
    impl Login {
        fn can_suspend(&self) -> String {
            self.0.lock().unwrap().0.clone()
        }
        fn list_inhibitors(&self) -> Vec<Inhibitor> {
            self.0.lock().unwrap().1.clone()
        }
    }

    /// Leaves the writing to another process. Tests that start programs meanwhile would
    /// inherit a file opened here, and Linux refuses to run files open for writing.
    fn script(path: &std::path::Path, text: &str) {
        let mut writer = std::process::Command::new("install")
            .args(["-m", "700", "/dev/stdin"])
            .arg(path)
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        let mut input = writer.stdin.take().unwrap();
        input.write_all(text.as_bytes()).unwrap();
        drop(input);
        assert!(writer.wait().unwrap().success());
    }

    #[tokio::test]
    async fn dbus_guard_and_capability_gate_the_real_command_path() {
        tokio::time::timeout(Duration::from_secs(10), exercise_private_bus())
            .await
            .expect("private logind fixture timed out");
    }

    async fn exercise_private_bus() {
        let folder = std::env::temp_dir().join(format!("ring-power-{}", std::process::id()));
        std::fs::create_dir(&folder).unwrap();
        let config = folder.join("bus.conf");
        std::fs::write(&config, r#"<busconfig><type>session</type><listen>unix:tmpdir=/tmp</listen><auth>EXTERNAL</auth><policy context="default"><allow send_destination="*"/><allow eavesdrop="true"/><allow own="*"/></policy></busconfig>"#).unwrap();
        let mut child = std::process::Command::new("dbus-daemon")
            .arg(format!("--config-file={}", config.display()))
            .args(["--nofork", "--print-address=1"])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut address = String::new();
        BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut address)
            .unwrap();
        let _bus = Bus(child, folder.clone());
        let state = Arc::new(Mutex::new(("yes".into(), vec![])));
        let _server = zbus::connection::Builder::address(address.trim())
            .unwrap()
            .name("org.freedesktop.login1")
            .unwrap()
            .serve_at("/org/freedesktop/login1", Login(state.clone()))
            .unwrap()
            .build()
            .await
            .unwrap();
        let client = zbus::connection::Builder::address(address.trim())
            .unwrap()
            .build()
            .await
            .unwrap();
        let binary = folder.join("systemctl");
        let marker = folder.join("suspend-requested");
        let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".into());
        script(
            &binary,
            &format!(
                "#!{shell}\ncase \"$*\" in\n'--user show --property=MainPID --value desktop-hypridle.service') echo 42;;\n'--no-block suspend') echo requested > '{}' ;;\n*) exit 9;;\nesac\n",
                marker.display()
            ),
        );
        assert!(
            suspend_on(&client, binary.as_os_str())
                .await
                .unwrap_err()
                .to_string()
                .contains("Sleep protection")
        );
        assert!(!marker.exists());
        state.lock().unwrap().1 = vec![(
            "sleep".into(),
            "hypridle".into(),
            "locking".into(),
            "delay".into(),
            1001,
            42,
        )];
        state.lock().unwrap().0 = "no".into();
        assert!(
            suspend_on(&client, binary.as_os_str())
                .await
                .unwrap_err()
                .to_string()
                .contains("unavailable")
        );
        assert!(!marker.exists());
        state.lock().unwrap().0 = "challenge".into();
        suspend_on(&client, binary.as_os_str()).await.unwrap();
        assert_eq!(std::fs::read_to_string(marker).unwrap(), "requested\n");
        script(
            &binary,
            &format!(
                "#!{shell}\ncase \"$1\" in --user) echo 42;; *) echo denied >&2; exit 1;; esac\n"
            ),
        );
        assert!(
            suspend_on(&client, binary.as_os_str())
                .await
                .unwrap_err()
                .to_string()
                .contains("denied")
        );
    }
    #[test]
    fn sleep_requires_the_session_daemons_delay_inhibitor() {
        let guard = (
            "sleep:idle".into(),
            "hypridle".into(),
            "Lock before sleep".into(),
            "delay".into(),
            1001,
            42,
        );
        assert!(has_sleep_guard(std::slice::from_ref(&guard), 42));
        assert!(!has_sleep_guard(std::slice::from_ref(&guard), 43));
        assert!(!has_sleep_guard(std::slice::from_ref(&guard), 0));
        assert!(!has_sleep_guard(&[], 42));
        for (what, mode) in [("idle", "delay"), ("sleep", "block")] {
            let mut other = guard.clone();
            other.0 = what.into();
            other.3 = mode.into();
            assert!(!has_sleep_guard(&[other], 42));
        }
    }
}
