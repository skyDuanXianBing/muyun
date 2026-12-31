use super::Result;
use std::{
    collections::hash_map::RandomState,
    fs,
    hash::BuildHasher,
    io::Write,
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::PathBuf,
    process::Stdio,
    time::Duration,
};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};

const MISSING: &str = "unavailable";
struct Probe(PathBuf);
impl Drop for Probe {
    fn drop(&mut self) {
        let _ = fs::remove_file(self.0.join("catalog.ts"));
        let _ = fs::remove_dir(&self.0);
    }
}

pub(super) fn query() -> Result<Vec<u8>> {
    probe(false)
}
pub(super) fn probe(commands: bool) -> Result<Vec<u8>> {
    let name = format!(
        "herdr-pi-{:016x}",
        RandomState::new().hash_one(std::process::id())
    );
    let dir = std::env::temp_dir().join(name);
    fs::DirBuilder::new()
        .mode(0o700)
        .create(&dir)
        .map_err(|_| MISSING)?;
    let probe = Probe(dir);
    let path = probe.0.join("catalog.ts");
    fs::OpenOptions::new()
        .mode(0o600)
        .create_new(true)
        .write(true)
        .open(&path)
        .and_then(|mut f| {
            f.write_all(if commands {
                include_bytes!("slash/pi.ts")
            } else {
                include_bytes!("pi-catalog.ts")
            })
        })
        .map_err(|_| MISSING)?;
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| MISSING)?
        .block_on(async {
            let mut child = tokio::process::Command::new("pi")
                .args(["--mode", "rpc", "--no-session", "--no-tools", "--no-themes"])
                // Both probes run outside the project. Only command discovery
                // needs the CLI's own user skills and prompt templates.
                .args((!commands).then_some("--no-skills"))
                .args((!commands).then_some("--no-prompt-templates"))
                .arg("-e")
                .arg(path)
                .current_dir(&probe.0)
                .env_remove("HERDR_ENV")
                .env_remove("HERDR_SOCKET_PATH")
                .env_remove("HERDR_CLIENT_SOCKET_PATH")
                .env_remove("HERDR_PANE_ID")
                .env_remove("HERDR_TAB_ID")
                .env_remove("HERDR_WORKSPACE_ID")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .kill_on_drop(true)
                .spawn()
                .map_err(|_| MISSING)?;
            // Keep stdin open through session_start: an early EOF cancels discovery.
            let stdout = child.stdout.take().ok_or(MISSING)?;
            let result = tokio::time::timeout(Duration::from_secs(3), async {
                let mut lines = BufReader::new(stdout.take(512 * 1024)).lines();
                while let Some(line) = lines.next_line().await.map_err(|_| MISSING)? {
                    if let Some(json) = line.strip_prefix(if commands {
                        "herdr-commands:"
                    } else {
                        "herdr-models:"
                    }) {
                        return Ok(json.as_bytes().to_vec());
                    }
                }
                Err(MISSING)
            })
            .await
            .unwrap_or(Err("timeout"));
            let _ = child.kill().await;
            result
        })
}
