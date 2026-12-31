//! Default-session startup for the bundled desktop client. Unlike a TUI
//! launch this must never attach, stop, update, or replace an existing server.
use super::{
    build_server_daemon_command, client_socket_path, SERVER_READY_TIMEOUT, SOCKET_POLL_INTERVAL,
};
use crate::{api, protocol};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, ErrorKind},
    os::unix::{
        fs::{FileTypeExt, OpenOptionsExt},
        net::UnixStream,
    },
    path::Path,
    time::{Duration, Instant},
};

type Outcome = Result<(), &'static str>;

pub(crate) fn run() {
    let result = ensure().err().unwrap_or("ready");
    println!("{}", serde_json::json!({"status":result}));
}

// ENOENT and an actual refused connection on a socket are the only permits
// to start. In particular, timeout, EACCES, regular files and dead symlinks
// are not stale sockets. The existing server binder cleans up stale nodes.
fn listening(path: &Path) -> io::Result<bool> {
    let meta = match fs::symlink_metadata(path) {
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(false),
        other => other?,
    };
    if !meta.file_type().is_socket() && !meta.is_symlink() {
        return Err(io::Error::other("not a socket"));
    }
    match UnixStream::connect(path) {
        Ok(_) => Ok(true),
        Err(err)
            if !meta.is_symlink()
                && matches!(
                    err.kind(),
                    ErrorKind::ConnectionRefused | ErrorKind::NotFound
                ) =>
        {
            Ok(false)
        }
        Err(err) => Err(err),
    }
}

fn lock(dir: &Path, until: Instant) -> Result<File, &'static str> {
    fs::create_dir_all(dir).map_err(|_| "blocked")?;
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(dir.join(".muyun-start.lock"))
        .map_err(|_| "blocked")?;
    if !file.metadata().is_ok_and(|m| m.is_file()) {
        return Err("blocked");
    }
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(file),
            Err(fs::TryLockError::WouldBlock) if Instant::now() < until => {
                std::thread::sleep(SOCKET_POLL_INTERVAL)
            }
            Err(fs::TryLockError::WouldBlock) => return Err("busy"),
            Err(_) => return Err("blocked"),
        }
    }
}

fn ensure() -> Outcome {
    let api_path = api::socket_path();
    let client_path = client_socket_path();
    let until = Instant::now() + SERVER_READY_TIMEOUT;
    let default = crate::session::active_name().is_none()
        && std::env::var_os(api::SOCKET_PATH_ENV_VAR).is_none()
        && std::env::var_os("HERDR_CLIENT_SOCKET_PATH").is_none();
    // Keep the lock through readiness. A second launch must re-probe both
    // endpoints after the first one has started, never just trust a pidfile.
    let _lock = if default {
        Some(lock(api_path.parent().ok_or("blocked")?, until)?)
    } else {
        None
    };
    let mut started = false;
    let mut occupied = false;
    loop {
        if Instant::now() >= until {
            return Err(if started { "timeout" } else { "busy" });
        }
        if listening(&api_path).map_err(|_| "blocked")? {
            let status = api::read_runtime_status_at(&api_path, Duration::from_secs(2))
                .map_err(|_| "incompatible")?
                .ok_or("busy")?;
            if status.protocol != Some(protocol::PROTOCOL_VERSION) {
                return Err("incompatible");
            }
            // Do not require the binary socket to do a version handshake.
            // The desktop additionally checks the advertised transcript API.
            if listening(&client_path).map_err(|_| "blocked")? {
                return Ok(());
            }
            occupied = true;
        } else if listening(&client_path).map_err(|_| "blocked")? {
            occupied = true;
        } else if !started && !occupied {
            if !default {
                return Err("absent");
            }
            let exe = std::env::current_exe().map_err(|_| "start_failed")?;
            let mut command = build_server_daemon_command(exe);
            // Finder starts in HOME; never admit that entire directory as a project.
            command.env_remove(super::STARTUP_CWD_ENV_VAR);
            crate::platform::launch_server_daemon_command(&mut command)
                .map_err(|_| "start_failed")?;
            started = true;
        }
        std::thread::sleep(SOCKET_POLL_INTERVAL);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::{fs::symlink, net::UnixListener};

    #[test]
    fn only_absent_or_refused_sockets_allow_start() {
        let dir = std::path::PathBuf::from(format!(
            "/tmp/muyun-{}-{}",
            std::process::id(),
            std::thread::current()
                .name()
                .unwrap_or("fixture")
                .rsplit(':')
                .next()
                .unwrap()
        ));
        fs::create_dir(&dir).unwrap();
        let p = dir.join("test.sock");
        assert!(!listening(&p).unwrap());
        let active = UnixListener::bind(&p).unwrap();
        assert!(listening(&p).unwrap());
        drop(active);
        assert!(!listening(&p).unwrap());
        let alias = dir.join("alias");
        symlink(&p, &alias).unwrap();
        assert!(listening(&alias).is_err());
        fs::write(dir.join("file"), "preserve").unwrap();
        assert!(listening(&dir.join("file")).is_err());
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn startup_lock_serializes_until_listener_is_ready() {
        let dir = std::path::PathBuf::from(format!(
            "/tmp/muyun-{}-{}",
            std::process::id(),
            std::thread::current()
                .name()
                .unwrap_or("fixture")
                .rsplit(':')
                .next()
                .unwrap()
        ));
        fs::create_dir(&dir).unwrap();
        let first = lock(&dir, Instant::now()).unwrap();
        assert_eq!(lock(&dir, Instant::now()).unwrap_err(), "busy");
        drop(first);
        assert!(lock(&dir, Instant::now()).is_ok());
        fs::remove_dir_all(dir).unwrap();
    }
}
