//! Read-only projections from the same CLI used by a new local chat.
//! No thread is started, and nothing from stderr or other RPCs is retained.
use serde::{
    de::{DeserializeOwned, IgnoredAny},
    Deserialize,
};
use serde_json::{json, Value};
use std::{
    collections::hash_map::RandomState,
    fs,
    hash::BuildHasher,
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

#[derive(Deserialize)]
struct Reply<T> {
    id: Option<u32>,
    result: Option<T>,
}

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub(super) fn models() -> Result<super::catalog::CodexList, ()> {
    let request =
        json!({"method":"model/list","id":2,"params":{"includeHidden":false,"limit":512}});
    query(request, 8)
}
pub(super) fn config(root: &Path) -> Result<super::defaults::codex::Defaults, ()> {
    #[derive(Deserialize)]
    struct Config {
        config: super::defaults::codex::Defaults,
    }
    let request = json!({"method":"config/read","id":2,"params":{"includeLayers":false,"excludeOrigins":true,"cwd":root}});
    query::<Config>(request, 4).map(|v| v.config)
}

async fn receive<T: DeserializeOwned>(
    child: &mut tokio::process::Child,
    request: Value,
) -> Result<T, ()> {
    let mut w = child.stdin.take().ok_or(())?;
    let mut rows = BufReader::new(child.stdout.take().ok_or(())?.take(2 * 1024 * 1024)).lines();
    let init = json!({"id":1,"method":"initialize","params":{"clientInfo":{"name":"herdr","version":"1"}}});
    w.write_all(format!("{init}\n").as_bytes())
        .await
        .map_err(|_| ())?;
    let mut sent = false;
    while let Some(row) = rows.next_line().await.map_err(|_| ())? {
        let reply: Reply<IgnoredAny> = serde_json::from_str(&row).map_err(|_| ())?;
        match reply.id {
            None => continue,
            Some(1) if !sent && reply.result.is_some() => {
                let ready = json!({"method":"initialized"});
                w.write_all(format!("{ready}\n{request}\n").as_bytes())
                    .await
                    .map_err(|_| ())?;
                sent = true;
            }
            Some(2) if sent => {
                let r: Reply<T> = serde_json::from_str(&row).map_err(|_| ())?;
                return r.result.ok_or(());
            }
            _ => return Err(()),
        }
    }
    Err(())
}

fn query<T: DeserializeOwned>(request: Value, seconds: u64) -> Result<T, ()> {
    let tmp = std::env::temp_dir().join(format!(
        "herdr-cx-settings-{:016x}",
        RandomState::new().hash_one(std::process::id())
    ));
    fs::DirBuilder::new()
        .mode(0o700)
        .create(&tmp)
        .map_err(|_| ())?;
    let dir = Scratch(tmp);
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| ())?;
    // Same local standalone launcher as the login shell. It execs Codex,
    // so the process whose pipes we own is also the one we reap.
    let launcher = std::env::home_dir()
        .ok_or(())?
        .join(".agents/tools/codex-proxy/launch.sh");
    let mut cmd = if launcher.is_file() {
        let mut launch = tokio::process::Command::new(launcher);
        launch.arg("cli");
        launch
    } else {
        tokio::process::Command::new("codex")
    };
    cmd.args(["app-server", "--stdio", "--log-dir"])
        .arg(&dir.0)
        .current_dir(&dir.0)
        .env_clear()
        .env("RUST_LOG", "off")
        .args([
            "-c",
            "check_for_update_on_startup=false",
            "-c",
            "analytics.enabled=false",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    for k in ["PATH", "HOME", "TMPDIR", "USER", "LANG"] {
        if let Some(v) = std::env::var_os(k) {
            cmd.env(k, v);
        }
    }
    rt.block_on(async {
        let mut child = cmd.spawn().map_err(|_| ())?;
        let result =
            tokio::time::timeout(Duration::from_secs(seconds), receive(&mut child, request))
                .await
                .unwrap_or(Err(()));
        // receive owns stdin, including on parse errors and timeout. A
        // non-cooperative CLI is killed and reaped before we release the slot.
        match tokio::time::timeout(Duration::from_millis(400), child.wait()).await {
            Ok(Ok(_)) => (),
            _ => child.kill().await.map_err(|_| ())?,
        }
        result
    })
}
