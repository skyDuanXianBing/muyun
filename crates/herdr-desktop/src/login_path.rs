//! Import only PATH, once per desktop launch. Finder does not run shell startup files.
use std::{
    env,
    ffi::{OsStr, OsString},
    io::{self, Read},
    os::{fd::OwnedFd, unix::ffi::OsStrExt, unix::net::UnixStream},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

pub(super) fn resolve(home: &Path) -> OsString {
    let shell = env::var_os("SHELL")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| "/bin/zsh".into());
    // Startup files must not accidentally address the launching agent's sockets.
    // Interactive login mode also loads version managers initialized in .zshrc.
    // NUL delimiters keep startup banners out of the path. Never evaluate the output.
    let mut probe = Command::new(shell);
    for (key, _) in env::vars_os() {
        if key.as_encoded_bytes().starts_with(b"HERDR_") {
            probe.env_remove(key);
        }
    }
    probe
        .current_dir(home)
        .args(["-ilc", r#"exec /usr/bin/printf '\0%s\0' "$PATH""#]);
    let login = capture(&mut probe, Duration::from_secs(2));
    merge(home, login.as_deref(), env::var_os("PATH").as_deref())
}

fn capture(probe: &mut Command, timeout: Duration) -> Option<OsString> {
    // A startup script can leave stdout open in a background child. Never wait for EOF.
    let (mut reader, writer) = UnixStream::pair().ok()?;
    reader.set_nonblocking(true).ok()?;
    let mut child = probe
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(OwnedFd::from(writer))
        .spawn()
        .ok()?;
    let start = Instant::now();
    let mut output = Vec::new();
    let mut buf = [0; 4096];
    while start.elapsed() < timeout && output.len() < 65536 {
        let status = match child.try_wait() {
            Ok(status) => status,
            Err(_) => break,
        };
        match reader.read(&mut buf) {
            Ok(0) => (),
            Ok(n) => {
                output.extend_from_slice(&buf[..n]);
                continue;
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => (),
            Err(_) => break,
        }
        if let Some(status) = status {
            let output = output.strip_suffix(&[0])?;
            let bytes = &output[output.iter().rposition(|&b| b == 0)? + 1..];
            return status
                .success()
                .then(|| OsStr::from_bytes(bytes).to_owned());
        }
        thread::sleep(Duration::from_millis(10));
    }
    let _ = child.kill();
    let _ = child.wait();
    None
}

fn merge(home: &Path, login: Option<&OsStr>, inherited: Option<&OsStr>) -> OsString {
    let mut paths = Vec::new();
    let defaults = [
        home.join(".local/bin"),
        "/opt/homebrew/bin".into(),
        "/usr/local/bin".into(),
    ];
    let system = OsStr::new("/usr/bin:/bin:/usr/sbin:/sbin");
    for path in login
        .into_iter()
        .flat_map(env::split_paths)
        .chain(defaults)
        .chain(inherited.into_iter().flat_map(env::split_paths))
        .chain(env::split_paths(system))
    {
        if path.is_absolute()
            && !path.as_os_str().as_bytes().iter().any(u8::is_ascii_control)
            && !paths.contains(&path)
        {
            paths.push(path);
        }
    }
    env::join_paths(paths).unwrap_or_else(|_| system.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ignores_banners_relative_entries_and_duplicates() {
        let mut probe = Command::new("/bin/sh");
        probe.args([
            "-c",
            r#"printf 'banner\n\0%s\0' '/node bin:.:/bin::/bad
path:/node bin'"#,
        ]);
        let login = capture(&mut probe, Duration::from_secs(1)).unwrap();
        let path = merge(
            Path::new("/home"),
            Some(&login),
            Some(OsStr::new("relative:/usr/bin")),
        );
        assert_eq!(path, "/node bin:/bin:/home/.local/bin:/opt/homebrew/bin:/usr/local/bin:/usr/bin:/usr/sbin:/sbin");
    }

    #[test]
    fn timeout_and_failure_keep_finder_fallbacks() {
        let mut slow = Command::new("/bin/sleep");
        slow.arg("10");
        assert!(capture(&mut slow, Duration::from_millis(30)).is_none());
        let mut failed = Command::new("/bin/sh");
        failed.args(["-c", r#"printf '\0/bad\0'; exit 1"#]);
        assert!(capture(&mut failed, Duration::from_secs(1)).is_none());
        assert_eq!(
            merge(Path::new("/home"), None, None),
            "/home/.local/bin:/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin"
        );
    }
}
