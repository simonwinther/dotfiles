//! Clipboard actions share one worker. Bound the pipe transfer and exit together.
use anyhow::{Result, ensure};
use std::{
    io::{self, Read, Write},
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd},
        unix::process::CommandExt,
    },
    process::{Child, Command, ExitStatus, Stdio},
    time::{Duration, Instant},
};

pub(super) fn run(
    command: &mut Command,
    input: Option<&[u8]>,
    timeout: Duration,
) -> Result<Vec<u8>> {
    // The bar blocks its own stop signals. wl-copy outlives this call and has to
    // receive them, or stopping the bar waits for it until the timeout.
    unsafe {
        command.pre_exec(|| {
            let mut none = std::mem::zeroed();
            libc::sigemptyset(&mut none);
            libc::sigprocmask(libc::SIG_SETMASK, &none, std::ptr::null_mut());
            Ok(())
        });
    }
    let mut child = command
        .process_group(0)
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(if input.is_none() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stderr(Stdio::null())
        .spawn()?;
    let result = communicate(&mut child, input, Instant::now() + timeout);
    if result.is_err() {
        // The unreaped leader still owns this process group. On success leave
        // wl-copy's background owner alive so the receiver can read the data.
        unsafe { libc::kill(-(child.id() as i32), libc::SIGKILL) };
        let _ = child.wait();
    }
    let (status, output) = result?;
    ensure!(status.success(), "Clipboard helper failed ({status})");
    Ok(output)
}

fn communicate(
    child: &mut Child,
    input: Option<&[u8]>,
    deadline: Instant,
) -> io::Result<(ExitStatus, Vec<u8>)> {
    let mut output = Vec::new();
    if let Some(mut bytes) = input {
        transfer(
            child.stdin.take().unwrap(),
            libc::POLLOUT,
            deadline,
            |pipe| {
                if bytes.is_empty() {
                    return Ok(true);
                }
                let written = pipe.write(bytes)?;
                if written == 0 {
                    return Err(io::ErrorKind::WriteZero.into());
                }
                bytes = &bytes[written..];
                Ok(bytes.is_empty())
            },
        )?;
    } else {
        let mut buffer = [0; 8192];
        transfer(
            child.stdout.take().unwrap(),
            libc::POLLIN,
            deadline,
            |pipe| {
                let count = pipe.read(&mut buffer)?;
                if output.len() + count > 4 * 1024 * 1024 {
                    return Err(io::Error::other("Hyprland reply exceeds 4 MiB"));
                }
                output.extend_from_slice(&buffer[..count]);
                Ok(count == 0)
            },
        )?;
    }
    // EOF can precede exit. Wait for the process itself without adding a
    // fixed delay to each focus check, copy and paste.
    let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, child.id() as libc::pid_t, 0) };
    if fd >= 0 {
        // SAFETY: a successful pidfd_open returns a new owned descriptor.
        let exit = unsafe { OwnedFd::from_raw_fd(fd as i32) };
        wait_ready(&exit, libc::POLLIN, deadline)?;
    } else {
        // Older kernels and restricted sandboxes may not support pidfds.
        while child.try_wait()?.is_none() {
            std::thread::sleep(remaining(deadline)?.min(Duration::from_millis(5)));
        }
    }
    Ok((child.wait()?, output))
}

fn remaining(deadline: Instant) -> io::Result<Duration> {
    deadline
        .checked_duration_since(Instant::now())
        .ok_or_else(|| io::Error::new(io::ErrorKind::TimedOut, "Clipboard helper timed out"))
}

fn transfer<P: AsRawFd>(
    mut pipe: P,
    events: i16,
    deadline: Instant,
    mut step: impl FnMut(&mut P) -> io::Result<bool>,
) -> io::Result<()> {
    let fd = pipe.as_raw_fd();
    // SAFETY: this is our end of a new child pipe, owned until transfer returns.
    if unsafe { libc::fcntl(fd, libc::F_SETFL, libc::O_NONBLOCK) } < 0 {
        return Err(io::Error::last_os_error());
    }
    loop {
        remaining(deadline)?;
        match step(&mut pipe) {
            Ok(true) => return Ok(()),
            Ok(false) => continue,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                wait_ready(&pipe, events, deadline)?;
            }
            Err(error) => return Err(error),
        }
    }
}

fn wait_ready(fd: &impl AsRawFd, events: i16, deadline: Instant) -> io::Result<()> {
    let mut poll = libc::pollfd {
        fd: fd.as_raw_fd(),
        events,
        revents: 0,
    };
    loop {
        let millis = remaining(deadline)?.as_millis().clamp(1, i32::MAX as u128) as i32;
        // SAFETY: poll references one initialized descriptor on this stack.
        let ready = unsafe { libc::poll(&mut poll, 1, millis) };
        if ready > 0 {
            return Ok(());
        }
        if ready < 0 {
            let error = io::Error::last_os_error();
            if error.kind() != io::ErrorKind::Interrupted {
                return Err(error);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shell(script: &str) -> Command {
        let mut command = Command::new("/bin/sh");
        command.args(["-c", script]);
        command
    }

    #[test]
    fn helpers_can_be_stopped_when_the_caller_blocks_signals() {
        let block = |how| unsafe {
            let mut signals = std::mem::zeroed();
            libc::sigemptyset(&mut signals);
            libc::sigaddset(&mut signals, libc::SIGTERM);
            libc::pthread_sigmask(how, &signals, std::ptr::null_mut());
        };
        block(libc::SIG_BLOCK);
        let mut command = shell("kill -TERM $$; echo survived");
        let result = run(&mut command, None, Duration::from_secs(3));
        block(libc::SIG_UNBLOCK);
        assert!(result.unwrap_err().to_string().contains("signal: 15"));
    }

    #[test]
    fn stalled_pipes_and_exits_are_bounded_and_reaped() {
        let payload = vec![b'x'; 2 * 1024 * 1024];
        let pid = std::env::temp_dir().join(format!("clipboard-helper-{}", std::process::id()));
        for (script, input, failure) in [
            (
                "exec sleep 5",
                Some(payload.as_slice()),
                io::ErrorKind::TimedOut,
            ),
            (
                "exit 1",
                Some(payload.as_slice()),
                io::ErrorKind::BrokenPipe,
            ),
            (
                "printf partial; exec sleep 5",
                None,
                io::ErrorKind::TimedOut,
            ),
            ("exec 1>&-; exec sleep 5", None, io::ErrorKind::TimedOut),
        ] {
            let mut command = shell(&format!("echo $$ > \"$PID_FILE\"; {script}"));
            command.env("PID_FILE", &pid);
            let start = Instant::now();
            let error = run(&mut command, input, Duration::from_millis(300)).unwrap_err();
            assert_eq!(error.downcast_ref::<io::Error>().unwrap().kind(), failure);
            assert!(start.elapsed() < Duration::from_secs(3));
            let child: i32 = std::fs::read_to_string(&pid)
                .unwrap()
                .trim()
                .parse()
                .unwrap();
            std::fs::remove_file(&pid).unwrap();
            // SAFETY: no status pointer is used, and only this helper is queried.
            let result = unsafe { libc::waitpid(child, std::ptr::null_mut(), libc::WNOHANG) };
            assert_eq!(result, -1);
            assert_eq!(
                io::Error::last_os_error().raw_os_error(),
                Some(libc::ECHILD)
            );
        }
        assert_eq!(
            run(&mut shell("printf ok"), None, Duration::from_secs(2)).unwrap(),
            b"ok"
        );
    }

    #[test]
    fn successful_clipboard_owner_outlives_the_helper() {
        let saved = std::env::temp_dir().join(format!("clipboard-owner-{}", std::process::id()));
        let mut command = shell(r#"cat > "$SAVED"; (sleep 0.1; printf ready >> "$SAVED") &"#);
        command.env("SAVED", &saved);
        let mut bytes = vec![0x80; 512 * 1024];
        run(&mut command, Some(&bytes), Duration::from_secs(3)).unwrap();
        bytes.extend_from_slice(b"ready");
        let start = Instant::now();
        while std::fs::metadata(&saved).unwrap().len() < bytes.len() as u64 {
            assert!(start.elapsed() < Duration::from_secs(3));
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(std::fs::read(&saved).unwrap(), bytes);
        std::fs::remove_file(saved).unwrap();
    }
}
