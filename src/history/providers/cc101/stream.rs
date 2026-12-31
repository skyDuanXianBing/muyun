//! A live window has a streaming cursor. Offline pages use a checked, stateless
//! cursor, so keeping a transcript on screen never keeps a helper alive.
mod history;
pub(in crate::history) use history::{Endpoint,Reader};
use super::{
    docker::Local,
    identity_in,source, Error, Identity, INVALID,
};
use std::{process::Stdio, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::{Child, Command},
    runtime::{Builder, Runtime},
    time::timeout,
};

struct Process {
    rt: Runtime,
    child: Child,
    started: bool,
    endpoint: (String, String),
}
const DOWN: Error = "container_unavailable";
// A container's full id and volume mounts are immutable. Reuse an already
// verified inventory briefly, never a name, PID or caller-provided host.
struct VerifiedWindow {
    host: String,
    id: String,
    source: String,
    when: std::time::Instant,
}
static WINDOW: std::sync::Mutex<Option<VerifiedWindow>> = std::sync::Mutex::new(None);
pub(super) fn remember(host: &str, id: &str, source: &str) {
    if let Ok(mut slot) = WINDOW.lock() {
        *slot = Some(VerifiedWindow {
            source: source.into(),
            host: host.into(),
            id: id.into(),
            when: std::time::Instant::now(),
        });
    }
}
pub(super) fn verified_since(when: std::time::Instant, source: &str) -> bool {
    WINDOW.lock().is_ok_and(|slot| {
        slot.as_ref()
            .is_some_and(|w| w.source == source && w.when > when)
    })
}
fn endpoint(source: &str) -> Result<(String, String), Error> {
    if let Ok(slot) = WINDOW.lock() {
        if let Some(w) = slot
            .as_ref()
            .filter(|w| w.source == source && w.when.elapsed() < Duration::from_secs(15))
        {
            return Ok((w.host.clone(), w.id.clone()));
        }
    }
    let local = Local::account(source).map_err(|_| DOWN)?;
    let windows = local.windows().map_err(|_| DOWN)?;
    let window = windows.first().ok_or(DOWN)?;
    remember(&local.host, &window.id, source);
    Ok((local.host, window.id.clone()))
}
impl Process {
    fn spawn(
        key: &Identity,
        cwd: &std::path::Path,
        endpoint: (String, String),
        cursor: Option<&serde_json::Value>,
    ) -> Result<Self, Error> {
        let path = key.locator.to_str().ok_or(INVALID)?;
        if identity_in(path,source(&key.account)?)? != *key {
            return Err(INVALID);
        }
        let parts = path.split_once('/').ok_or(INVALID)?;
        let mut input = serde_json::to_vec(&(parts.0, parts.1, cwd)).map_err(|_| INVALID)?;
        if let Some(snapshot)=cursor {
            input.push(b'\n');
            serde_json::to_writer(&mut input,snapshot).map_err(|_|INVALID)?;
        }
        input.push(b'\n');
        let (host, id) = &endpoint;
        let rt = Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|_| DOWN)?;
        let child = rt.block_on(async {
            let mut child = Command::new("docker")
                .args([
                    "--host",
                    host,
                    "exec",
                    "-i",
                    id,
                    "/usr/bin/python3",
                    "-IB",
                    "-c",
                    concat!(include_str!("display.py"), "\n", include_str!("stream.py")),
                    if cursor.is_some() {"offline"}else{"window"},
                ])
                .env_remove("DOCKER_CONTEXT")
                .env_remove("DOCKER_HOST")
                .env_remove("DOCKER_API_VERSION")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .kill_on_drop(true)
                .spawn()
                .map_err(|_| DOWN)?;
            child
                .stdin
                .as_mut()
                .ok_or(DOWN)?
                .write_all(&input)
                .await
                .map_err(|_| DOWN)?;
            Ok::<_, Error>(child)
        })?;
        Ok(Self {
            rt,
            child,
            started: false,
            endpoint,
        })
    }
    /// Framing is per projected page, never relative to the session size.
    pub(in crate::history) fn request(&mut self, command: &[u8]) -> Result<(bool, Vec<u8>), Error> {
        self.started = true;
        let child = &mut self.child;
        let result = self.rt.block_on(async {
            timeout(Duration::from_secs(10), async {
                child
                    .stdin
                    .as_mut()
                    .ok_or(DOWN)?
                    .write_all(command)
                    .await
                    .map_err(|_| DOWN)?;
                let stdout = child.stdout.as_mut().ok_or(DOWN)?;
                let mode = stdout.read_u8().await.map_err(|_| DOWN)?;
                let count = stdout.read_u64().await.map_err(|_| DOWN)?;
                match mode {
                    0 if count == 0 => return Ok((false, vec![])),
                    1 if command == b"?\n" => (),
                    2 | 3 if command != b"?\n" => (),
                    4 => return Err("not_found"),
                    5 => return Err("binding_stale"),
                    6 => return Err("too_large"),
                    _ => return Err(DOWN),
                }
                if count > 17 * 1024 * 1024 || (command == b"Q\n" && count > 1024*1024) {
                    return Err("too_large");
                }
                let mut data = vec![0; count as usize];
                stdout.read_exact(&mut data).await.map_err(|_| DOWN)?;
                Ok((mode == 3, data))
            })
            .await
            .map_err(|_| "timeout")?
        });
        if result.is_err() {
            if let Ok(mut slot) = WINDOW.lock() {
                *slot = None;
            }
        }
        result
    }
}
impl Drop for Process {
    fn drop(&mut self) {
        self.child.stdin.take();
        self.rt.block_on(async {
            if timeout(Duration::from_millis(500), self.child.wait())
                .await
                .is_err()
            {
                let _ = self.child.kill().await;
            }
        })
    }
}
