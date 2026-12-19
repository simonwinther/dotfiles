//! Short-lived volume and brightness key handler. Keep desktopctl as the
//! general-purpose interface, including power management and saved levels.
use std::{
    env, fs,
    io::{self, Read, Write},
    os::unix::{net::UnixStream, process::CommandExt},
    path::Path,
    process::{Command, ExitCode},
    time::Duration,
};

fn control(program: &str) -> Command {
    let mut command = Command::new("timeout");
    command.args(["--kill-after=1s", "5s", program]);
    command
}

fn volume_command(mut stream: UnixStream, adjustment: &str) -> io::Result<Command> {
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    stream.set_write_timeout(Some(Duration::from_secs(5)))?;
    stream.write_all(b"j/activeworkspace")?;
    let mut reply = Vec::new();
    stream.take(1024 * 1024).read_to_end(&mut reply)?;
    let workspace: serde_json::Map<String, serde_json::Value> = serde_json::from_slice(&reply)?;
    let mut osd = control("swayosd-client");
    if let Some(name) = workspace
        .get("monitor")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
    {
        osd.args(["--monitor", name]);
    }
    osd.args(["--output-volume", adjustment]);
    Ok(osd)
}

fn level(device: &Path, name: &str) -> io::Result<u64> {
    fs::read_to_string(device.join(name))?
        .trim()
        .parse()
        .map_err(io::Error::other)
}

fn keyboard_target(current: u64, maximum: u64, adjustment: &str) -> io::Result<u64> {
    let step = (maximum / 10).max(1);
    match adjustment {
        "up" => Ok((current + step).min(maximum)),
        "down" => Ok(current.saturating_sub(step)),
        "cycle" => Ok((current + step) % (maximum + 1)),
        _ => Err(io::Error::other("invalid keyboard adjustment")),
    }
}

fn brightness(
    sys: &Path,
    kind: &str,
    adjustment: &str,
    run: impl Fn(&mut Command) -> io::Result<bool>,
) -> io::Result<()> {
    let keyboard = kind == "keyboard";
    let directory = sys.join(if keyboard { "leds" } else { "backlight" });
    let device = fs::read_dir(directory)?
        .filter_map(Result::ok)
        .filter(|entry| {
            !keyboard
                || entry
                    .file_name()
                    .to_string_lossy()
                    .contains("kbd_backlight")
        })
        .min_by_key(|entry| entry.file_name())
        .ok_or_else(|| io::Error::other(format!("No {kind} brightness device is available")))?;
    let path = device.path();
    let maximum = level(&path, "max_brightness")?;
    if maximum == 0 {
        return Err(io::Error::other("invalid maximum brightness"));
    }
    let value = if keyboard {
        keyboard_target(level(&path, "brightness")?, maximum, adjustment)?.to_string()
    } else {
        adjustment.to_owned()
    };
    let success = run(control("brightnessctl")
        .arg("-d")
        .arg(device.file_name())
        .args(["set", &value]))?;
    if !success {
        return Err(io::Error::other("brightnessctl failed"));
    }
    // Read back the applied level: drivers can quantize percentage steps.
    let percent = (100.0 * level(&path, "brightness")? as f64 / maximum as f64).round_ties_even();
    let icon = format!("{kind}-brightness-symbolic");
    run(control("swayosd-client").args([
        "--custom-icon",
        &icon,
        "--custom-progress",
        &format!("{:?}", percent / 100.0),
    ]))?;
    Ok(())
}

fn run() -> io::Result<()> {
    let args: Vec<_> = env::args().skip(1).collect();
    let [action, kind, value] = args.as_slice() else {
        return Err(io::Error::other(
            "expected an action, device and adjustment",
        ));
    };
    match (action.as_str(), kind.as_str()) {
        ("osd", "--output-volume") => {
            let runtime = env::var_os("XDG_RUNTIME_DIR")
                .ok_or_else(|| io::Error::other("missing runtime directory"))?;
            let signature = env::var_os("HYPRLAND_INSTANCE_SIGNATURE")
                .ok_or_else(|| io::Error::other("missing Hyprland session"))?;
            let socket = Path::new(&runtime)
                .join("hypr")
                .join(signature)
                .join(".socket.sock");
            Err(volume_command(UnixStream::connect(socket)?, value)?.exec())
        }
        ("brightness", "display" | "keyboard") => {
            brightness(Path::new("/sys/class"), kind, value, |cmd| {
                Ok(cmd.status()?.success())
            })
        }
        _ => Err(io::Error::other("unknown media key")),
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("desktop-media: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn volume_uses_the_active_monitor_without_shell_interpolation() {
        let (client, mut server) = UnixStream::pair().unwrap();
        server.write_all(br#"{"monitor":"DP-1 $(fake)"}"#).unwrap();
        server.shutdown(std::net::Shutdown::Write).unwrap();
        let cmd = volume_command(client, "-1").unwrap();
        let mut query = String::new();
        server.read_to_string(&mut query).unwrap();
        assert_eq!(query, "j/activeworkspace");
        assert_eq!(
            cmd.get_args().skip(2).collect::<Vec<_>>(),
            [
                "swayosd-client",
                "--monitor",
                "DP-1 $(fake)",
                "--output-volume",
                "-1"
            ]
        );
    }

    #[test]
    fn brightness_reads_the_applied_level_and_skips_osd_on_failure() {
        let sys = env::temp_dir().join(format!("media-test-{}", std::process::id()));
        fs::create_dir(&sys).unwrap();
        let device = sys.join("backlight/panel");
        fs::create_dir_all(&device).unwrap();
        fs::write(device.join("max_brightness"), "400\n").unwrap();
        let calls = std::cell::Cell::new(0);
        brightness(&sys, "display", "+5%", |cmd| {
            let args = cmd.get_args().skip(2).collect::<Vec<_>>();
            if calls.get() == 0 {
                assert_eq!(args, ["brightnessctl", "-d", "panel", "set", "+5%"]);
                fs::write(device.join("brightness"), "140\n")?;
            } else {
                assert_eq!(
                    args,
                    [
                        "swayosd-client",
                        "--custom-icon",
                        "display-brightness-symbolic",
                        "--custom-progress",
                        "0.35"
                    ]
                );
            }
            calls.set(calls.get() + 1);
            Ok(true)
        })
        .unwrap();
        assert_eq!(calls.get(), 2);
        assert!(
            brightness(&sys, "display", "5%-", |cmd| {
                assert_eq!(cmd.get_args().nth(2).unwrap(), "brightnessctl");
                Ok(false)
            })
            .is_err()
        );
        fs::remove_dir_all(sys).unwrap();
    }

    #[test]
    fn keyboard_steps_preserve_clamping_and_wrap() {
        assert_eq!(keyboard_target(1, 2, "up").unwrap(), 2);
        assert_eq!(keyboard_target(2, 2, "up").unwrap(), 2);
        assert_eq!(keyboard_target(2, 2, "cycle").unwrap(), 0);
        assert_eq!(keyboard_target(0, 2, "down").unwrap(), 0);
        assert_eq!(keyboard_target(97, 100, "cycle").unwrap(), 6);
        assert_eq!(keyboard_target(75, 100, "down").unwrap(), 65);
    }
}
