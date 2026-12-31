//! No user's shell, network, hooks, optional index updates, external diff
//! commands, pager, text conversion or filesystem monitor. Refuse repositories
//! with configured clean/smudge/process filters rather than executing helpers.
use super::*;
use std::{
    os::unix::process::CommandExt,
    process::{Command, Stdio},
};

pub(super) struct Git<'a> {
    pub root: &'a Path,
    pub cancelled: &'a dyn Fn() -> bool,
    until: Instant,
}
fn failed() -> Value {
    error("unavailable")
}
impl<'a> Git<'a> {
    pub fn new(root: &'a Path, cancelled: &'a dyn Fn() -> bool) -> Self {
        Self {
            root,
            cancelled,
            until: Instant::now() + Duration::from_secs(8),
        }
    }
    pub fn check(&self) -> Result<(), Value> {
        if (self.cancelled)() {
            return Err(failed());
        }
        if Instant::now() >= self.until {
            return Err(error("timeout"));
        }
        Ok(())
    }
    pub fn probe(&self) -> Result<Vec<u8>, Value> {
        let prefix = self
            .read(&["rev-parse", "--show-prefix"], 4096, &[0])
            .map_err(|e| {
                if e["code"] == "unavailable" {
                    error("not_repo")
                } else {
                    e
                }
            })?;
        let config = self.read(
            &[
                "config",
                "--null",
                "--name-only",
                "--get-regexp",
                r"^filter\..*\.(clean|smudge|process)$",
            ],
            65536,
            &[0, 1],
        )?;
        if !config.is_empty() {
            return Err(error("unsupported"));
        }
        Ok(prefix.strip_suffix(b"\n").unwrap_or(&prefix).to_vec())
    }
    pub fn read(&self, args: &[&str], max: usize, ok: &[i32]) -> Result<Vec<u8>, Value> {
        self.check()?;
        let mut child = Command::new("/usr/bin/git")
            .current_dir(self.root)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("LC_ALL", "C")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_ALLOW_PROTOCOL", "")
            .env("GIT_NO_LAZY_FETCH", "1")
            .args([
                "--no-pager",
                "--no-optional-locks",
                "--literal-pathspecs",
                "-c",
                "core.hooksPath=/dev/null",
                "-c",
                "core.fsmonitor=false",
                "-c",
                "core.untrackedCache=false",
                "-c",
                "core.preloadIndex=false",
                "-c",
                "color.ui=false",
                "-c",
                "core.quotePath=false",
            ])
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .process_group(0)
            .spawn()
            .map_err(io_error)?;
        let result = (|| {
            let mut stdout = child.stdout.take().ok_or_else(failed)?;
            let mut out = Vec::new();
            let mut buf = [0u8; 32768];
            use std::os::fd::AsRawFd;
            let fd = stdout.as_raw_fd();
            // SAFETY: the pipe is held open by stdout for the whole loop.
            if unsafe { libc::fcntl(fd, libc::F_SETFL, libc::O_NONBLOCK) } < 0 {
                return Err(failed());
            }
            loop {
                self.check()?;
                match stdout.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        if out.len() + n > max {
                            return Err(large((out.len() + n) as u64));
                        }
                        out.extend_from_slice(&buf[..n])
                    }
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                        let mut fds = libc::pollfd {
                            fd,
                            events: libc::POLLIN,
                            revents: 0,
                        };
                        // SAFETY: poll borrows exactly one live descriptor.
                        unsafe {
                            libc::poll(&mut fds, 1, 25);
                        }
                    }
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                    Err(e) => return Err(io_error(e)),
                }
            }
            loop {
                self.check()?;
                if let Some(status) = child.try_wait().map_err(io_error)? {
                    return if status.code().is_some_and(|c| ok.contains(&c)) {
                        Ok(out)
                    } else {
                        Err(failed())
                    };
                }
                thread::sleep(Duration::from_millis(4));
            }
        })();
        if result.is_err() && matches!(child.try_wait(), Ok(None)) {
            // SAFETY: process_group(0) made this still-unreaped child leader
            // of its own group. Never signal the app's or the user's group.
            unsafe {
                libc::kill(-(child.id() as i32), libc::SIGKILL);
            }
            let _ = child.wait();
        }
        result
    }
}
