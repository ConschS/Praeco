//! External programs get a validated URL as one argument, never shell source.
use std::{
    path::Path,
    process::{Child, Command, ExitStatus, Stdio},
};

use anyhow::{Context, Result, bail, ensure};

use crate::{
    config::{LinkAction, Mode},
    subscriptions::http_url,
};

fn program_label(action: &LinkAction) -> &str {
    action
        .command
        .first()
        .and_then(|program| Path::new(program).file_name())
        .and_then(|name| name.to_str())
        .unwrap_or("program")
}

pub fn opening_notice(action: &LinkAction) -> String {
    crate::web::clean_text(&format!("Opening link in {}…", program_label(action)))
}

pub fn success_notice(action: &LinkAction) -> String {
    let label = program_label(action);
    crate::web::clean_text(&match action.mode {
        Mode::Background => format!("Started {label} — loading happens in the external app"),
        Mode::Foreground => format!("Returned from {label}"),
    })
}

pub fn command(action: &LinkAction, url: &str) -> Result<Command> {
    ensure!(url.len() <= 8192, "Link exceeds the 8192-byte limit");
    let url = http_url(url).context("Cannot launch this link (HTTP(S) only)")?;
    let program = action.command.first().context("No program configured")?;
    let mut command = Command::new(program);
    command.args(action.command.iter().skip(1).map(|arg| {
        if arg == "{url}" {
            url.as_str()
        } else {
            arg.as_str()
        }
    }));
    Ok(command)
}

pub fn check_status(program: &str, status: ExitStatus) -> Result<()> {
    ensure!(status.success(), "{program} failed: {status}");
    Ok(())
}

#[derive(Default)]
pub struct Launcher {
    children: Vec<(String, Child)>,
}

impl Launcher {
    pub fn background(&mut self, action: &LinkAction, url: &str) -> Result<()> {
        ensure!(
            self.children.len() < 16,
            "Too many external programs running (limit 16)"
        );
        let child = command(action, url)?
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .with_context(|| format!("Cannot start {}", action.command[0]))?;
        self.children.push((action.command[0].clone(), child));
        Ok(())
    }

    /// Poll/reap without waiting. Quitting leaves background programs running.
    pub fn tick(&mut self) -> Vec<String> {
        let mut errors = Vec::new();
        let mut index = 0;
        while index < self.children.len() {
            let (program, child) = &mut self.children[index];
            match child.try_wait() {
                Ok(None) => index += 1,
                Ok(Some(status)) => {
                    if let Err(error) = check_status(program, status) {
                        errors.push(error.to_string());
                    }
                    self.children.swap_remove(index);
                }
                Err(error) => {
                    errors.push(format!("Cannot check {program}: {error}"));
                    self.children.swap_remove(index);
                }
            }
        }
        errors
    }
}

// In cooked terminal mode Ctrl-C/Ctrl-\\ reaches both parent and child in the
// terminal's foreground process group. Catch it temporarily in Praeco instead
// of letting it kill the reader. Caught handlers reset on exec, so the child
// still gets the normal default signal behavior (unlike inheriting SIG_IGN).
#[cfg(unix)]
struct InterruptGuard(Vec<(libc::c_int, libc::sigaction)>);

#[cfg(unix)]
impl InterruptGuard {
    fn new() -> std::io::Result<Self> {
        extern "C" fn keep_reader_alive(_: libc::c_int) {}
        let mut guard = Self(Vec::new());
        for signal in [libc::SIGINT, libc::SIGQUIT] {
            // SAFETY: sigaction is plain C data; empty the signal mask before
            // installing an async-signal-safe no-op function. Save each previous
            // action so partial setup failures and normal exit both restore it.
            unsafe {
                let mut action: libc::sigaction = std::mem::zeroed();
                action.sa_sigaction = keep_reader_alive as *const () as libc::sighandler_t;
                action.sa_flags = libc::SA_RESTART;
                libc::sigemptyset(&mut action.sa_mask);
                let mut previous = std::mem::MaybeUninit::uninit();
                if libc::sigaction(signal, &action, previous.as_mut_ptr()) != 0 {
                    return Err(std::io::Error::last_os_error());
                }
                guard.0.push((signal, previous.assume_init()));
            }
        }
        Ok(guard)
    }
}

#[cfg(unix)]
impl Drop for InterruptGuard {
    fn drop(&mut self) {
        for (signal, previous) in self.0.iter().rev() {
            // SAFETY: previous was filled by a successful sigaction call above.
            unsafe {
                libc::sigaction(*signal, previous, std::ptr::null_mut());
            }
        }
    }
}

/// Kept separate from terminal handoff so launch errors are also testable headlessly.
pub fn foreground(command: &mut Command) -> Result<()> {
    #[cfg(unix)]
    let _interrupts = InterruptGuard::new().context("Cannot prepare foreground signal handling")?;
    let program = command.get_program().to_string_lossy().into_owned();
    let status = command
        .status()
        .with_context(|| format!("Cannot start {program}"))?;
    if !status.success() {
        bail!("{program} failed: {status}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Mode;
    use std::{
        thread,
        time::{Duration, Instant},
    };

    #[test]
    fn launch_feedback_names_the_program_without_claiming_the_link_is_loaded() {
        let mut action = LinkAction {
            command: vec!["/usr/bin/mpv".into(), "{url}".into()],
            mode: Mode::Foreground,
        };
        assert_eq!(opening_notice(&action), "Opening link in mpv…");
        assert_eq!(success_notice(&action), "Returned from mpv");
        action.mode = Mode::Background;
        assert_eq!(
            success_notice(&action),
            "Started mpv — loading happens in the external app"
        );
    }

    #[test]
    fn url_is_one_literal_argument_and_never_selects_the_executable() {
        let action = LinkAction {
            command: vec!["echo".into(), "--".into(), "{url}".into()],
            mode: Mode::Foreground,
        };
        let url = "https://example.test/watch?v=x&other=$(id);echo%20bad";
        let mut command = command(&action, url).unwrap();
        assert_eq!(command.get_program(), "echo");
        assert_eq!(command.get_args().collect::<Vec<_>>(), vec!["--", url]);
        let output = command.output().unwrap();
        assert_eq!(
            String::from_utf8(output.stdout).unwrap().trim_end(),
            format!("-- {url}")
        );
        for url in [
            "file:///etc/passwd",
            "javascript:alert(1)",
            "https://user:pass@example.test/",
            "--help",
        ] {
            assert!(super::command(&action, url).is_err());
        }
    }

    #[test]
    fn missing_program_and_nonzero_exit_are_reported() {
        assert!(foreground(&mut Command::new("/no/such/praeco-program")).is_err());
        assert!(foreground(Command::new("/bin/sh").args(["-c", "exit 7"])).is_err());
        assert!(foreground(Command::new("/bin/sh").args(["-c", "exit 0"])).is_ok());
    }

    #[test]
    fn background_children_are_polled_and_reaped_with_errors() {
        let action = LinkAction {
            command: vec![
                "/bin/sh".into(),
                "-c".into(),
                "exit 7".into(),
                "{url}".into(),
            ],
            mode: Mode::Background,
        };
        let mut launcher = Launcher::default();
        launcher
            .background(&action, "https://example.test/")
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(3);
        let mut errors = Vec::new();
        while !launcher.children.is_empty() && Instant::now() < deadline {
            errors.extend(launcher.tick());
            thread::sleep(Duration::from_millis(5));
        }
        assert!(launcher.children.is_empty());
        assert_eq!(errors.len(), 1);
        assert!(errors[0].contains("7"));
    }
}
