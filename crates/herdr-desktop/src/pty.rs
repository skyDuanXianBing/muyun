//! A local controller is disposable. The daemon, not this window, owns the PTY.
//! Never request a takeover; do not send terminal-generated replies as keystrokes.
#[path = "login_path.rs"]
mod login_path;

use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::{json, Value};
use std::{
    env,
    error::Error,
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::Stdio,
    sync::mpsc::{self, Receiver, SyncSender},
    thread,
    time::Duration,
};
pub type Result<T> = std::result::Result<T, Box<dyn Error>>;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PtySize {
    pub cols: u16,
    pub rows: u16,
    pub pixel_width: u16,
    pub pixel_height: u16,
}
pub enum Output {
    Bytes(Vec<u8>),
    Closed(String),
}

#[derive(Clone)]
pub struct Launch {
    pub program: PathBuf,
    pub session: Option<String>,
    search_path: std::ffi::OsString,
}
impl Launch {
    #[cfg(test)]
    pub fn fixture(program: PathBuf) -> Self {
        Self {
            program,
            session: Some("desktop-probe-synthetic".into()),
            search_path: "/usr/bin:/bin".into(),
        }
    }
    pub fn bundled() -> Result<Self> {
        let mut args = env::args().skip(1);
        let session = match (args.next(), args.next(), args.next()) {
            (None, None, None) => None,
            (Some(flag), Some(name), None)
                if flag == "--session"
                    && !name.is_empty()
                    && name
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || b"-_".contains(&c)) =>
            {
                Some(name)
            }
            _ => return Err("Expected: desktop [--session NAME]".into()),
        };
        let program = env::current_exe()?.with_file_name("herdr");
        if !env::var_os("HOME").is_some_and(|s| Path::new(&s).is_absolute()) {
            return Err("HOME is unset".into());
        }
        Ok(Self {
            program,
            session,
            search_path: "/usr/bin:/bin:/usr/sbin:/sbin".into(),
        })
    }
    pub fn with_login_path(mut self) -> Self {
        if let Some(home) = env::var_os("HOME") {
            self.search_path = login_path::resolve(Path::new(&home));
        }
        self
    }
    pub fn helper(&self, args: &[&str]) -> std::process::Command {
        let mut cmd = std::process::Command::new(&self.program);
        for (key, _) in env::vars_os() {
            if key.as_encoded_bytes().starts_with(b"HERDR_") {
                cmd.env_remove(key);
            }
        }
        if let Some(s) = &self.session {
            cmd.args(["--session", s]);
        }
        if let Some(home) = env::var_os("HOME") {
            cmd.current_dir(home);
        }
        cmd.env("HERDR_LOG", "off")
            .args(args)
            .env("PATH", &self.search_path)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null());
        cmd
    }
}
pub struct Pty {
    pub read_only: bool,
    pub input: SyncSender<Value>,
    pub output: Receiver<Output>,
}
impl Pty {
    pub fn open(
        launch: &Launch,
        terminal: &str,
        size: PtySize,
        wake: fn(),
        read_only: bool,
    ) -> Result<Self> {
        if !terminal.starts_with("term_")
            || terminal.len() > 256
            || !terminal
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c))
        {
            return Err("invalid terminal".into());
        }
        let mut child = launch
            .helper(&[
                "terminal",
                "session",
                if read_only { "observe" } else { "control" },
                terminal,
                "--cols",
                &size.cols.to_string(),
                "--rows",
                &size.rows.to_string(),
            ])
            .stdin(Stdio::piped())
            .spawn()?;
        let mut stdin = child.stdin.take().ok_or("missing stdin")?;
        let mut stdout = BufReader::new(child.stdout.take().ok_or("missing stdout")?);
        let (input, rx) = mpsc::sync_channel::<Value>(128);
        let (send, output) = mpsc::sync_channel(32);
        thread::spawn(move || {
            let mut line = Vec::new();
            for command in rx {
                if read_only {
                    continue;
                }
                // One pipe write per command, not one per JSON token on a fling.
                line.clear();
                if serde_json::to_writer(&mut line, &command).is_err() {
                    break;
                }
                line.push(b'\n');
                if stdin.write_all(&line).is_err() {
                    break;
                }
            }
            if !read_only {
                let _ = stdin.write_all(b"{\"type\":\"terminal.release\"}\n");
            }
            drop(stdin);
            for _ in 0..30 {
                if matches!(child.try_wait(), Ok(Some(_))) {
                    return;
                }
                thread::sleep(Duration::from_millis(10));
            }
            let _ = child.kill();
            let _ = child.wait();
        });
        thread::spawn(move || {
            let mut seq = None;
            loop {
                let mut line = vec![];
                if (&mut stdout)
                    .take(16 * 1024 * 1024)
                    .read_until(b'\n', &mut line)
                    .is_err()
                    || !line.ends_with(b"\n")
                {
                    break;
                }
                let Some(bytes) = frame(&line, &mut seq) else {
                    break;
                };
                if send.send(Output::Bytes(bytes)).is_err() {
                    return;
                }
                wake()
            }
            if send
                .send(Output::Closed("终端已断开，请切回聊天后重新打开".into()))
                .is_ok()
            {
                wake()
            }
        });
        let pty = Self {
            read_only,
            input,
            output,
        };
        // Do not report success on a rejected control request. Wait for a full
        // baseline on the worker, preserving it for the first main-thread draw.
        Ok(pty)
    }
    pub fn first(&self) -> Result<Vec<u8>> {
        match self.output.recv_timeout(Duration::from_secs(4))? {
            Output::Bytes(b) => Ok(b),
            Output::Closed(_) => Err("not available".into()),
        }
    }
    pub fn resize(&self, s: PtySize) -> Result<()> {
        if self.read_only {
            return Ok(());
        }
        self.input.try_send(json!({"type":"terminal.resize","cols":s.cols,"rows":s.rows,"cell_width_px":s.pixel_width/s.cols,"cell_height_px":s.pixel_height/s.rows}))?;
        Ok(())
    }
    pub fn send(&self, bytes: &[u8]) -> Result<()> {
        if self.read_only {
            return Ok(());
        }
        self.input
            .try_send(json!({"type":"terminal.input","bytes":STANDARD.encode(bytes)}))?;
        Ok(())
    }
}
fn frame(line: &[u8], last: &mut Option<u64>) -> Option<Vec<u8>> {
    let v: Value = serde_json::from_slice(line).ok()?;
    if v["type"] != "terminal.frame" || v["encoding"] != "ansi" {
        return None;
    }
    let seq = v["seq"].as_u64()?;
    if v["full"] != true && last.and_then(|n| n.checked_add(1)) != Some(seq) {
        return None;
    }
    let bytes = STANDARD.decode(v["bytes"].as_str()?).ok()?;
    *last = Some(seq);
    Some(bytes)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn controller_requires_a_baseline_and_rejects_gaps() {
        let data = |seq: u64, full: bool| {
            serde_json::to_vec(&json!({"type":"terminal.frame","encoding":"ansi","seq":seq,"full":full,"bytes":"YQ=="})).unwrap()
        };
        let mut seq = None;
        assert!(frame(&data(1, false), &mut seq).is_none());
        assert_eq!(frame(&data(1, true), &mut seq).unwrap(), b"a");
        assert!(frame(&data(2, false), &mut seq).is_some());
        assert!(frame(&data(4, false), &mut seq).is_none());
        assert!(frame(&data(5, true), &mut seq).is_some());
        assert!(frame(br#"{"type":"terminal.closed"}"#, &mut seq).is_none());
    }
    #[test]
    fn controlled_child_uses_exact_target_and_releases_on_drop() {
        use std::{fs, os::unix::fs::PermissionsExt};
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("controller");
        fs::write(&path,r#"#!/bin/sh
set -eu
test "$*" = "--session desktop-probe-synthetic terminal session control term_test --cols 80 --rows 25"
echo '{"type":"terminal.frame","encoding":"ansi","seq":1,"full":true,"bytes":"YQ=="}'
while read -r line; do
  case "$line" in *terminal.release*) touch "$0.done";exit;; esac
done
"#).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        let l = Launch::fixture(path.clone());
        let size = PtySize {
            cols: 80,
            rows: 25,
            pixel_width: 720,
            pixel_height: 475,
        };
        assert!(Pty::open(&l, "--takeover", size, || {}, false).is_err());
        let p = Pty::open(&l, "term_test", size, || {}, false).unwrap();
        assert_eq!(p.first().unwrap(), b"a");
        p.send("你好".as_bytes()).unwrap();
        p.resize(size).unwrap();
        drop(p);
        for _ in 0..100 {
            if path.with_extension("done").exists() {
                return;
            }
            thread::sleep(Duration::from_millis(10))
        }
        panic!("release missing")
    }
    #[test]
    fn launcher_is_absolute_and_does_not_inherit_socket_overrides() {
        let l = Launch::fixture("/bin/echo".into());
        let cmd = l.helper(&["desktop-reader"]);
        assert_eq!(cmd.get_program(), "/bin/echo");
        assert_eq!(
            cmd.get_args().collect::<Vec<_>>(),
            ["--session", "desktop-probe-synthetic", "desktop-reader"]
        );
        assert!(cmd
            .get_envs()
            .filter(|(k, _)| *k == "HERDR_SOCKET_PATH")
            .all(|(_, v)| v.is_none()))
    }
}
