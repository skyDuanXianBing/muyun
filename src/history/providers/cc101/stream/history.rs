use super::*;
use serde_json::Value;
use std::path::{Path, PathBuf};

#[derive(Clone)]
pub(in crate::history) enum Endpoint {
    Window(String, String),
    Projects(String),
}
pub(in crate::history) struct Reader(Backend);
enum Backend {
    Live(Process),
    Offline {
        host: String,
        key: Identity,
        cwd: PathBuf,
        cursor: Value,
    },
}

fn unavailable(e: Error) -> Error {
    match e {
        "docker_unavailable" => e,
        "docker_timeout" => "timeout",
        _ => DOWN,
    }
}

impl Reader {
    pub(in crate::history) fn open(key: &Identity, cwd: &Path, ended: bool) -> Result<Self, Error> {
        if !ended {
            let (host, id) = endpoint(source(&key.account)?)?;
            return Self::pinned(key, cwd, Endpoint::Window(host, id));
        }
        // A remembered live id may already be gone when its final window
        // closes. Only a successful empty inventory authorizes the fallback.
        let local = Local::account(source(&key.account)?).map_err(unavailable)?;
        let target = match local.windows().map_err(unavailable)?.into_iter().next() {
            Some(w) => Endpoint::Window(local.host, w.id),
            None => Endpoint::Projects(local.host),
        };
        Self::pinned(key, cwd, target)
    }

    pub(in crate::history) fn pinned(
        key: &Identity,
        cwd: &Path,
        target: Endpoint,
    ) -> Result<Self, Error> {
        Ok(Self(match target {
            Endpoint::Window(host, id) => {
                Backend::Live(Process::spawn(key, cwd, (host, id), None)?)
            }
            Endpoint::Projects(host) => Backend::Offline {
                host,
                key: key.clone(),
                cwd: cwd.to_owned(),
                cursor: Value::Null,
            },
        }))
    }
    pub(in crate::history) fn endpoint(&self) -> Endpoint {
        match &self.0 {
            Backend::Live(p) => Endpoint::Window(p.endpoint.0.clone(), p.endpoint.1.clone()),
            Backend::Offline { host, .. } => Endpoint::Projects(host.clone()),
        }
    }
    pub(in crate::history) fn offline(&self) -> bool {
        matches!(self.0, Backend::Offline { .. })
    }
    pub(in crate::history) fn started(&self) -> bool {
        match &self.0 {
            Backend::Live(p) => p.started,
            Backend::Offline { cursor, .. } => !cursor.is_null(),
        }
    }
    #[cfg(unix)]
    pub(in crate::history) fn tail(key: &Identity, cwd: &Path) -> Result<Vec<u8>, Error> {
        Self::open(key, cwd, false)?
            .request(b"Q\n")
            .map(|(_, data)| data)
    }
    pub(in crate::history) fn request(&mut self, command: &[u8]) -> Result<(bool, Vec<u8>), Error> {
        match &mut self.0 {
            Backend::Live(p) => p.request(command),
            Backend::Offline {
                host,
                key,
                cwd,
                cursor,
            } => {
                if command == b"?\n" {
                    return Ok((false, vec![]));
                }
                if !matches!(command, b"T\n" | b"B\n") && !command.starts_with(b"R ") {
                    return Err(INVALID);
                }
                let local = Local::account(source(&key.account)?).map_err(unavailable)?;
                if local.host != *host {
                    return Err("binding_stale");
                }
                let id = local.lease().map_err(unavailable)?;
                let mut process = Process::spawn(key, cwd, (local.host, id), Some(cursor))?;
                let (more, mut data) = process.request(command)?;
                if !command.starts_with(b"R ") {
                    let end = data
                        .iter()
                        .take(256)
                        .position(|b| *b == b'\n')
                        .ok_or(INVALID)?;
                    *cursor = serde_json::from_slice(&data[..end]).map_err(|_| INVALID)?;
                    data.drain(..=end);
                }
                Ok((more, data))
            }
        }
    }
}
