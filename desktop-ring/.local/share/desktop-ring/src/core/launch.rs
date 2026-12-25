//! Starting programs and terminal commands from the ring.
use super::config::Config;
use anyhow::{Context, Result};
use std::process::{Command, Stdio};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Launch {
    pub command: Vec<String>,
    pub window: Window,
}
/// Where a command shows what it does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Window {
    /// Nowhere, or in a window of its own.
    None,
    /// In a terminal that closes with it, unless it fails.
    Terminal,
    /// In a terminal that stays open for reading its output.
    Hold,
}
impl Launch {
    pub fn new(command: &[impl AsRef<str>], window: Window) -> Self {
        Self {
            command: command.iter().map(|word| word.as_ref().into()).collect(),
            window,
        }
    }

    /// The whole command line. `ring` is this program, which keeps terminals open.
    fn arguments(&self, config: &Config, ring: &str) -> Vec<String> {
        let mut arguments = config.launcher.clone();
        if self.window != Window::None {
            arguments.extend(config.terminal.iter().cloned());
            arguments.extend([ring.into(), "exec".into()]);
            if self.window == Window::Hold {
                arguments.push("--hold".into());
            }
            arguments.push("--".into());
        }
        arguments.extend(self.command.iter().cloned());
        arguments
    }

    pub fn start(&self, config: &Config) -> Result<()> {
        let ring = std::env::current_exe()?.with_file_name("desktop-ring");
        let arguments = self.arguments(config, &ring.to_string_lossy());
        let (program, arguments) = arguments.split_first().context("nothing to start")?;
        let mut child = Command::new(program)
            .args(arguments)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .spawn()
            .with_context(|| format!("Cannot start {program}"))?;
        // Collect its exit status, so that it does not linger as a zombie.
        std::thread::spawn(move || child.wait());
        Ok(())
    }
}

/// A command as someone would type it.
pub fn typed(command: &[impl AsRef<str>]) -> String {
    let plain = |c: char| c.is_ascii_alphanumeric() || "-_./:=,@%+#~".contains(c);
    let quoted: Vec<_> = command
        .iter()
        .map(|word| match word.as_ref() {
            word if !word.is_empty() && word.chars().all(plain) => word.into(),
            word => format!("'{}'", word.replace('\'', r"'\''")),
        })
        .collect();
    quoted.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_leave_the_rings_service_and_terminals_stay_when_asked() {
        let config = Config::default();
        let line = |command: &[&str], window| {
            typed(&Launch::new(command, window).arguments(&config, "/bin/desktop-ring"))
        };
        assert_eq!(line(&["gimp"], Window::None), "uwsm-app -- gimp");
        let terminal = "uwsm-app -- xdg-terminal-exec --app-id=TUI.float -e /bin/desktop-ring exec";
        assert_eq!(
            line(&["btop"], Window::Terminal),
            format!("{terminal} -- btop")
        );
        assert_eq!(
            line(&["nh", "os", "switch"], Window::Hold),
            format!("{terminal} --hold -- nh os switch")
        );
    }

    #[test]
    fn typed_commands_quote_only_what_a_shell_would_split() {
        assert_eq!(typed(&["nix", "run", "nixpkgs#sl"]), "nix run nixpkgs#sl");
        assert_eq!(typed(&["sh", "-c", "a; b"]), "sh -c 'a; b'");
        assert_eq!(typed(&["echo", "it's", ""]), r"echo 'it'\''s' ''");
    }
}
