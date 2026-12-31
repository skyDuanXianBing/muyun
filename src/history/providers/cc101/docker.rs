//! Local Docker CLI only. Daemon calls are pinned to the inspected Unix socket.
mod lease;
use super::{Error, INVALID as Invalid};
use serde_json::{json, Value};
use std::{collections::hash_map::RandomState, hash::BuildHasher, process::Stdio, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::Command,
    runtime::Builder,
};

pub(super) trait Exec {
    fn call(&self, args: &[&str], input: &[u8]) -> Result<Vec<u8>, Error>;
}
pub(super) struct Cli;
impl Exec for Cli {
    fn call(&self, args: &[&str], input: &[u8]) -> Result<Vec<u8>, Error> {
        let rt = Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|_| "docker_unavailable")?;
        rt.block_on(async {
            let mut child = Command::new("docker")
                .args(args)
                .env_remove("DOCKER_HOST")
                .env_remove("DOCKER_CONTEXT")
                .env_remove("DOCKER_API_VERSION")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .kill_on_drop(true)
                .spawn()
                .map_err(|_| "docker_unavailable")?;
            let mut stdin = child.stdin.take().ok_or("docker_unavailable")?;
            let mut stdout = child
                .stdout
                .take()
                .ok_or("docker_unavailable")?
                .take(4 * 1024 * 1024 + 1);
            let mut buf = Vec::new();
            let job = async {
                let writer = async {
                    stdin.write_all(input).await?;
                    drop(stdin);
                    std::io::Result::Ok(())
                };
                let (_, n, status) =
                    tokio::try_join!(writer, stdout.read_to_end(&mut buf), child.wait())
                        .map_err(|_| "docker_unavailable")?;
                if n > 4 * 1024 * 1024 || !status.success() {
                    return Err("docker_query_failed");
                }
                Ok(buf)
            };
            let discovery=args.first()==Some(&"context") || matches!(args.get(2).copied(),Some("image"|"volume"|"version"|"ps"|"container"));
            match tokio::time::timeout(Duration::from_secs(if discovery {2} else {10}), job).await {
                Ok(result) => result,
                Err(_) => {
                    let _ = child.kill().await;
                    Err("docker_timeout")
                }
            }
        })
    }
}

pub(super) struct Local<'a, E> {
    exec: &'a E,
    pub(super) host: String,
    image: String,
    pub(super) source: String,
}
impl Local<'static, Cli> {
    pub(super) fn account(source: &str) -> Result<Self, Error> {
        if !super::accounts::available()?.iter().any(|s| s == source)
            || super::launcher(source).is_none()
        {
            return Err(Invalid);
        }
        Self::connect(&Cli)?.scope(source)
    }
}
// ccenv uses the sanitized physical directory basename, never an arbitrary
// prefix between account number and PID. Collapse runs of non-ASCII characters.
fn project_name(cwd: &str) -> String {
    let mut out = String::new();
    let mut separator = false;
    for ch in cwd.rsplit('/').next().unwrap_or_default().chars() {
        let clean = ch.is_ascii_alphanumeric() || matches!(ch, '_' | '.' | '-');
        if clean || !separator {
            out.push(if clean { ch } else { '_' })
        }
        separator = !clean;
        if out.len() == 40 {
            break;
        }
    }
    out
}
fn digest(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}
fn line(bytes: Vec<u8>) -> Result<String, Error> {
    String::from_utf8(bytes)
        .map(|s| s.trim_end().to_owned())
        .map_err(|_| Invalid)
}
// A docker client is not the agent process. Pin the exact verified window
// and local daemon socket while the foreground identity is still current.
// The launcher uses --rm; absence from an all-states query is stronger than
// treating an inspect error, a changed context or a stopped client as exit.
#[cfg(unix)]
pub(in crate::history) struct ExitContainer {
    host: String,
    id: String,
    socket: (u64, u64),
}

#[cfg(unix)]
impl ExitContainer {
    fn socket(host: &str) -> Option<(u64, u64)> {
        use std::os::unix::fs::{FileTypeExt, MetadataExt};
        let info = std::fs::metadata(host.strip_prefix("unix://")?).ok()?;
        info.file_type().is_socket().then(|| (info.dev(), info.ino()))
    }

    pub(in crate::history) fn capture(pid: u32, account: &str) -> Option<Self> {
        let local = Local::connect(&Cli).ok()?;
        let socket = Self::socket(&local.host)?;
        let mut windows = local.windows().ok()?.into_iter().filter(|w| w.pid == pid);
        let w = windows.next()?;
        if super::source(account).ok()? != w.source {
            return None;
        }
        let id = w.id;
        if windows.next().is_some() || Self::socket(&local.host)? != socket {
            return None;
        }
        Some(Self {
            host: local.host,
            id,
            socket,
        })
    }

    pub(in crate::history) fn verify_record(
        &self,
        key: &super::Identity,
        cwd: &std::path::Path,
    ) -> Result<(), Error> {
        let locator = key.locator.to_str().ok_or(Invalid)?;
        if super::identity_in(locator, super::source(&key.account)?)? != *key {
            return Err("history_stale");
        }
        let local =
            Local::account(super::source(&key.account)?).map_err(|_| "history_unavailable")?;
        if local.host != self.host || Self::socket(&self.host) != Some(self.socket) {
            return Err("history_unavailable");
        }
        let data = local
            .helper(json!({"closed_record":locator,"cwd":cwd}))
            .map_err(|_| "history_unavailable")?;
        if serde_json::from_slice::<bool>(&data).ok() != Some(true) {
            return Err("history_stale");
        }
        Ok(())
    }

    pub(in crate::history) fn gone(&self) -> bool {
        self.absent(&Cli)
    }

    fn absent(&self, exec: &impl Exec) -> bool {
        let pinned = || Self::socket(&self.host) == Some(self.socket);
        pinned() && digest(&self.id) && exec.call(
            &["--host", &self.host, "ps", "--all", "--no-trunc", "--quiet", "--filter", &format!("id={}", self.id)],
            &[],
        ).is_ok_and(|out| out.is_empty()) && pinned()
    }
}

#[cfg(all(test, unix))]
#[test]
fn disappearance_requires_a_successful_all_states_query_on_the_same_socket() {
    use std::os::unix::net::UnixListener;
    struct Observed(Result<Vec<u8>, Error>);
    impl Exec for Observed {
        fn call(&self, args: &[&str], input: &[u8]) -> Result<Vec<u8>, Error> {
            assert!(input.is_empty());
            assert_eq!(&args[2..7], ["ps", "--all", "--no-trunc", "--quiet", "--filter"]);
            assert_eq!(args[7], format!("id={}", "a".repeat(64)));
            self.0.clone()
        }
    }
    let path = std::env::temp_dir().join(format!("exit-{}.sock", std::process::id()));
    let _listener = UnixListener::bind(&path).unwrap();
    let host = format!("unix://{}", path.display());
    let mut target = ExitContainer {
        socket: ExitContainer::socket(&host).unwrap(),
        host,
        id: "a".repeat(64),
    };
    assert!(!target.absent(&Observed(Err("docker_unavailable"))));
    assert!(!target.absent(&Observed(Ok(target.id.as_bytes().to_vec()))));
    assert!(target.absent(&Observed(Ok(vec![]))));
    target.socket.1 ^= 1;
    assert!(!target.absent(&Observed(Ok(vec![]))));
    std::fs::remove_file(path).unwrap();
}

pub(super) struct Window {
    pub(super) id: String,
    pub(super) pid: u32,
    pub(super) cwd: String,
    pub(super) source:String,
}

impl<'a, E: Exec> Local<'a, E> {
    pub(super) fn connect(exec: &'a E) -> Result<Self, Error> {
        if !crate::platform::CC101_LOCAL_DOCKER {
            return Err("unsupported_platform");
        }
        // Never replace an explicit remote setting with a silently chosen local daemon.
        let host = if let Some(h) =
            std::env::var_os("DOCKER_HOST").filter(|_| std::env::var_os("DOCKER_CONTEXT").is_none())
        {
            h.into_string().map_err(|_| "docker_not_local")?
        } else {
            let mut args = vec![
                "context",
                "inspect",
                "--format",
                "{{.Endpoints.docker.Host}}",
            ];
            let context = std::env::var("DOCKER_CONTEXT").ok();
            if let Some(c) = &context {
                if c.starts_with('-') || c.is_empty() {
                    return Err("docker_not_local");
                }
                args.push(c);
            }
            line(exec.call(&args, &[])?)?
        };
        if !host.starts_with("unix:///") || host.chars().any(char::is_control) {
            return Err("docker_not_local");
        }
        let mut local = Self {
            exec,
            host,
            image: String::new(),
            source: String::new(),
        };
        local.pin_image()?;
        Ok(local)
    }
    pub(super) fn volumes(&self) -> Result<String, Error> {
        line(self.cmd(
            &[
                "volume",
                "ls",
                "--filter",
                "driver=local",
                "--filter",
                "name=^cc[0-9]+-home$",
                "--format",
                "{{.Name}}",
            ],
            &[],
        )?)
    }
    pub(super) fn scope(&self, source: &str) -> Result<Self, Error> {
        if !super::is_cc(source) {
            return Err(Invalid);
        }
        Ok(Self {
            exec: self.exec,
            host: self.host.clone(),
            image: self.image.clone(),
            source: source.into(),
        })
    }
    fn volume(&self) -> Result<String, Error> {
        if !super::is_cc(&self.source) {
            return Err(Invalid);
        }
        Ok(format!("{}-home", self.source))
    }
    pub(super) fn pin_image(&mut self) -> Result<(), Error> {
        let image = line(
            self
                .cmd(
                    &[
                        "image",
                        "inspect",
                        "--format",
                        r#"{{.Id}} {{if index .Config "Volumes"}}{{len (index .Config "Volumes")}}{{else}}0{{end}}"#,
                        "ccbt-claude:latest",
                    ],
                    &[],
                )
                .map_err(|err| {
                    if err == "docker_timeout" { return err; }
                    match self.cmd(&["version","--format","{{.Server.APIVersion}}"],&[]) {
                        Ok(_) => "cc101_image_unavailable",
                        Err("docker_timeout") => "docker_timeout",
                        Err(_) => "docker_unavailable",
                    }
                })?,
        )?;
        let (id, volumes) = image.split_once(' ').ok_or(Invalid)?;
        if volumes != "0" || !id.strip_prefix("sha256:").is_some_and(digest) {
            return Err("cc101_image_unavailable");
        }
        self.image = id.to_owned();
        Ok(())
    }
    fn cmd(&self, args: &[&str], input: &[u8]) -> Result<Vec<u8>, Error> {
        let mut a = vec!["--host", self.host.as_str()];
        a.extend_from_slice(args);
        self.exec.call(&a, input)
    }
    // Only opaque metadata about the image and volume incarnation is retained.
    #[cfg(unix)]
    pub(super) fn model_scope(&self) -> Result<u64, Error> {
        static KEY: std::sync::LazyLock<RandomState> = std::sync::LazyLock::new(RandomState::new);
        let epoch = self.cmd(
            &[
                "volume",
                "inspect",
                "--format",
                "{{.Driver}} {{.CreatedAt}}",
                &self.volume()?,
            ],
            &[],
        )?;
        Ok(KEY.hash_one((&self.host, &self.image, &self.source, epoch)))
    }
    // Separate, approved exception for the native model catalog only.
    // No project or account data is available to the history helpers.
    #[cfg(unix)]
    pub(super) fn models(&self) -> Result<Vec<u8>, Error> {
        use std::os::unix::process::CommandExt;
        let out=std::process::Command::new("python3")
            .args(["-I","-B","-c",include_str!("models.py"),&self.host,&self.image,&self.volume()?])
            .current_dir("/")
            .process_group(0)
            .env_remove("DOCKER_CONTEXT").env_remove("DOCKER_HOST").env_remove("DOCKER_API_VERSION")
            .stdin(Stdio::null()).stderr(Stdio::null()).output().map_err(|_|Invalid)?;
        if !out.status.success() || out.stdout.len()>256*1024{return Err(Invalid)}
        Ok(out.stdout)
    }

    #[cfg(unix)]
    pub(in crate::history) fn clipboard(&self,pid:u32)->Result<(String,std::path::PathBuf),Error>{
        let mut matches=self.windows()?.into_iter().filter(|w|w.pid==pid);
        let w=matches.next().ok_or(Invalid)?;
        if matches.next().is_some(){return Err(Invalid)}
        let fmt=r#"{{range .Mounts}}{{if and (eq .Destination "/ccbt/clipboard") (eq .Type "bind") (not .RW)}}{{json .Source}}{{end}}{{end}}"#;
        let dir:std::path::PathBuf=serde_json::from_slice(&self.cmd(&["container","inspect","--format",fmt,&w.id],&[])?).map_err(|_|Invalid)?;
        if !dir.is_absolute()|| !dir.ends_with(format!("sessions/{pid}/clipboard")) || dir.canonicalize().ok().as_ref()!=Some(&dir){return Err(Invalid)}
        Ok((w.id,dir))
    }

    #[cfg(unix)]
    pub(in crate::history) fn visible(&self,id:&str,files:&[(String,u64)])->Result<(),Error>{
        let check="import os,sys,json,stat; files=json.load(sys.stdin);\nfor name,size in files:\n f=os.open(name,os.O_NOFOLLOW|os.O_RDONLY|os.O_NONBLOCK); st=os.fstat(f); os.close(f)\n if not stat.S_ISREG(st.st_mode) or st.st_size!=size: sys.exit(1)";
        self.cmd(&["exec","-i",id,"/usr/bin/python3","-IB","-c",check],&serde_json::to_vec(files).map_err(|_|Invalid)?)?;
        Ok(())
    }

    pub(super) fn windows(&self) -> Result<Vec<Window>, Error> {
        if self.source.is_empty() {
            let mut all = Vec::new();
            for source in super::accounts::available()? {
                all.extend(self.scope(&source)?.windows()?);
            }
            return Ok(all);
        }
        let volume = self.volume()?;
        let prefix = format!("/{}-", self.source);
        let ids = line(self.cmd(
            &[
                "ps",
                "--no-trunc",
                "--quiet",
                "--filter",
                &format!("volume={volume}"),
                "--filter",
                &format!("name=^{prefix}"),
            ],
            &[],
        )?)?;
        if ids.is_empty() {
            return Ok(vec![]);
        }
        let ids = ids.lines().collect::<Vec<_>>();
        if ids.len() > 64 || !ids.iter().all(|id| digest(id)) {
            return Err(Invalid);
        }
        // Do not inspect env, arguments, other volume names, or bind sources.
        let fmt = r#"[{{json .Id}},{{json .Name}},{{json .Image}},{{.State.Running}},{{json .Config.WorkingDir}},{{$root := false}}{{range .HostConfig.Binds}}{{if or (eq . "@volume:/home/dev/.claude") (eq . "@volume:/home/dev/.claude:ro") (eq . "@volume:/home/dev/.claude:rw")}}{{$root = true}}{{end}}{{end}}{{$root}},[{{range .Mounts}}[{{json .Destination}},{{if and (eq .Type "volume") (eq .Name "@volume")}}true{{else}}false{{end}}],{{end}}null]]"#;
        let fmt = fmt.replace("@volume", &volume);
        let mut a = vec!["container", "inspect", "--format", &fmt];
        a.extend_from_slice(&ids);
        let data = line(self.cmd(&a, &[])?)?;
        let mut out = vec![];
        for row in data.lines() {
            type Fields = (
                String,
                String,
                String,
                bool,
                String,
                bool,
                Vec<Option<(String, bool)>>,
            );
            let (id, name, image, running, cwd, full_volume, mounts): Fields =
                serde_json::from_str(row).map_err(|_| Invalid)?;
            if !ids.contains(&id.as_str()) || !running || self.image != image {
                return Err("cc101_window_unverified");
            }
            let mounts: Vec<_> = mounts.into_iter().flatten().collect();
            if !full_volume
                || !mounts.iter().any(|(p, v)| p == "/home/dev/.claude" && *v)
                || mounts.iter().any(|(p, _)| {
                    p == "/home/dev/.claude/projects"
                        || p.starts_with("/home/dev/.claude/projects/")
                        || p == "/tmp"
                        || p == "/tmp/claude-1000"
                        || p.starts_with("/tmp/claude-1000/")
                })
            {
                return Err("cc101_mount_unverified");
            }
            let (project, suffix) = name
                .strip_prefix(&prefix)
                .and_then(|n| n.rsplit_once('-'))
                .ok_or(Invalid)?;
            let pid = suffix.parse::<u32>().map_err(|_| Invalid)?;
            if project.is_empty()
                || project != project_name(&cwd)
                || pid == 0
                || suffix != pid.to_string()
                || !super::safe_cwd(&cwd)
            {
                return Err(Invalid);
            }
            out.push(Window {
                id,
                pid,
                cwd,
                source: self.source.clone(),
            });
        }
        if out.len() != ids.len()
            || out
                .iter()
                .map(|w| &w.id)
                .collect::<std::collections::HashSet<_>>()
                .len()
                != ids.len()
        {
            return Err(Invalid);
        }
        Ok(out)
    }
    fn read(&self, args: Vec<&str>, query: Value) -> Result<Vec<u8>, Error> {
        // Arm the in-container watchdog before waiting for stdin. A disconnected CLI cannot leave an idle helper.
        const SCRIPT: &str = concat!(include_str!("display.py"), "\n", include_str!("probe.py"));
        let pulse = if query["lease"] == true { lease::PULSE } else { "" };
        let boot=format!("import signal,sys,json; signal.alarm(8); {pulse}exec(sys.stdin.buffer.read({})); print(json.dumps(probe(json.load(sys.stdin.buffer)),allow_nan=False))",SCRIPT.len());
        let args: Vec<_> = args
            .into_iter()
            .chain(["-IB", "-c", boot.as_str()])
            .collect();
        let mut input = SCRIPT.as_bytes().to_vec();
        serde_json::to_writer(&mut input, &query).map_err(|_| Invalid)?;
        if input.len() > 4 * 1024 * 1024 {
            return Err("results_limited");
        }
        self.cmd(&args, &input)
    }
    pub(super) fn window(&self, w: &Window, q: Value) -> Result<Vec<u8>, Error> {
        self.read(vec!["exec", "-i", &w.id, "/usr/bin/python3"], q)
    }
    fn require_subpath(&self) -> Result<(), Error> {
        if line(
            self.cmd(
                &["volume", "inspect", "--format", "{{.Name}}", &self.volume()?],
                &[],
            )
            .map_err(|_| "cc101_volume_unavailable")?,
        )? != self.volume()?
        {
            return Err("cc101_volume_unavailable");
        }
        // Older engines can ignore unknown mount fields. Never expose the whole volume.
        let versions = line(self.cmd(
            &[
                "version",
                "--format",
                "{{.Client.APIVersion}} {{.Server.APIVersion}}",
            ],
            &[],
        )?)?;
        let pair: Vec<_> = versions.split_whitespace().collect();
        if pair.len() != 2
            || !pair.iter().all(|v| {
                v.strip_prefix("1.")
                    .and_then(|n| n.parse::<u32>().ok())
                    .is_some_and(|n| n >= 45)
            })
        {
            return Err("cc101_subpath_unsupported");
        }
        Ok(())
    }
    fn project_mount(&self) -> Result<String, Error> {
        Ok(format!(
            "type=volume,src={},dst=/projects,readonly,volume-nocopy,volume-subpath=projects",
            self.volume()?
        ))
    }
    fn isolation<'b>(&self, mount: &'b str) -> [&'b str; 14] {
        [
            "--pull=never",
            "--network=none",
            "--read-only",
            "--cap-drop=ALL",
            "--security-opt=no-new-privileges",
            "--user",
            "1000",
            "--pids-limit=32",
            "--memory=128m",
            "--mount",
            mount,
            "--entrypoint",
            "/usr/bin/python3",
            "--restart=no",
        ]
    }
    pub(super) fn helper(&self, mut q: Value) -> Result<Vec<u8>, Error> {
        self.require_subpath()?;
        let token = format!("{:016x}", RandomState::new().hash_one(std::process::id()));
        let name = format!("herdr-history-{token}");
        let label = format!("herdr.history.owner={token}");
        q["mode"] = json!("helper");
        let mut args = vec!["run", "--rm", "--name", &name, "--label", &label, "-i"];
        let mount = self.project_mount()?;
        args.extend(self.isolation(&mount));
        args.push(&self.image);
        let r = self.read(args, q);
        if r.is_err() {
            // Only remove the ID bearing this invocation's unguessable ownership label.
            let filter = format!("label={label}");
            let ids = line(self.cmd(&["ps", "-aq", "--no-trunc", "--filter", &filter], &[])?)?;
            if digest(&ids) {
                self.cmd(&["rm", "--force", &ids], &[])?;
            } else if !ids.is_empty() {
                return Err(Invalid);
            }
        }
        r
    }
    #[cfg(test)]
    pub(super) fn fixture(exec: &'a E) -> Self {
        Self {
            exec,
            host: "unix:///test".into(),
            image: format!("sha256:{}", "a".repeat(64)),
            source:"cc101".into(),
        }
    }
    #[cfg(test)]
    pub(super) fn helper_count(&self) -> Result<usize, Error> {
        Ok(
            line(self.cmd(&["ps", "-aq", "--filter", "label=herdr.history.owner"], &[])?)?
                .lines()
                .count(),
        )
    }
}
